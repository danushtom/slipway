//! Package feeds. npm speaks its own language with a registry, which the addresses under
//! `npm` understand. Anything else can be kept as plain files with a name and a version.

use axum::{
    Json,
    body::{Body as RawBody, Bytes},
    extract::State,
    http::{HeaderMap, StatusCode, header::HOST},
    response::Response,
};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, DateTime, Document, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha512};

use super::{Path, Query, iso};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{Db, KEPT, Op, PACKAGES},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Kept, KeptFor, Package, PackageKind, Project, Role, User},
    store::{self, Stored, give_back},
};

const MISSING: ApiError = ApiError::NotFound("Package not found.");
/// npm sends a package as one piece of JSON, which has to be held in memory.
pub const MAX_NPM: usize = 100 * 1024 * 1024;
const MAX_FILE: i64 = 1024 * 1024 * 1024;

#[derive(Serialize)]
pub struct FileView {
    name: String,
    size: i64,
    sha256: String,
}

#[derive(Serialize)]
pub struct VersionView {
    version: String,
    added_by: String,
    created_at: String,
    files: Vec<FileView>,
}

#[derive(Serialize)]
pub struct PackageView {
    kind: PackageKind,
    name: String,
    description: String,
    /// Newest first.
    versions: Vec<VersionView>,
}

type ProjectAddress = Path<(String, String)>;

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
) -> ApiResult<Json<Vec<PackageView>>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let order = doc! { "name": 1, "_id": -1 };
    let all = db
        .packages()
        .find(doc! { "project_id": project.id })
        .sort(order)
        .limit(5000)
        .await?;
    let all: Vec<Package> = all.try_collect().await?;
    let files = doc! { "project_id": project.id, "kept_for": "package" };
    let files: Vec<Kept> = db
        .kept_files()
        .find(files)
        .sort(doc! { "name": 1 })
        .await?
        .try_collect()
        .await?;
    let mut views: Vec<PackageView> = Vec::new();
    for package in all {
        let own = files.iter().filter(|file| {
            file.package.as_deref() == Some(&package.name)
                && file.version.as_deref() == Some(&package.version)
        });
        let own = own.map(|file| FileView {
            name: file.name.clone(),
            size: file.size,
            sha256: file.sha256.clone(),
        });
        let files = own.collect();
        let version = VersionView {
            version: package.version,
            added_by: package.added_by,
            created_at: iso(package.created_at),
            files,
        };
        match views.last_mut() {
            Some(last) if last.name == package.name && last.kind == package.kind => {
                last.versions.push(version);
            }
            _ => views.push(PackageView {
                kind: package.kind,
                name: package.name,
                description: package.description,
                versions: vec![version],
            }),
        }
    }
    Ok(Json(views))
}

#[derive(Deserialize)]
pub struct Which {
    name: String,
    version: String,
}

/// Deletes one version of a package.
pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Query(which): Query<Which>,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Admin).await?;
    let this = doc! { "project_id": project.id, "name": &which.name, "version": &which.version };
    let files = files_of(db, &project, &which.name, &which.version).await?;
    let ids: Vec<ObjectId> = files.iter().map(|file| file.id).collect();
    let size = files.iter().map(|file| file.size).sum();
    db.write_all(&[
        Op::DeleteOne(PACKAGES, this),
        Op::DeleteMany(KEPT, doc! { "_id": { "$in": &ids } }),
        give_back(project.org_id, size),
        live::packages_changed(project.id),
    ])
    .await?;
    db.delete_files(&ids).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn files_of(db: &Db, project: &Project, name: &str, version: &str) -> ApiResult<Vec<Kept>> {
    let filter = doc! {
        "project_id": project.id, "kept_for": "package", "package": name, "version": version,
    };
    Ok(db.kept_files().find(filter).await?.try_collect().await?)
}

async fn send(state: &AppState, project: &Project, name: &str, file: &str) -> ApiResult<Response> {
    let filter = doc! {
        "project_id": project.id, "kept_for": "package", "package": name, "name": file,
    };
    let kept = state
        .db
        .kept_files()
        .find_one(filter)
        .await?
        .ok_or(MISSING)?;
    store::send(
        &state.db,
        kept.id,
        file,
        "application/octet-stream",
        kept.size,
    )
    .await
}

