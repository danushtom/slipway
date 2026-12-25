//! Test cases, written down step by step, and test runs, in which people go through them.

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, DateTime, doc, oid::ObjectId, to_bson, to_document};
use serde::{Deserialize, Serialize};

use super::{Body, Page, Path, Query, cut_page, escape_regex, iso, object_id, text};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{Db, Op, TEST_CASES, TEST_RUNS, stale},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Outcome, Project, Role, TestCase, TestResult, TestRun, TestStep},
};

const NO_CASE: ApiError = ApiError::NotFound("Test case not found.");
const NO_RUN: ApiError = ApiError::NotFound("Test run not found.");
/// Results are kept inside their run, which cannot grow without end.
const MAX_IN_RUN: usize = 1000;

type ProjectAddress = Path<(String, String)>;
type Address = Path<(String, String, i64)>;

// ---- Cases ----

#[derive(Serialize)]
pub struct CaseView {
    id: String,
    number: i64,
    title: String,
    area: String,
    steps: Vec<TestStep>,
    items: Vec<i64>,
    rev: i64,
    updated_at: String,
}

impl From<TestCase> for CaseView {
    fn from(c: TestCase) -> Self {
        Self {
            id: c.id.to_hex(),
            number: c.number,
            title: c.title,
            area: c.area,
            steps: c.steps,
            items: c.items,
            rev: c.rev,
            updated_at: iso(c.updated_at),
        }
    }
}

#[derive(Deserialize)]
pub struct CaseInput {
    title: String,
    #[serde(default)]
    area: String,
    #[serde(default)]
    steps: Vec<TestStep>,
    /// Work items it checks.
    #[serde(default)]
    items: Vec<i64>,
    /// The version a change was made to.
    #[serde(default)]
    rev: i64,
}

impl CaseInput {
    fn apply(self, case: &mut TestCase) -> ApiResult<()> {
        case.title = text(&self.title, "Title", 1, 200)?;
        case.area = text(&self.area, "Area", 0, 80)?;
        if self.steps.len() > 100 {
            return Err(bad("A test case can have at most 100 steps."));
        }
        let step = |step: TestStep| {
            Ok(TestStep {
                action: text(&step.action, "Step", 1, 2000)?,
                expected: text(&step.expected, "Expected result", 0, 2000)?,
            })
        };
        case.steps = self.steps.into_iter().map(step).collect::<ApiResult<_>>()?;
        case.items = self.items;
        case.items.sort_unstable();
        case.items.dedup();
        case.items.truncate(50);
        case.updated_at = DateTime::now();
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct CaseFilters {
    #[serde(default)]
    q: String,
    area: Option<String>,
    item: Option<i64>,
    after: Option<i64>,
}

pub async fn cases(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Query(filters): Query<CaseFilters>,
) -> ApiResult<Json<Page<CaseView>>> {
    const LIMIT: usize = 50;
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let mut filter = doc! { "project_id": project.id };
    if !filters.q.trim().is_empty() {
        let q = escape_regex(filters.q.trim());
        filter.insert("title", doc! { "$regex": q, "$options": "i" });
    }
    if let Some(area) = filters.area {
        filter.insert("area", area);
    }
    if let Some(item) = filters.item {
        filter.insert("items", item);
    }
    if let Some(after) = filters.after {
        filter.insert("number", doc! { "$lt": after });
    }
    let (newest, limit) = (doc! { "number": -1 }, LIMIT as i64 + 1);
    let rows = state
        .db
        .test_cases()
        .find(filter)
        .sort(newest)
        .limit(limit)
        .await?;
    let mut rows: Vec<TestCase> = rows.try_collect().await?;
    let next = cut_page(&mut rows, LIMIT, |case| case.number.to_string());
    Ok(Json(Page {
        items: rows.into_iter().map(Into::into).collect(),
        next,
    }))
}

/// Areas in use, for choosing one.
pub async fn areas(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
) -> ApiResult<Json<Vec<String>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let all = state
        .db
        .test_cases()
        .distinct("area", doc! { "project_id": project.id })
        .await?;
    let all = all
        .iter()
        .filter_map(Bson::as_str)
        .filter(|area| !area.is_empty());
    let mut all: Vec<String> = all.map(str::to_owned).collect();
    all.sort_by_key(|area| area.to_lowercase());
    Ok(Json(all))
}

pub async fn create_case(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Body(input): Body<CaseInput>,
) -> ApiResult<(StatusCode, Json<CaseView>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let mut case = TestCase {
        id: ObjectId::new(),
        project_id: project.id,
        number: 0,
        title: String::new(),
        area: String::new(),
        steps: vec![],
        items: vec![],
        rev: 1,
        updated_at: DateTime::now(),
    };
    input.apply(&mut case)?;
    case.number = db.next_test(project.id).await?;
    db.write_all(&[
        Op::Insert(TEST_CASES, to_document(&case)?),
        live::tests_changed(project.id),
    ])
    .await?;
    Ok((StatusCode::CREATED, Json(case.into())))
}

async fn find_case(db: &Db, project: &Project, number: i64) -> ApiResult<TestCase> {
    let filter = doc! { "project_id": project.id, "number": number };
    db.test_cases().find_one(filter).await?.ok_or(NO_CASE)
}

pub async fn update_case(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Address,
    Body(input): Body<CaseInput>,
) -> ApiResult<Json<CaseView>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let mut case = find_case(db, &project, number).await?;
    if input.rev != case.rev {
        return Err(stale());
    }
    let same = doc! { "_id": case.id, "rev": case.rev };
    input.apply(&mut case)?;
    case.rev += 1;
    let mut set = to_document(&case)?;
    set.remove("_id");
    db.write_all(&[
        Op::UpdateOne(TEST_CASES, same, doc! { "$set": set }),
        live::tests_changed(project.id),
    ])
    .await?;
    Ok(Json(case.into()))
}

