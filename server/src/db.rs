use crate::{Error, Result};
use sqlx::{PgConnection, PgPool};

macro_rules! migration {
    ($id:literal) => {
        ($id, include_str!(concat!("../migrations/", $id, ".sql")))
    };
}
pub const MIGRATIONS: &[(&str, &str)] = &[
    migration!("20260829030133_InitialCreate"),
    migration!("20260905213937_AddAccessRules"),
    migration!("20260922181734_AddReviewState"),
    migration!("20260926172514_SelfService"),
    migration!("20260926214907_FleetAndFeedback"),
    migration!("20261205232207_V2"),
    migration!("20261212030836_AgentDiscovery"),
    migration!("20261218120000_RelevanceAndAdmin"),
    migration!("20261219000000_EventDevice"),
    migration!("20261220000000_PublishingWorkflow"),
    migration!("20261221000000_DeviceSetup"),
    migration!("20261222000000_DropMcpUsage"),
    migration!("20261229000000_TaxonomyCleanup"),
];

/// Continue EF's history in place, including its transactional data migrations.
pub async fn migrate(db: &PgPool) -> Result<()> {
    let mut tx = db.begin().await?;
    lock(&mut tx, "marketplace-schema").await?;
    sqlx::raw_sql(include_str!("../migrations/history.sql"))
        .execute(&mut *tx)
        .await?;
    let applied: Vec<String> =
        sqlx::query_scalar(r#"SELECT "MigrationId" FROM "__EFMigrationsHistory" ORDER BY 1"#)
            .fetch_all(&mut *tx)
            .await?;
    if !applied
        .iter()
        .map(String::as_str)
        .eq(MIGRATIONS.iter().take(applied.len()).map(|m| m.0))
    {
        return Err(Error::internal(
            "Unrecognized or incomplete migration history",
        ));
    }
    for &(id, sql) in &MIGRATIONS[applied.len()..] {
        tracing::info!(id, "Applying migration");
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn lock(conn: &mut PgConnection, ns: &str) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(ns)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn audit(
    conn: &mut PgConnection,
    actor: &str,
    action: &str,
    target: &str,
    detail: Option<&str>,
) -> Result<()> {
    sqlx::query(r#"INSERT INTO "AuditEvents" ("At","Actor","Action","Target","Detail") VALUES(now(),$1,$2,$3,left($4,1024))"#)
        .bind(actor).bind(action).bind(target).bind(detail).execute(conn).await?;
    Ok(())
}