fn kept(project: &Project, user: &User, name: &str, version: &str, file: &str, s: &Stored) -> Kept {
    Kept {
        id: s.id,
        org_id: project.org_id,
        project_id: project.id,
        kept_for: KeptFor::Package,
        run_id: None,
        job: None,
        package: Some(name.into()),
        version: Some(version.into()),
        name: file.into(),
        size: s.size,
        sha256: s.sha256.clone(),
        added_by: user.name.clone(),
        created_at: DateTime::now(),
        expires_at: None,
    }
}

async fn save(
    state: &AppState,
    project: &Project,
    stored: Stored,
    mut ops: Vec<Op>,
) -> ApiResult<()> {
    ops.push(stored.room());
    ops.push(live::packages_changed(project.id));
    let saved = state.db.write_all(&ops).await;
    if saved.is_err() {
        state.db.delete_files(&[stored.id]).await;
    }
    saved
}

fn is_part(value: &str) -> bool {
    (1..=100).contains(&value.len())
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c))
}

// ---- Plain files ----

type FileAddress = Path<(String, String, String, String, String)>;

/// The body is the file. A version can have several files, but none can be replaced: whoever
/// uses a version has to be able to rely on what it is.
pub async fn put_file(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, version, file)): FileAddress,
    headers: HeaderMap,
    body: RawBody,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    if ![&name, &version, &file]
        .into_iter()
        .all(|part| is_part(part))
    {
        return Err(bad(
            "Names can have letters, digits, dots, hyphens, underscores and plus.",
        ));
    }
    let this = doc! { "project_id": project.id, "name": &name, "version": &version };
    let known = db.packages().find_one(this).await?;
    if known
        .as_ref()
        .is_some_and(|known| known.kind != PackageKind::Files)
    {
        return Err(ApiError::Conflict(
            "An npm package has this name already.".into(),
        ));
    }
    let files = files_of(db, &project, &name, &version).await?;
    if files.iter().any(|kept| kept.name == file) {
        return Err(ApiError::Conflict(format!(
            "{name} {version} already has a file {file}."
        )));
    }
    let stored = store::receive(db, project.org_id, &file, MAX_FILE, &headers, body).await?;
    let record = kept(&project, &user, &name, &version, &file, &stored);
    let mut ops = vec![Op::Insert(KEPT, to_document(&record)?)];
    if known.is_none() {
        let package = Package {
            id: ObjectId::new(),
            project_id: project.id,
            kind: PackageKind::Files,
            name,
            version,
            description: String::new(),
            about: None,
            tags: vec![],
            added_by: user.name,
            created_at: DateTime::now(),
        };
        ops.push(Op::Insert(PACKAGES, to_document(&package)?));
    }
    save(&state, &project, stored, ops).await?;
    Ok(StatusCode::CREATED)
}

pub async fn get_file(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, version, file)): FileAddress,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let files = files_of(&state.db, &project, &name, &version).await?;
    let kept = files
        .into_iter()
        .find(|kept| kept.name == file)
        .ok_or(MISSING)?;
    store::send(
        &state.db,
        kept.id,
        &file,
        "application/octet-stream",
        kept.size,
    )
    .await
}

// ---- npm ----

fn is_npm_name(name: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['.', '_', '-'])
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
    };
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(s, n)| part(s) && part(n)),
            None => part(name),
        }
}

async fn npm_versions(db: &Db, project: &Project, name: &str) -> ApiResult<Vec<Package>> {
    let filter = doc! { "project_id": project.id, "kind": "npm", "name": name };
    Ok(db
        .packages()
        .find(filter)
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?)
}

/// Everything npm wants to know about a package before it picks a version.
pub async fn npm_about(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let all = npm_versions(&state.db, &project, &name).await?;
    let newest = all.last().ok_or(MISSING)?;
    let scheme = if state.secure_cookie { "https" } else { "http" };
    let host = headers
        .get(HOST)
        .and_then(|host| host.to_str().ok())
        .unwrap_or("localhost");
    let base = format!(
        "{scheme}://{host}/api/orgs/{org}/projects/{key}/npm/{}",
        name.replace('/', "%2f")
    );
    let mut tags = Map::new();
    let (mut versions, mut times) = (Map::new(), Map::new());
    for package in &all {
        let about = package.about.as_deref().unwrap_or("{}");
        let mut about: Value = serde_json::from_str(about).unwrap_or_default();
        about["dist"]["tarball"] = json!(format!("{base}/-/{}", npm_file(&name, &package.version)));
        versions.insert(package.version.clone(), about);
        times.insert(package.version.clone(), json!(iso(package.created_at)));
        for tag in &package.tags {
            tags.insert(tag.clone(), json!(package.version));
        }
    }
    // The version that had the tag may have been deleted.
    tags.entry("latest")
        .or_insert_with(|| json!(newest.version));
    Ok(Json(json!({
        "_id": name, "name": name, "description": newest.description,
        "dist-tags": tags, "versions": versions, "time": times,
    })))
}

