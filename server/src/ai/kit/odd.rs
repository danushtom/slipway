//! What stands out, found by plain rules, so that it is there without AI too.

use crate::ai::{
    door::{Door, part},
    watch::{Finding, Level},
};
use crate::{AppState, auth::Here, error::ApiResult, routes::today};
use serde_json::Value;

pub async fn unusual(_state: &AppState, here: &Here, door: &Door) -> ApiResult<Vec<Finding>> {
    let path = format!(
        "/orgs/{}/overview?today={}&tz=UTC",
        part(&here.org.slug),
        today()
    );
    let board: Value = door.get(&path).await.unwrap_or_default();
    let mut found = Vec::new();
    ends_soon(&board, &today().to_string(), &mut found);
    stands_still(&board, &mut found);
    mostly_red(&board, &mut found);
    mostly_bugs(&board, &mut found);
    piles_up(&board, &mut found);
    Ok(found)
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn count(value: &Value, name: &str) -> i64 {
    value[name].as_i64().unwrap_or_default()
}

fn word<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

/// A sprint that is over in two days, with much left to do.
fn ends_soon(board: &Value, today: &str, found: &mut Vec<Finding>) {
    let day = |text: &str| text.parse::<chrono::NaiveDate>().ok();
    for sprint in list(&board["sprints"]) {
        let (Some(end), Some(today)) = (day(word(sprint, "end")), day(today)) else {
            continue;
        };
        let (all, done) = (count(sprint, "all"), count(sprint, "done"));
        if (end - today).num_days() <= 2 && all >= 5 && done * 10 < all * 6 {
            let (project, name) = (word(sprint, "project"), word(sprint, "name"));
            found.push(Finding {
                level: Level::Look,
                title: format!(
                    "{name} of {project} ends soon with {} of {all} items left",
                    all - done
                ),
                why: format!("It ends on {end}. What does not fit can move to the next sprint."),
                to: format!("p/{project}/sprints"),
                ask: format!(
                    "What is left in {name} of {project}, and what should move to the next sprint?"
                ),
            });
        }
    }
}

fn stands_still(board: &Value, found: &mut Vec<Finding>) {
    let still = &board["still"];
    let Some(first) = still["items"].get(0) else {
        return;
    };
    let (project, number, all) = (
        word(first, "project"),
        count(first, "number"),
        count(still, "count"),
    );
    found.push(Finding {
        level: Level::Look,
        title: if all == 1 { format!("{project}-{number} has not moved for two weeks") } else { format!("{all} items in work have not moved for two weeks") },
        why: format!("{}{project}-{number}: {}", if all == 1 { "" } else { "The longest: " }, word(first, "title")),
        to: format!("p/{project}/backlog?item={number}"),
        ask: "Which items in work have not moved for two weeks, who has them, and what are they waiting for?".into(),
    });
}

fn mostly_red(board: &Value, found: &mut Vec<Finding>) {
    for one in list(&board["runs"]) {
        let (passed, failed, project) = (
            count(one, "passed"),
            count(one, "failed"),
            word(one, "project"),
        );
        if failed >= 3 && failed > passed {
            found.push(Finding {
                level: Level::Alarm,
                title: format!("Most pipelines of {project} fail"),
                why: format!("{failed} failed and {passed} passed lately."),
                to: format!("p/{project}/pipelines"),
                ask: format!(
                    "Why do the pipelines of {project} fail? Look at the log of the last one."
                ),
            });
        }
    }
}

fn mostly_bugs(board: &Value, found: &mut Vec<Finding>) {
    for one in list(&board["projects"]) {
        let (open, bugs, project) = (
            count(one, "all") - count(one, "done"),
            count(one, "bugs"),
            word(one, "key"),
        );
        if bugs >= 10 && bugs * 2 > open {
            found.push(Finding {
                level: Level::Look,
                title: format!("More than half of the open work in {project} is bugs"),
                why: format!("{bugs} of {open} open items."),
                to: format!("p/{project}/backlog"),
                ask: format!(
                    "Which open bugs of {project} belong together, and which matter most?"
                ),
            });
        }
    }
}

/// Over the last four weeks, much more was added than finished.
fn piles_up(board: &Value, found: &mut Vec<Finding>) {
    let weeks: Vec<&Value> = list(&board["weeks"]).collect();
    let last = &weeks[weeks.len().saturating_sub(4)..];
    let sum = |name: &str| last.iter().map(|week| count(week, name)).sum::<i64>();
    let (made, finished) = (sum("created"), sum("finished"));
    if made - finished >= 15 && made >= finished * 2 {
        found.push(Finding {
            level: Level::Look,
            title: "Work comes in much faster than it is finished".into(),
            why: format!("{made} items were added in the last four weeks, and {finished} finished."),
            to: String::new(),
            ask: "Where do the new items of the last four weeks come from, and which could wait or go?".into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn titles(board: Value) -> Vec<String> {
        let mut found = Vec::new();
        ends_soon(&board, "2026-03-10", &mut found);
        stands_still(&board, &mut found);
        mostly_red(&board, &mut found);
        mostly_bugs(&board, &mut found);
        piles_up(&board, &mut found);
        found.into_iter().map(|one| one.title).collect()
    }

    #[test]
    fn a_healthy_team_hears_nothing() {
        assert!(titles(json!({})).is_empty());
        let fine = json!({
            "sprints": [{ "project": "WEB", "name": "Sprint 3", "end": "2026-03-11", "all": 10, "done": 8 }],
            "still": { "count": 0, "items": [] }, "runs": [{ "project": "WEB", "passed": 9, "failed": 3 }],
            "projects": [{ "key": "WEB", "all": 60, "done": 20, "bugs": 12 }], "weeks": [{ "created": 9, "finished": 8 }],
        });
        assert!(titles(fine).is_empty());
    }

    #[test]
    fn what_goes_wrong_stands_out() {
        let board = json!({
            "sprints": [{ "project": "WEB", "name": "Sprint 3", "end": "2026-03-11", "all": 10, "done": 2 }, { "project": "OPS", "name": "Sprint 9", "end": "2026-03-20", "all": 10, "done": 2 }],
            "still": { "count": 1, "items": [{ "project": "WEB", "number": 4, "title": "Search" }] }, "runs": [{ "project": "WEB", "passed": 1, "failed": 3 }],
            "projects": [{ "key": "WEB", "all": 30, "done": 10, "bugs": 12 }], "weeks": [{ "created": 90, "finished": 0 }, { "created": 9, "finished": 1 }, { "created": 9, "finished": 1 }, { "created": 9, "finished": 0 }, { "created": 9, "finished": 1 }],
        });
        assert_eq!(
            titles(board),
            [
                "Sprint 3 of WEB ends soon with 8 of 10 items left",
                "WEB-4 has not moved for two weeks",
                "Most pipelines of WEB fail",
                "More than half of the open work in WEB is bugs",
                "Work comes in much faster than it is finished",
            ]
        );
    }
}
