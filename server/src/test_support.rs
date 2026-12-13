use crate::{AppState, Config};
use sqlx::{Connection, PgConnection};

pub(crate) struct TestHarness {
    pub state: AppState,
    admin: PgConnection,
    db_name: String,
    _store: tempfile::TempDir,
}
impl TestHarness {
    pub async fn setup() -> Option<Self> {
        Self::configured(&[]).await
    }
    pub async fn configured(settings: &[(&str, &str)]) -> Option<Self> {
        let base = std::env::var("TEST_DATABASE_URL").ok()?;
        let mut url = url::Url::parse(&base).expect("TEST_DATABASE_URL must be a PostgreSQL URL");
        let mut admin = PgConnection::connect(&base)
            .await
            .expect("connect to test PostgreSQL");
        let db_name = format!("ap_test_{}", uuid::Uuid::new_v4().simple());
        // Only this generated identifier is ever interpolated or dropped.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {db_name}")))
            .execute(&mut admin)
            .await
            .unwrap();
        url.set_path(&format!("/{db_name}"));
        let store = tempfile::tempdir().unwrap();
        let mut config = Config::test(&[
            ("ConnectionStrings__Marketplace", url.as_str()),
            ("ArtifactKeeper__LocalPath", store.path().to_str().unwrap()),
            ("Mcp__AllowedRemoteDomains__0", "*.contoso.internal"),
            ("Server__PublicBaseUrl", "https://marketplace.test"),
            ("Auth__AdminAccounts__0", r"TEST\admin"),
            ("Auth__OfficialPublishers__0", r"TEST\curator"),
            ("Catalog__OnboardingBundle", "official/onboarding"),
        ]);
        config.extend(settings);
        let state = AppState::new(config).await.unwrap();
        Some(Self {
            state,
            admin,
            db_name,
            _store: store,
        })
    }
    pub async fn cleanup(mut self) {
        self.state.db.close().await;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE {}",
            self.db_name
        )))
        .execute(&mut self.admin)
        .await
        .unwrap();
    }
}