/// Deletes a test case. Runs keep what they noted about it.
pub async fn remove_case(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Address,
) -> ApiResult<StatusCode> {
    let project = project_for(&state.db, &user, &org, &key, Role::Member).await?;
    let case = find_case(&state.db, &project, number).await?;
    state
        .db
        .write_all(&[
            Op::DeleteOne(TEST_CASES, doc! { "_id": case.id }),
            live::tests_changed(project.id),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Runs ----

#[derive(Default, Serialize)]
pub struct Tally {
    total: usize,
    passed: usize,
    failed: usize,
    blocked: usize,
    skipped: usize,
}

#[derive(Serialize)]
pub struct TestRunView {
    number: i64,
    name: String,
    open: bool,
    created_by_name: String,
    created_at: String,
    tally: Tally,
}

impl From<&TestRun> for TestRunView {
    fn from(r: &TestRun) -> Self {
        let mut tally = Tally {
            total: r.results.len(),
            ..Tally::default()
        };
        for result in &r.results {
            match result.outcome {
                Some(Outcome::Passed) => tally.passed += 1,
                Some(Outcome::Failed) => tally.failed += 1,
                Some(Outcome::Blocked) => tally.blocked += 1,
                Some(Outcome::Skipped) => tally.skipped += 1,
                None => {}
            }
        }
        Self {
            number: r.number,
            name: r.name.clone(),
            open: r.open,
            created_by_name: r.created_by_name.clone(),
            created_at: iso(r.created_at),
            tally,
        }
    }
}

#[derive(Serialize)]
pub struct ResultView {
    case_id: String,
    number: i64,
    title: String,
    area: String,
    steps: Vec<TestStep>,
    outcome: Option<Outcome>,
    note: String,
    /// The bug that was reported for it.
    bug: Option<i64>,
    by_name: Option<String>,
    at: Option<String>,
}

#[derive(Serialize)]
pub struct TestRunDetail {
    #[serde(flatten)]
    summary: TestRunView,
    results: Vec<ResultView>,
}

fn detail(run: &TestRun) -> Json<TestRunDetail> {
    let result = |r: &TestResult| ResultView {
        case_id: r.case_id.to_hex(),
        number: r.number,
        title: r.title.clone(),
        area: r.area.clone(),
        steps: r.steps.clone(),
        outcome: r.outcome,
        note: r.note.clone(),
        bug: r.bug,
        by_name: r.by_name.clone(),
        at: r.at.map(iso),
    };
    Json(TestRunDetail {
        summary: run.into(),
        results: run.results.iter().map(result).collect(),
    })
}

#[derive(Deserialize)]
pub struct After {
    after: Option<i64>,
}

pub async fn test_runs(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Query(params): Query<After>,
) -> ApiResult<Json<Page<TestRunView>>> {
    const LIMIT: usize = 20;
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let mut filter = doc! { "project_id": project.id };
    if let Some(after) = params.after {
        filter.insert("number", doc! { "$lt": after });
    }
    let (newest, limit) = (doc! { "number": -1 }, LIMIT as i64 + 1);
    let rows = state
        .db
        .test_runs()
        .find(filter)
        .sort(newest)
        .limit(limit)
        .await?;
    let mut rows: Vec<TestRun> = rows.try_collect().await?;
    let next = cut_page(&mut rows, LIMIT, |run| run.number.to_string());
    Ok(Json(Page {
        items: rows.iter().map(Into::into).collect(),
        next,
    }))
}

#[derive(Deserialize)]
pub struct NewTestRun {
    name: String,
    /// Areas to test. Empty means all of them.
    #[serde(default)]
    areas: Vec<String>,
}

pub async fn create_run(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Body(input): Body<NewTestRun>,
) -> ApiResult<(StatusCode, Json<TestRunDetail>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let name = text(&input.name, "Name", 1, 120)?;
    let mut filter = doc! { "project_id": project.id };
    if !input.areas.is_empty() {
        filter.insert("area", doc! { "$in": input.areas });
    }
    let order = doc! { "area": 1, "number": 1 };
    let cases = db
        .test_cases()
        .find(filter)
        .sort(order)
        .limit(MAX_IN_RUN as i64 + 1)
        .await?;
    let cases: Vec<TestCase> = cases.try_collect().await?;
    if cases.is_empty() {
        return Err(bad("There are no test cases to go through."));
    }
    if cases.len() > MAX_IN_RUN {
        return Err(bad(format!(
            "A run can have at most {MAX_IN_RUN} test cases. Choose areas."
        )));
    }
    // The run keeps its own copy, so it still says what was tested after a case changes.
    let result = |case: TestCase| TestResult {
        case_id: case.id,
        number: case.number,
        title: case.title,
        area: case.area,
        steps: case.steps,
        outcome: None,
        note: String::new(),
        bug: None,
        by_name: None,
        at: None,
    };
    let run = TestRun {
        id: ObjectId::new(),
        project_id: project.id,
        number: db.next_test_run(project.id).await?,
        name,
        open: true,
        created_by_name: user.name,
        created_at: DateTime::now(),
        results: cases.into_iter().map(result).collect(),
    };
    db.write_all(&[
        Op::Insert(TEST_RUNS, to_document(&run)?),
        live::tests_changed(project.id),
    ])
    .await?;
    Ok((StatusCode::CREATED, detail(&run)))
}

async fn find_run(db: &Db, project: &Project, number: i64) -> ApiResult<TestRun> {
    let filter = doc! { "project_id": project.id, "number": number };
    db.test_runs().find_one(filter).await?.ok_or(NO_RUN)
}

pub async fn show_run(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Address,
) -> ApiResult<Json<TestRunDetail>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    Ok(detail(&find_run(&state.db, &project, number).await?))
}

#[derive(Deserialize)]
pub struct TestRunPatch {
    open: bool,
}

pub async fn update_run(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Address,
    Body(input): Body<TestRunPatch>,
) -> ApiResult<Json<TestRunDetail>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let mut run = find_run(db, &project, number).await?;
    run.open = input.open;
    let set = doc! { "$set": { "open": run.open } };
    db.write_all(&[
        Op::UpdateOne(TEST_RUNS, doc! { "_id": run.id }, set),
        live::tests_changed(project.id),
    ])
    .await?;
    Ok(detail(&run))
}

pub async fn remove_run(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Address,
) -> ApiResult<StatusCode> {
    let project = project_for(&state.db, &user, &org, &key, Role::Member).await?;
    let run = find_run(&state.db, &project, number).await?;
    state
        .db
        .write_all(&[
            Op::DeleteOne(TEST_RUNS, doc! { "_id": run.id }),
            live::tests_changed(project.id),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct ResultInput {
    outcome: Option<Outcome>,
    #[serde(default)]
    note: String,
    bug: Option<i64>,
}

pub async fn set_result(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number, case)): Path<(String, String, i64, String)>,
    Body(input): Body<ResultInput>,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let run = find_run(db, &project, number).await?;
    if !run.open {
        return Err(bad(
            "This test run is closed. Open it again to change results.",
        ));
    }
    let case = object_id(&case, "Test case")?;
    if !run.results.iter().any(|result| result.case_id == case) {
        return Err(NO_CASE);
    }
    // Only this one result changes, so people can work through a run together.
    let set = doc! {
        "results.$.outcome": to_bson(&input.outcome)?,
        "results.$.note": text(&input.note, "Note", 0, 5000)?,
        "results.$.bug": input.bug,
        "results.$.by_name": &user.name,
        "results.$.at": DateTime::now(),
    };
    let this = doc! { "_id": run.id, "open": true, "results.case_id": case };
    db.write_all(&[
        Op::UpdateOne(TEST_RUNS, this, doc! { "$set": set }),
        live::tests_changed(project.id),
    ])
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
