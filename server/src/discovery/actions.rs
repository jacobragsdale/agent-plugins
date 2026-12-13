use super::catalog::{self, parse_semver};
use super::guidance::ordinal_cmp;
use crate::access::View;
use crate::{db, AppState, Error, Identity, Result};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::HashSet;
use std::sync::OnceLock;
use uuid::Uuid;

const MAX_EXCLUSIONS: usize = 100;
const MAX_FEEDBACK_TEXT: usize = 4_000;
const MAX_PENDING_REVIEWS: i64 = 20;
const REVIEW_TTL_MINUTES: i64 = 10;
const OFFICIAL_NAMESPACE: &str = "official";

#[derive(Clone, Debug)]
pub(crate) struct DiscoveryProfile {
    pub automatic: bool,
    pub official_only: bool,
    pub exclusions: Vec<String>,
    pub revision: Uuid,
}

#[derive(Clone, Debug, sqlx::FromRow)]
pub(crate) struct DiscoveryReview {
    pub id: Uuid,
    pub action: String,
    pub payload: String,
    pub summary: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preferences {
    pub mode: String,
    pub official_only: bool,
    pub exclusions: Vec<String>,
    pub revision: Uuid,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PreferencesPayload {
    #[serde(alias = "mode")]
    mode: String,
    #[serde(alias = "officialOnly")]
    official_only: bool,
    #[serde(alias = "exclusions")]
    exclusions: Vec<String>,
    #[serde(alias = "revision")]
    revision: Uuid,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RecommendationPayload {
    #[serde(alias = "team")]
    team: String,
    #[serde(alias = "component")]
    component: String,
    #[serde(alias = "selection")]
    selection: String,
    #[serde(default, alias = "previous")]
    previous: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PublicationPayload {
    #[serde(alias = "namespace")]
    namespace: String,
    #[serde(alias = "package")]
    package: String,
    #[serde(alias = "version")]
    version: String,
    #[serde(alias = "body")]
    body: String,
    #[serde(alias = "visibility")]
    visibility: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ReportPayload {
    #[serde(alias = "package")]
    package: String,
    #[serde(alias = "text")]
    text: String,
    #[serde(alias = "kind")]
    kind: String,
    #[serde(alias = "version")]
    version: String,
}

pub(crate) struct ChangeRequest<'a> {
    pub mode: Option<&'a str>,
    pub official_only: Option<bool>,
    pub exclude: Option<&'a str>,
    pub include: Option<&'a str>,
}

pub(crate) struct ReportRequest<'a> {
    pub package: &'a str,
    pub text: &'a str,
    pub kind: &'a str,
    pub version: Option<&'a str>,
}

fn require_person(user: &Identity) -> Result<i32> {
    user.user_id.ok_or_else(|| {
        Error::forbidden("For a worker use scoped, pinned export instead of interactive discovery.")
    })
}

fn exclusion_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\A(?:(?:team|publisher):[a-z0-9-]+|[a-z0-9-]+/[a-z0-9-]+(?:/[a-zA-Z0-9._-]+)?)\z",
        )
        .expect("valid exclusion regex")
    })
}

pub(crate) async fn settings(state: &AppState, user: &Identity) -> Result<DiscoveryProfile> {
    let uid = require_person(user)?;
    #[derive(sqlx::FromRow)]
    struct Row {
        #[sqlx(rename = "Automatic")]
        automatic: bool,
        #[sqlx(rename = "OfficialOnly")]
        official_only: bool,
        #[sqlx(rename = "Exclusions")]
        exclusions: Vec<String>,
        #[sqlx(rename = "Revision")]
        revision: Uuid,
    }
    let row: Option<Row> = sqlx::query_as(
        r#"SELECT "Automatic", "OfficialOnly", "Exclusions", "Revision"
           FROM "DiscoveryProfiles"
           WHERE "UserId" = $1"#,
    )
    .bind(uid)
    .fetch_optional(&state.db)
    .await?;

    Ok(match row {
        Some(r) => DiscoveryProfile {
            automatic: r.automatic,
            official_only: r.official_only,
            exclusions: r.exclusions,
            revision: r.revision,
        },
        None => DiscoveryProfile {
            automatic: false,
            official_only: false,
            exclusions: Vec::new(),
            revision: Uuid::nil(),
        },
    })
}

