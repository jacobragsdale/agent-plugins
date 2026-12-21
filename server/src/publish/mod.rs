pub(crate) mod archive;
pub(crate) mod bindings;
pub(crate) mod model;
pub(crate) mod plans;
mod repo;
mod service;
#[cfg(test)]
mod tests;

pub use service::claim_publisher;

pub(crate) async fn publish_seeded(
    state: &AppState,
    user: &Identity,
    input: PublishInput,
) -> Result<()> {
    publish_package(state, user, input, None)
        .await
        .map(|_| ())
        .map_err(CheckFailure::into_error)
}

use crate::{AppState, Error, Identity, Result};
use archive::{inspect_archive, prepare_upload, UploadData};
use axum::extract::multipart::{Multipart, MultipartError, MultipartRejection};
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use model::{
    blank, check_target, format_commas, normalize_tags, AdoptGitRequest, CheckFailure,
    DeprecationRequest, PublishInput, ReviewRequest, Visibility, MAX_ARCHIVE_BYTES, MAX_FILES,
    MAX_UPLOAD_REQUEST_BYTES,
};
use repo::{publish_repository, render_markdown, RepositoryInput};
use service::{
    adopt_git, apply_listing_update, compare_digests, decide_review, delete_package, detach_git,
    dry_run_package, list_public_reviews, next_version, publish_package, purge_version,
    set_deprecation, set_revoked, set_yanked, DigestComparison,
};

const PUBLISH_FORM_HINT: &str = "Upload with multipart/form-data: an archive, or files with one paths value each, plus the other fields.";
const REPO_FORM_HINT: &str = "Upload with multipart/form-data: the repository as a zip in archive, plus optional dryRun, prune, sourceRepoUrl, sourceBranch, sourceCommit, and changelog.";
const MAX_TEXT_FIELD_BYTES: usize = 64 * 1024;

pub fn routes() -> Router<AppState> {
    let publish_route =
        post(publish_handler).layer(DefaultBodyLimit::max(MAX_UPLOAD_REQUEST_BYTES));
    let repo_route =
        post(publish_repo_handler).layer(DefaultBodyLimit::max(MAX_UPLOAD_REQUEST_BYTES));

    Router::new()
        .merge(bindings::routes())
        .merge(plans::routes())
        .route("/packages/{ns}/{packageId}/versions", publish_route)
        .route("/namespaces/{ns}/publish-repo", repo_route)
        .route(
            "/packages/{ns}/{packageId}/versions/{version}/yank",
            put(yank_handler).delete(unyank_handler),
        )
        .route(
            "/packages/{ns}/{packageId}/revoke",
            put(revoke_handler).delete(unrevoke_handler),
        )
        .route(
            "/packages/{ns}/{packageId}/deprecation",
            put(deprecate_handler).delete(undeprecate_handler),
        )
        .route(
            "/packages/{ns}/{packageId}/adopt-git",
            post(adopt_git_handler),
        )
        .route(
            "/packages/{ns}/{packageId}/detach-git",
            post(detach_git_handler),
        )
        .route("/packages/{ns}/{packageId}", delete(delete_package_handler))
        .route(
            "/admin/packages/{ns}/{packageId}/versions/{version}",
            delete(purge_version_handler),
        )
        .route("/admin/reviews", get(list_reviews_handler))
        .route("/admin/reviews/{ns}/{packageId}", post(review_handler))
}

