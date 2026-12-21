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
        if let Some(storage) = storage_settings() {
            let storage: Vec<_> = storage
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            config.extend(&storage);
        }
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

/// Run store and integration tests against another archive store, for example Azurite or a
/// disposable Azure container: each `TEST_STORAGE__Key` becomes `Storage__Key`. Every call
/// gets its own prefix under any configured `TEST_STORAGE__Prefix`. `AZURE_*` identity
/// variables pass through for identity credentials.
pub(crate) fn storage_settings() -> Option<Vec<(String, String)>> {
    let mut prefix = String::new();
    let mut settings = Vec::new();
    for (key, value) in std::env::vars() {
        let Some(rest) = key.strip_prefix("TEST_STORAGE__") else {
            continue;
        };
        if rest.eq_ignore_ascii_case("Prefix") {
            prefix = value.trim_matches('/').to_owned();
        } else {
            settings.push((format!("Storage__{rest}"), value));
        }
    }
    if settings.is_empty() {
        return None;
    }
    let run = format!("test-{}", uuid::Uuid::new_v4().simple());
    let prefix = if prefix.is_empty() {
        run
    } else {
        format!("{prefix}/{run}")
    };
    settings.push(("Storage__Prefix".into(), prefix));
    for key in [
        "AZURE_AUTHORITY_HOST",
        "AZURE_CLIENT_ID",
        "AZURE_FEDERATED_TOKEN_FILE",
        "AZURE_TENANT_ID",
        "IDENTITY_ENDPOINT",
        "IDENTITY_HEADER",
    ] {
        if let Ok(value) = std::env::var(key) {
            settings.push((key.into(), value));
        }
    }
    Some(settings)
}