pub(crate) fn view(profile: &DiscoveryProfile) -> Preferences {
    Preferences {
        mode: if profile.automatic {
            "automatic".to_string()
        } else {
            "manual".to_string()
        },
        official_only: profile.official_only,
        exclusions: profile.exclusions.clone(),
        revision: profile.revision,
    }
}

pub(crate) async fn change(
    state: &AppState,
    user: &Identity,
    current: &DiscoveryProfile,
    req: ChangeRequest<'_>,
) -> Result<Value> {
    let previous = view(current);
    if req.mode.is_some_and(|m| m != "manual" && m != "automatic")
        || (req.exclude.is_some() && req.include.is_some())
    {
        return Err(Error::invalid(
            "Choose automatic or manual and change one exclusion at a time.",
        ));
    }

    let current_set: HashSet<String> = current.exclusions.iter().cloned().collect();
    let mut exclusions = current_set.clone();

    if let Some(exc) = req.exclude {
        if !exclusion_regex().is_match(exc) {
            return Err(Error::invalid(
                "Exclude team:name, publisher:name, namespace/package or namespace/package/component.",
            ));
        }
        exclusions.insert(exc.to_string());
    }
    if let Some(inc) = req.include {
        exclusions.remove(inc);
    }
    if exclusions.len() > MAX_EXCLUSIONS {
        return Err(Error::invalid(
            "At most 100 discovery exclusions are supported.",
        ));
    }

    let mut ordered_exclusions: Vec<String> = exclusions.iter().cloned().collect();
    ordered_exclusions.sort_by(|a, b| ordinal_cmp(a, b));

    let next = Preferences {
        mode: req.mode.unwrap_or(&previous.mode).to_string(),
        official_only: req.official_only.unwrap_or(current.official_only),
        exclusions: ordered_exclusions,
        revision: current.revision,
    };

    let unchanged = next.mode == previous.mode
        && next.official_only == previous.official_only
        && exclusions == current_set;
    if unchanged {
        if req.mode == Some("manual") {
            // An explicit opt-out also invalidates open opt-in links.
            return Ok(serde_json::to_value(save(state, user, &next).await?)?);
        }
        return Ok(serde_json::to_value(previous)?);
    }

    let broadening = (next.mode == "automatic" && !current.automatic)
        || (!next.official_only && current.official_only)
        || !exclusions.is_superset(&current_set);
    if broadening {
        let sources = if next.official_only {
            "Official only"
        } else {
            "Personal, official and team-endorsed"
        };
        let removed: Vec<&str> = current
            .exclusions
            .iter()
            .filter(|e| !exclusions.contains(e.as_str()))
            .map(String::as_str)
            .collect();
        let remaining: Vec<&str> = next.exclusions.iter().map(String::as_str).collect();
        let summary = format!(
            "Applies to this account across connected apps.\nMode: {} \u{2192} {}\nSources: {sources}\nRemoved exclusions: {}\nRemaining exclusions: {}",
            previous.mode,
            next.mode,
            removed.join(", "),
            remaining.join(", "),
        );
        let payload = PreferencesPayload {
            mode: next.mode,
            official_only: next.official_only,
            exclusions: next.exclusions,
            revision: next.revision,
        };
        return queue(state, user, "Change discovery", &payload, &summary).await;
    }

    Ok(serde_json::to_value(save(state, user, &next).await?)?)
}