async fn publish_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
    headers: HeaderMap,
    multipart: std::result::Result<Multipart, MultipartRejection>,
) -> Result<Response> {
    check_target(&user, &ns, &package_id)?;
    if user.token.as_ref().is_some_and(|t| t.binding_id.is_some()) {
        return Err(Error::forbidden(
            "This publish token only publishes from its Git repository. Use `agent-plugins publish-repo` in that repository's pipeline.",
        ));
    }
    ensure_multipart(&headers, PUBLISH_FORM_HINT)?;
    let mut form = unwrap_multipart(multipart)?;

    let mut archive: Option<Vec<u8>> = None;
    let mut files: Vec<Vec<u8>> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut visibility_raw: Option<String> = None;
    let mut groups_raw: Vec<String> = Vec::new();
    let mut tags_raw: Vec<String> = Vec::new();
    let mut version_raw: Option<String> = None;
    let mut changelog_raw: Option<String> = None;
    let mut dry_run_raw: Option<String> = None;
    let mut if_plan_raw: Option<String> = None;
    let mut total_upload_bytes = 0usize;

    while let Some(field) = form.next_field().await.map_err(map_multipart_error)? {
        let Some(field_name) = field.name().map(str::to_string) else {
            continue;
        };
        match field_name.as_str() {
            "archive" => {
                let bytes = read_bounded_bytes(
                    field,
                    &mut total_upload_bytes,
                    "The upload is larger than the 50 MB limit.",
                )
                .await?;
                if !bytes.is_empty() && archive.is_none() {
                    archive = Some(bytes);
                }
            }
            "files" => {
                if files.len() >= MAX_FILES {
                    return Err(Error::invalid(format!(
                        "An upload holds at most {} files; this one has more.",
                        format_commas(MAX_FILES)
                    )));
                }
                let bytes = read_bounded_bytes(
                    field,
                    &mut total_upload_bytes,
                    "The upload is larger than the 50 MB limit.",
                )
                .await?;
                files.push(bytes);
            }
            "paths" => {
                if paths.len() > MAX_FILES {
                    return Err(Error::invalid(format!(
                        "An upload holds at most {} files; this one has more.",
                        format_commas(MAX_FILES)
                    )));
                }
                paths.push(read_bounded_text(field).await?);
            }
            "name" => name = optional_field(read_bounded_text(field).await?),
            "description" => description = optional_field(read_bounded_text(field).await?),
            "visibility" => visibility_raw = optional_field(read_bounded_text(field).await?),
            "groups" => {
                let value = read_bounded_text(field).await?;
                for part in value.split(',') {
                    let trimmed = part.trim();
                    if !trimmed.is_empty() {
                        groups_raw.push(trimmed.to_string());
                    }
                }
            }
            "tags" => {
                let value = read_bounded_text(field).await?;
                for part in value.split(',') {
                    let trimmed = part.trim();
                    if !trimmed.is_empty() {
                        tags_raw.push(trimmed.to_string());
                    }
                }
            }
            "version" => version_raw = optional_field(read_bounded_text(field).await?),
            "changelog" => changelog_raw = optional_field(read_bounded_text(field).await?),
            "dryRun" => dry_run_raw = optional_field(read_bounded_text(field).await?),
            "ifPlan" => if_plan_raw = optional_field(read_bounded_text(field).await?),
            _ => {}
        }
    }

    if archive.as_ref().is_none_or(Vec::is_empty) && files.is_empty() {
        return Err(Error::invalid("The form has no archive and no files."));
    }
    if files.len() != paths.len() {
        return Err(Error::invalid(format!(
            "Send one paths value for each file: the form has {} files and {} paths.",
            files.len(),
            paths.len()
        )));
    }

    let visibility = match visibility_raw.as_deref() {
        None => None,
        Some(value) => Some(Visibility::parse_wire(value)?),
    };
    let groups = if groups_raw.is_empty() {
        Vec::new()
    } else {
        crate::access::rules::check_may_set_groups(&state, &user, &ns).await?;
        crate::access::rules::clean_groups(groups_raw)?
    };

    let upload = UploadData {
        namespace: ns.clone(),
        package_id: package_id.clone(),
        files: paths.into_iter().zip(files).collect(),
        archive,
        name,
        description,
    };
    let prepared_archive = prepare_upload(upload).await?;
    let tags = normalize_tags(&tags_raw)?;
    let explicit_version = version_raw.is_some();
    let version = match version_raw {
        Some(v) => v,
        None => next_version(&state.db, &ns, &package_id).await?,
    };

    let if_plan = match if_plan_raw.as_deref() {
        None => None,
        Some(raw) => Some(plans::parse_plan_id(raw)?),
    };

    let pre_checked = if !explicit_version {
        Some(
            inspect_archive(&ns, &package_id, prepared_archive.clone())
                .await
                .map_err(CheckFailure::into_error)?,
        )
    } else {
        None
    };

    if !explicit_version && groups.is_empty() && dry_run_raw.as_deref() != Some("true") {
        if let Some(checked) = &pre_checked {
            if matches!(
                compare_digests(&state, &ns, &package_id, checked).await?,
                DigestComparison::MetadataOnly { .. }
            ) {
                let archive_digest = agent_plugins_package::hash::sha256_hex(&prepared_archive);
                if let Some(plan_id) = if_plan {
                    let mut conn = state.db.acquire().await?;
                    let Some(plan) = plans::load_plan(&mut conn, plan_id).await? else {
                        return Err(plans::plan_drift(format!(
                            "Publish plan {plan_id} was not found. Run --dry-run again."
                        )));
                    };
                    if plan.status == "applied"
                        && plan.actor.eq_ignore_ascii_case(&user.account)
                        && plan.namespace == ns
                        && plan.package_id.as_deref() == Some(package_id.as_str())
                        && plan.archive_digest == archive_digest
                    {
                        if let Some(recorded) = plan.result_json {
                            if let Ok(ver) =
                                serde_json::from_value::<model::PublishedVersion>(recorded.0)
                            {
                                return Ok((StatusCode::OK, Json(ver)).into_response());
                            }
                        }
                    }
                    if plan.status != "pending" || plan.archive_digest != archive_digest {
                        return Err(plans::plan_drift(format!(
                            "Publish plan {plan_id} no longer matches this upload. Run --dry-run again."
                        )));
                    }
                }
                let (ver, _) =
                    apply_listing_update(&state, &user, &ns, &package_id, checked, None, false)
                        .await
                        .map_err(CheckFailure::into_error)?;
                if let Some(plan_id) = if_plan {
                    let mut conn = state.db.acquire().await?;
                    let recorded = serde_json::to_value(&ver).unwrap_or(serde_json::Value::Null);
                    plans::mark_applied(&mut conn, plan_id, "applied", &recorded).await?;
                }
                return Ok((StatusCode::OK, Json(ver)).into_response());
            }
        }
    }

    let request = PublishInput {
        namespace: ns.clone(),
        package_id: package_id.clone(),
        version,
        tags,
        changelog: changelog_raw,
        archive: prepared_archive,
        visibility,
        groups,
        provenance: None,
        if_plan,
    };

    if dry_run_raw.as_deref() == Some("true") {
        let preview = dry_run_package(&state, &user, &request, pre_checked)
            .await
            .map_err(CheckFailure::into_error)?;
        return Ok((StatusCode::OK, Json(preview)).into_response());
    }

    let committed = publish_package(&state, &user, request, pre_checked)
        .await
        .map_err(CheckFailure::into_error)?;
    if committed.created {
        let location = format!("/api/v2/packages/{ns}/{package_id}");
        Ok((
            StatusCode::CREATED,
            [(header::LOCATION, location)],
            Json(committed.version),
        )
            .into_response())
    } else {
        Ok((StatusCode::OK, Json(committed.version)).into_response())
    }
}