fn npm_file(name: &str, version: &str) -> String {
    format!("{}-{version}.tgz", name.rsplit('/').next().unwrap_or(name))
}

pub async fn npm_download(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, file)): Path<(String, String, String, String)>,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    send(&state, &project, &name, &file).await
}

/// `npm publish`.
pub async fn npm_publish(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let wrong = || bad("That is not a package npm would send.");
    if !is_npm_name(&name) {
        return Err(bad("That is not a valid name for an npm package."));
    }
    let mut sent: Value = serde_json::from_slice(&body).map_err(|_| wrong())?;
    let versions = sent["versions"].as_object_mut().ok_or_else(wrong)?;
    let (version, about) = versions.iter_mut().next().ok_or_else(wrong)?;
    let (version, about) = (version.clone(), about.take());
    if !is_part(&version) || about["name"] != name.as_str() || about["version"] != version.as_str()
    {
        return Err(wrong());
    }
    let same = doc! { "project_id": project.id, "name": &name, "version": &version };
    if db.packages().find_one(same).await?.is_some() {
        // npm expects this answer, and tells people to raise the version.
        return Err(ApiError::Forbidden(
            "This version is published already. Use a new one.",
        ));
    }
    let files = sent["_attachments"].as_object().ok_or_else(wrong)?;
    let data = files
        .values()
        .next()
        .and_then(|file| file["data"].as_str())
        .ok_or_else(wrong)?;
    let data = BASE64.decode(data).map_err(|_| wrong())?;
    if let Some(given) = about["dist"]["integrity"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha512-"))
        && given != BASE64.encode(Sha512::digest(&data))
    {
        return Err(bad("The package was damaged on its way. Try again."));
    }
    let tags = sent["dist-tags"].as_object().map(|tags| {
        let own = tags
            .iter()
            .filter(|(_, tagged)| *tagged == version.as_str());
        own.map(|(tag, _)| tag.clone())
            .filter(|tag| is_part(tag))
            .collect::<Vec<_>>()
    });
    let tags = tags.unwrap_or_default();

    let file = npm_file(&name, &version);
    let empty = HeaderMap::new();
    let stored = store::receive(
        db,
        project.org_id,
        &file,
        MAX_NPM as i64,
        &empty,
        data.into(),
    )
    .await?;
    let record = kept(&project, &user, &name, &version, &file, &stored);
    let package = Package {
        id: ObjectId::new(),
        project_id: project.id,
        kind: PackageKind::Npm,
        name: name.clone(),
        version,
        description: about["description"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect(),
        about: Some(about.to_string()),
        tags: tags.clone(),
        added_by: user.name,
        created_at: DateTime::now(),
    };
    let others: Document = doc! { "project_id": project.id, "kind": "npm", "name": &name };
    let ops = vec![
        // A tag is on one version at a time.
        Op::UpdateMany(
            PACKAGES,
            others,
            doc! { "$pull": { "tags": { "$in": tags } } },
        ),
        Op::Insert(KEPT, to_document(&record)?),
        Op::Insert(PACKAGES, to_document(&package)?),
    ];
    save(&state, &project, stored, ops).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "ok": true, "id": Bson::from(name) })),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_packages() {
        for name in ["left-pad", "@acme/ui", "a.b_c"] {
            assert!(is_npm_name(name), "{name}");
        }
        for name in [
            "", "Upper", "@acme", "@/x", "a/b", "../x", ".hidden", "@a/b/c", "a b",
        ] {
            assert!(!is_npm_name(name), "{name}");
        }
        assert_eq!(npm_file("@acme/ui", "1.0.0"), "ui-1.0.0.tgz");
        assert!(is_part("1.0.0-beta+2") && !is_part("..") && !is_part("a/b"));
    }
}