async fn save(state: &AppState, user: &Identity, next: &Preferences) -> Result<Preferences> {
    let uid = require_person(user)?;
    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &format!("discovery:{uid}")).await?;

    let existing_rev: Option<Uuid> = sqlx::query_scalar(
        r#"SELECT "Revision" FROM "DiscoveryProfiles" WHERE "UserId" = $1 FOR UPDATE"#,
    )
    .bind(uid)
    .fetch_optional(&mut *tx)
    .await?;

    if existing_rev.unwrap_or_else(Uuid::nil) != next.revision {
        return Err(Error::conflict(
            "Your settings changed. Review the new settings and try again.",
        ));
    }

    let automatic = next.mode == "automatic";
    let new_revision = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "DiscoveryProfiles" ("UserId", "Automatic", "OfficialOnly", "Exclusions", "Revision")
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT ("UserId") DO UPDATE
           SET "Automatic" = excluded."Automatic",
               "OfficialOnly" = excluded."OfficialOnly",
               "Exclusions" = excluded."Exclusions",
               "Revision" = excluded."Revision""#,
    )
    .bind(uid)
    .bind(automatic)
    .bind(next.official_only)
    .bind(&next.exclusions)
    .bind(new_revision)
    .execute(&mut *tx)
    .await?;

    db::audit(
        &mut tx,
        &user.account,
        "discovery.settings",
        &user.subject(),
        Some(&next.mode),
    )
    .await?;

    tx.commit().await?;
    Ok(Preferences {
        mode: next.mode.clone(),
        official_only: next.official_only,
        exclusions: next.exclusions.clone(),
        revision: new_revision,
    })
}

fn require_owner(user: &Identity, team: &str) -> Result<()> {
    let allowed = if team == OFFICIAL_NAMESPACE {
        user.owns(team)
    } else {
        user.is_team_owner(team)
    };
    if !allowed {
        return Err(Error::forbidden(
            "Only a team owner or official curator can change recommendations for that source.",
        ));
    }
    Ok(())
}

pub(crate) async fn recommend(
    state: &AppState,
    user: &Identity,
    team: &str,
    component: &str,
    remove: bool,
) -> Result<Value> {
    require_owner(user, team)?;
    if remove {
        let parts: Vec<&str> = component.split('/').collect();
        if parts.len() != 3 {
            return Err(Error::invalid("Specify namespace/package/component."));
        }
        let existing_fp: Option<String> = sqlx::query_scalar(
            r#"SELECT e."Fingerprint"
               FROM "Endorsements" e
               JOIN "Packages" p ON p."Id" = e."PackageId"
               WHERE e."Team" = $1 AND e."Component" = $2 AND p."Namespace" = $3 AND p."PackageId" = $4"#,
        )
        .bind(team)
        .bind(parts[2])
        .bind(parts[0])
        .bind(parts[1])
        .fetch_optional(&state.db)
        .await?;
        let Some(fingerprint) = existing_fp else {
            return Err(Error::not_found("The endorsement"));
        };
        let payload = RecommendationPayload {
            team: team.to_string(),
            component: component.to_string(),
            selection: String::new(),
            previous: Some(fingerprint),
        };
        let summary = format!(
            "Stop recommending {component} to {team}. This leaves visibility and installations unchanged."
        );
        return queue(state, user, "Withdraw endorsement", &payload, &summary).await;
    }

    let item = catalog::review_target(state, user, component).await?;
    let prior: Option<(String, String)> = sqlx::query_as(
        r#"SELECT "Fingerprint", "ReviewedVersion"
           FROM "Endorsements"
           WHERE "Team" = $1 AND "PackageId" = $2 AND "Component" = $3"#,
    )
    .bind(team)
    .bind(item.package.id)
    .bind(&item.component)
    .fetch_optional(&state.db)
    .await?;

    let prior_fp = prior.as_ref().map(|(fp, _)| fp.clone());
    let prior_ver = prior.as_ref().map_or("none", |(_, ver)| ver.as_str());
    let deps = item
        .skill
        .as_ref()
        .and_then(|s| s.depends_on_mcp.as_deref())
        .unwrap_or(&[]);
    let summary = format!(
        "Recommend {} to {team} for automatic discovery.\nPrevious review: {prior_ver}\nVersion: {}\n{}\nDependencies: {}\nContent fingerprint: {}",
        item.id(),
        item.version.version,
        item.description,
        deps.join(", "),
        item.fingerprint,
    );
    let payload = RecommendationPayload {
        team: team.to_string(),
        component: component.to_string(),
        selection: item.selection(user),
        previous: prior_fp,
    };
    queue(state, user, "Endorse component", &payload, &summary).await
}