async fn publish_repo_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    headers: HeaderMap,
    multipart: std::result::Result<Multipart, MultipartRejection>,
) -> Result<Response> {
    ensure_multipart(&headers, REPO_FORM_HINT)?;
    let mut form = unwrap_multipart(multipart)?;

    let mut archive: Option<Vec<u8>> = None;
    let mut dry_run_raw: Option<String> = None;
    let mut prune_raw: Option<String> = None;
    let mut source_repo_url: Option<String> = None;
    let mut source_branch: Option<String> = None;
    let mut source_commit: Option<String> = None;
    let mut source_root: Option<String> = None;
    let mut run_url: Option<String> = None;
    let mut changelog: Option<String> = None;
    let mut if_plan_raw: Option<String> = None;
    let mut total_upload_bytes = 0usize;

    while let Some(field) = form.next_field().await.map_err(map_multipart_error)? {
        let Some(field_name) = field.name().map(str::to_string) else {
            continue;
        };
        match field_name.as_str() {
            "archive" => {
                let bytes = read_bounded_bytes(
                    field,
                    &mut total_upload_bytes,
                    "The repository is larger than the 50 MB limit. Archive only the folder that holds the skills.",
                )
                .await?;
                if !bytes.is_empty() && archive.is_none() {
                    archive = Some(bytes);
                }
            }
            "dryRun" => dry_run_raw = optional_field(read_bounded_text(field).await?),
            "prune" => prune_raw = optional_field(read_bounded_text(field).await?),
            "sourceRepoUrl" => source_repo_url = optional_field(read_bounded_text(field).await?),
            "sourceBranch" => source_branch = optional_field(read_bounded_text(field).await?),
            "sourceCommit" => source_commit = optional_field(read_bounded_text(field).await?),
            "sourceRoot" => source_root = optional_field(read_bounded_text(field).await?),
            "runUrl" => run_url = optional_field(read_bounded_text(field).await?),
            "changelog" => changelog = optional_field(read_bounded_text(field).await?),
            "ifPlan" => if_plan_raw = optional_field(read_bounded_text(field).await?),
            _ => {}
        }
    }

    let Some(archive_bytes) = archive.filter(|bytes| !bytes.is_empty()) else {
        return Err(Error::invalid(
            "The form has no archive. Send the repository as a zip, for example from git archive --format=zip HEAD.",
        ));
    };

    let if_plan = match if_plan_raw.as_deref() {
        None => None,
        Some(raw) => Some(plans::parse_plan_id(raw)?),
    };

    let report = publish_repository(
        &state,
        &user,
        RepositoryInput {
            namespace: ns,
            archive: archive_bytes,
            dry_run: dry_run_raw.as_deref() == Some("true"),
            prune: prune_raw.as_deref() == Some("true"),
            source_repo_url,
            source_branch,
            source_commit,
            source_root,
            run_url,
            changelog,
            if_plan,
        },
    )
    .await?;

    let status = if report.failed {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };

    if wants_markdown(&headers) {
        let base_url = state
            .config
            .value("Server__PublicBaseUrl", "https://localhost:8080");
        let markdown = render_markdown(&report, &base_url);
        return Ok((
            status,
            [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
            markdown,
        )
            .into_response());
    }

    Ok((status, Json(report)).into_response())
}

async fn yank_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id, version)): Path<(String, String, String)>,
) -> Result<StatusCode> {
    set_yanked(&state, &user, &ns, &package_id, &version, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unyank_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id, version)): Path<(String, String, String)>,
) -> Result<StatusCode> {
    set_yanked(&state, &user, &ns, &package_id, &version, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<StatusCode> {
    set_revoked(&state, &user, &ns, &package_id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unrevoke_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<StatusCode> {
    set_revoked(&state, &user, &ns, &package_id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn deprecate_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
    body: std::result::Result<Json<DeprecationRequest>, JsonRejection>,
) -> Result<StatusCode> {
    let Json(request) = body.map_err(map_json_rejection)?;
    set_deprecation(&state, &user, &ns, &package_id, Some(request)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn undeprecate_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<StatusCode> {
    set_deprecation(&state, &user, &ns, &package_id, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn adopt_git_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
    body: std::result::Result<Json<AdoptGitRequest>, JsonRejection>,
) -> Result<StatusCode> {
    let Json(request) = body.map_err(map_json_rejection)?;
    adopt_git(&state, &user, &ns, &package_id, request).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn detach_git_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<StatusCode> {
    detach_git(&state, &user, &ns, &package_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_package_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<StatusCode> {
    delete_package(&state, &user, &ns, &package_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn purge_version_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id, version)): Path<(String, String, String)>,
) -> Result<StatusCode> {
    purge_version(&state, &user, &ns, &package_id, &version).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_reviews_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<Json<Vec<model::PublicReview>>> {
    Ok(Json(list_public_reviews(&state, &user).await?))
}

async fn review_handler(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
    body: std::result::Result<Json<ReviewRequest>, JsonRejection>,
) -> Result<StatusCode> {
    let Json(request) = body.map_err(map_json_rejection)?;
    decide_review(&state, &user, &ns, &package_id, request).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn ensure_multipart(headers: &HeaderMap, expected: &str) -> Result<()> {
    let is_multipart = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|ct| ct.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("multipart/form-data"));
    if !is_multipart {
        return Err(Error::new(415, expected));
    }
    Ok(())
}

fn unwrap_multipart(
    result: std::result::Result<Multipart, MultipartRejection>,
) -> Result<Multipart> {
    result.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Error::new(
                413,
                format!(
                    "The request is larger than the {} MB limit.",
                    MAX_ARCHIVE_BYTES / 1024 / 1024
                ),
            )
        } else {
            Error::new(
                400,
                format!(
                    "The upload form could not be read: {}",
                    rejection.body_text()
                ),
            )
        }
    })
}

fn map_multipart_error(err: MultipartError) -> Error {
    if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
        Error::new(
            413,
            format!(
                "The request is larger than the {} MB limit.",
                MAX_ARCHIVE_BYTES / 1024 / 1024
            ),
        )
    } else {
        Error::new(
            400,
            format!("The upload form could not be read: {}", err.body_text()),
        )
    }
}

fn map_json_rejection(rejection: JsonRejection) -> Error {
    let status = rejection.status().as_u16();
    Error::new(if status == 415 { 415 } else { 400 }, rejection.body_text())
}

async fn read_bounded_bytes(
    mut field: axum::extract::multipart::Field<'_>,
    total: &mut usize,
    limit_message: &str,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(map_multipart_error)? {
        *total = total
            .checked_add(chunk.len())
            .ok_or_else(|| Error::new(413, limit_message))?;
        if *total > MAX_ARCHIVE_BYTES {
            return Err(Error::new(413, limit_message));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn read_bounded_text(mut field: axum::extract::multipart::Field<'_>) -> Result<String> {
    let mut out = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(map_multipart_error)? {
        if out.len().saturating_add(chunk.len()) > MAX_TEXT_FIELD_BYTES {
            return Err(Error::invalid(
                "A form text field exceeds the allowed size.",
            ));
        }
        out.extend_from_slice(&chunk);
    }
    String::from_utf8(out)
        .map_err(|_| Error::new(400, "The upload form contains invalid UTF-8 text."))
}

fn optional_field(text: String) -> Option<String> {
    blank(Some(&text))
}

fn wants_markdown(headers: &HeaderMap) -> bool {
    headers.get_all(header::ACCEPT).iter().any(|value| {
        value.to_str().ok().is_some_and(|text| {
            text.split(',').any(|part| {
                part.split(';')
                    .next()
                    .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/markdown"))
            })
        })
    })
}
