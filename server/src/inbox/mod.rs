pub(crate) use feedback::send_feedback;
mod feedback;
mod reports;
use crate::{access::View, AppState, Error, Identity, Result};
use axum::{
    routing::{get, patch, post},
    Router,
};
pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/packages/{ns}/{packageId}/feedback",
            get(feedback::list).post(feedback::create),
        )
        .route("/feedback/{id}", patch(feedback::update))
        .route("/teams/{ns}/feedback", get(feedback::team))
        .route(
            "/packages/{ns}/{packageId}/reports",
            get(reports::package).post(reports::create),
        )
        .route("/admin/reports", get(reports::all))
        .route("/reports/mine", get(reports::mine))
        .route("/reports/{id}/resolve", post(reports::resolve))
        .route("/admin/reports/{id}/resolve", post(reports::resolve))
}
async fn package(s: &AppState, u: &Identity, ns: &str, id: &str) -> Result<(i32, String)> {
    View::load(s, u).await?.detail(ns, id).await?;
    sqlx::query_as(r#"SELECT "Id","Name" FROM "Packages" WHERE "Namespace"=$1 AND "PackageId"=$2"#)
        .bind(ns)
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or_else(|| Error::not_found(id))
}