pub(crate) async fn review_text(
    state: &AppState,
    user: &Identity,
    review: &DiscoveryReview,
) -> Result<String> {
    if review.action != "Endorse component" {
        return Ok(review.summary.clone());
    }
    let change: RecommendationPayload = serde_json::from_str(&review.payload)?;
    require_owner(user, &change.team)?;
    let item = catalog::review_target(state, user, &change.component).await?;
    if item.selection(user) != change.selection {
        return Err(Error::conflict(
            "The component changed. Request a new review.",
        ));
    }
    let contents = catalog::review_contents(state, &item, change.previous.as_deref()).await?;
    Ok(format!("{}\n\n{contents}", review.summary))
}

async fn withdraw(state: &AppState, user: &Identity, change: &RecommendationPayload) -> Result<()> {
    require_owner(user, &change.team)?;
    let parts: Vec<&str> = change.component.split('/').collect();
    if parts.len() != 3 {
        return Err(Error::invalid("Specify namespace/package/component."));
    }
    let Some(expected_fp) = change.previous.as_deref() else {
        return Err(Error::conflict(
            "This endorsement has changed. Request a new review.",
        ));
    };

    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &change.team).await?;
    let removed = sqlx::query(
        r#"DELETE FROM "Endorsements" e
           USING "Packages" p
           WHERE e."PackageId" = p."Id"
             AND e."Team" = $1
             AND e."Component" = $2
             AND p."Namespace" = $3
             AND p."PackageId" = $4
             AND e."Fingerprint" = $5"#,
    )
    .bind(&change.team)
    .bind(parts[2])
    .bind(parts[0])
    .bind(parts[1])
    .bind(expected_fp)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if removed != 1 {
        return Err(Error::conflict(
            "This endorsement has changed. Request a new review.",
        ));
    }

    db::audit(
        &mut tx,
        &user.account,
        "discovery.withdraw",
        &change.component,
        Some(&change.team),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn commit_recommendation(
    state: &AppState,
    user: &Identity,
    change: &RecommendationPayload,
) -> Result<()> {
    require_owner(user, &change.team)?;
    let item = catalog::review_target(state, user, &change.component).await?;
    if item.selection(user) != change.selection {
        return Err(Error::conflict(
            "The reviewed version changed. Review it again.",
        ));
    }

    let now = Utc::now();
    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &change.team).await?;
    crate::publish::claim_publisher(&mut tx, &change.team, now).await?;

    let existing_fp: Option<String> = sqlx::query_scalar(
        r#"SELECT "Fingerprint"
           FROM "Endorsements"
           WHERE "Team" = $1 AND "PackageId" = $2 AND "Component" = $3
           FOR UPDATE"#,
    )
    .bind(&change.team)
    .bind(item.package.id)
    .bind(&item.component)
    .fetch_optional(&mut *tx)
    .await?;

    if existing_fp != change.previous {
        return Err(Error::conflict(
            "This endorsement has changed. Request a new review.",
        ));
    }

    if existing_fp.is_none() {
        sqlx::query(
            r#"INSERT INTO "Endorsements" ("Team", "PackageId", "Component", "Fingerprint", "ReviewedVersion")
               VALUES ($1, $2, $3, $4, $5)"#,
        )
        .bind(&change.team)
        .bind(item.package.id)
        .bind(&item.component)
        .bind(&item.fingerprint)
        .bind(&item.version.version)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            r#"UPDATE "Endorsements"
               SET "Fingerprint" = $4, "ReviewedVersion" = $5
               WHERE "Team" = $1 AND "PackageId" = $2 AND "Component" = $3"#,
        )
        .bind(&change.team)
        .bind(item.package.id)
        .bind(&item.component)
        .bind(&item.fingerprint)
        .bind(&item.version.version)
        .execute(&mut *tx)
        .await?;
    }

    let detail = format!("{} {}", change.team, item.version.version);
    db::audit(
        &mut tx,
        &user.account,
        "discovery.endorse",
        &item.id(),
        Some(&detail),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn draft_report(
    state: &AppState,
    user: &Identity,
    req: ReportRequest<'_>,
) -> Result<Value> {
    let parts: Vec<&str> = req.package.split('/').collect();
    if parts.len() != 2
        || !matches!(req.kind, "bug" | "improvement")
        || req.text.encode_utf16().count() > MAX_FEEDBACK_TEXT
    {
        return Err(Error::invalid(
            "Specify namespace/package, bug or improvement, and up to 4000 characters.",
        ));
    }

    let view = View::load(state, user).await?;
    let (_, live) = catalog::visible_package(state, &view, user, parts[0], parts[1]).await?;
    let version = req
        .version
        .map(str::to_string)
        .or_else(|| live.map(|v| v.version))
        .unwrap_or_else(|| "unknown".to_string());

    let report = ReportPayload {
        package: req.package.to_string(),
        text: req.text.to_string(),
        kind: req.kind.to_string(),
        version: version.clone(),
    };
    let summary = format!(
        "Send a {} report to the maintainers of {} ({version}) as {}.\n\n{}",
        req.kind, req.package, user.account, req.text
    );
    queue(state, user, "Send feedback", &report, &summary).await
}

pub(crate) async fn draft_skill(
    state: &AppState,
    user: &Identity,
    package: &str,
    body: &str,
    visibility: Option<&str>,
) -> Result<Value> {
    let parts: Vec<&str> = package.split('/').collect();
    if parts.len() != 2 || !matches!(visibility, None | Some("private" | "inherit" | "public")) {
        return Err(Error::invalid(
            "Specify namespace/package and choose private, inherit or public.",
        ));
    }
    let (ns, pkg_id) = (parts[0], parts[1]);
    let vis = visibility.unwrap_or("private");
    let preview = crate::publish::preview_skill(state, user, ns, pkg_id, body, vis).await?;
    let version = preview["version"]
        .as_str()
        .ok_or_else(|| Error::internal("Preview did not return a version."))?
        .to_string();
    let warnings: Vec<&str> = preview["warnings"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let share = match vis {
        "private" => "Namespace members and existing share list",
        "public" => "Everyone signed in",
        _ => "Follows namespace visibility",
    };
    let summary = format!(
        "{package} {version}\nAudience: {share}\n{}\n\n{body}",
        warnings.join("\n")
    );
    let draft = PublicationPayload {
        namespace: ns.to_string(),
        package: pkg_id.to_string(),
        version,
        body: body.to_string(),
        visibility: vis.to_string(),
    };
    queue(state, user, "Publish skill", &draft, &summary).await
}

async fn queue<T: Serialize>(
    state: &AppState,
    user: &Identity,
    action: &str,
    payload: &T,
    summary: &str,
) -> Result<Value> {
    let uid = require_person(user)?;
    let now = Utc::now();
    let active: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*)::bigint
           FROM "DiscoveryReviews"
           WHERE "UserId" = $1 AND "ExpiresAt" > $2"#,
    )
    .bind(uid)
    .bind(now)
    .fetch_one(&state.db)
    .await?;

    if active >= MAX_PENDING_REVIEWS {
        return Err(Error::new(
            429,
            "Finish an open review or wait for it to expire before creating more.",
        ));
    }

    let id = Uuid::new_v4();
    let expires_at = now + Duration::minutes(REVIEW_TTL_MINUTES);
    let payload_json = serde_json::to_string(payload)?;

    sqlx::query(
        r#"INSERT INTO "DiscoveryReviews" ("Id", "UserId", "Action", "Payload", "Summary", "ExpiresAt")
           VALUES ($1, $2, $3, $4, $5, $6)"#,
    )
    .bind(id)
    .bind(uid)
    .bind(action)
    .bind(&payload_json)
    .bind(summary)
    .bind(expires_at)
    .execute(&state.db)
    .await?;

    let base = state
        .config
        .value("Server__PublicBaseUrl", "https://localhost:8080");
    let review_url = format!(
        "{}/api/v2/discovery/review/{id}",
        base.trim_end_matches('/')
    );
    Ok(json!({
        "approvalRequired": true,
        "action": action,
        "reviewUrl": review_url,
        "expiresAt": expires_at,
    }))
}

pub(crate) async fn pending(
    state: &AppState,
    user: &Identity,
    id: Uuid,
) -> Result<DiscoveryReview> {
    let Some(uid) = user.user_id else {
        return Err(Error::not_found("The pending review"));
    };
    let now = Utc::now();
    sqlx::query_as(
        r#"SELECT "Id" AS id, "Action" AS action, "Payload" AS payload,
                  "Summary" AS summary, "ExpiresAt" AS expires_at
           FROM "DiscoveryReviews"
           WHERE "Id" = $1 AND "UserId" = $2 AND "ExpiresAt" > $3"#,
    )
    .bind(id)
    .bind(uid)
    .bind(now)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| Error::not_found("The pending review"))
}

pub(crate) async fn finish(
    state: &AppState,
    user: &Identity,
    id: Uuid,
    approved: bool,
) -> Result<String> {
    let review = pending(state, user, id).await?;
    let Some(uid) = user.user_id else {
        return Err(Error::not_found("The pending review"));
    };
    let deleted = sqlx::query(
        r#"DELETE FROM "DiscoveryReviews"
           WHERE "Id" = $1 AND "UserId" = $2 AND "ExpiresAt" > $3"#,
    )
    .bind(id)
    .bind(uid)
    .bind(Utc::now())
    .execute(&state.db)
    .await?
    .rows_affected();
    if deleted != 1 {
        return Err(Error::not_found("The pending review"));
    }

    if !approved {
        return Ok("Cancelled. Nothing was applied.".to_string());
    }

    match review.action.as_str() {
        "Change discovery" => {
            let payload: PreferencesPayload = serde_json::from_str(&review.payload)?;
            let next = Preferences {
                mode: payload.mode,
                official_only: payload.official_only,
                exclusions: payload.exclusions,
                revision: payload.revision,
            };
            save(state, user, &next).await?;
        }
        "Withdraw endorsement" => {
            let payload: RecommendationPayload = serde_json::from_str(&review.payload)?;
            withdraw(state, user, &payload).await?;
        }
        "Endorse component" => {
            let payload: RecommendationPayload = serde_json::from_str(&review.payload)?;
            commit_recommendation(state, user, &payload).await?;
        }
        "Publish skill" => {
            let draft: PublicationPayload = serde_json::from_str(&review.payload)?;
            ensure_draft_version_current(&state.db, &draft).await?;
            let result = crate::publish::publish_skill(
                state,
                user,
                &draft.namespace,
                &draft.package,
                &draft.body,
                &draft.visibility,
            )
            .await?;
            let published_id = result["id"].as_str().unwrap_or_default();
            let published_ver = result["version"].as_str().unwrap_or(&draft.version);
            return Ok(format!("Published {published_id} {published_ver}."));
        }
        "Send feedback" => {
            let report: ReportPayload = serde_json::from_str(&review.payload)?;
            let parts: Vec<&str> = report.package.split('/').collect();
            if parts.len() != 2 {
                return Err(Error::invalid("Specify namespace/package."));
            }
            crate::inbox::send_feedback(
                state,
                user,
                parts[0],
                parts[1],
                &report.kind,
                &report.text,
                json!({ "version": report.version }),
            )
            .await?;
        }
        _ => return Err(Error::invalid("Unknown review.")),
    }

    Ok("Saved. You can return to your assistant.".to_string())
}

async fn ensure_draft_version_current(db: &PgPool, draft: &PublicationPayload) -> Result<()> {
    let versions: Vec<String> = sqlx::query_scalar(
        r#"SELECT v."Version"
           FROM "PackageVersions" v
           JOIN "Packages" p ON p."Id" = v."PackageId"
           WHERE p."Namespace" = $1 AND p."PackageId" = $2"#,
    )
    .bind(&draft.namespace)
    .bind(&draft.package)
    .fetch_all(db)
    .await?;

    let expected = match versions.iter().map(|v| parse_semver(v)).max() {
        Some((major, minor, patch)) => format!("{major}.{minor}.{}", patch.saturating_add(1)),
        None => "1.0.0".to_string(),
    };
    if expected != draft.version {
        return Err(Error::conflict(format!(
            "{}/{} {} was already published, or the package changed during review.",
            draft.namespace, draft.package, draft.version
        )));
    }
    Ok(())
}

/// Deletes expired discovery review drafts. Intended for periodic sweeps (e.g. every 5 minutes)
/// from `main.rs` and direct testing.
pub async fn cleanup_expired(db: &PgPool) -> Result<u64> {
    let removed = sqlx::query(r#"DELETE FROM "DiscoveryReviews" WHERE "ExpiresAt" <= $1"#)
        .bind(Utc::now())
        .execute(db)
        .await?
        .rows_affected();
    Ok(removed)
}
