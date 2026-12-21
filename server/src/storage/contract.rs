//! One contract for every archive store. Disk always runs. Blob runs when `TEST_STORAGE__*`
//! points at Azurite or a disposable Azure container (see `test_support::storage_settings`).

use super::*;
use crate::test_support::storage_settings;
use base64::{engine::general_purpose::STANDARD, Engine as _};

async fn blob_store(overrides: &[(&str, &str)]) -> Option<Store> {
    let settings = storage_settings()?;
    let settings: Vec<_> = settings
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut config = Config::test(&settings);
    config.extend(overrides);
    let create = config.flag("Storage__CreateContainer", false);
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    let store = Store::new(Arc::new(config), client).unwrap();
    if create {
        store.create_container().await.unwrap();
    }
    Some(store)
}

async fn honours_the_contract(store: &Store) {
    let root = format!("contract-{}", uuid::Uuid::new_v4().simple());
    let path = format!("{root}/team/greet/1.0.0.zip");
    let raced = format!("{root}/team/greet/1.0.1.zip");
    let status = |result: Result<()>| result.err().map(|e| e.status);
    let name = store.provider();

    assert!(store.healthy().await, "{name} is unhealthy");
    assert_eq!(store.get(&path).await.unwrap_err().status, 404);
    let missing = store.download(&path, &sha256_hex(b"")).await;
    assert_eq!(missing.unwrap_err().status, 404);
    assert!(
        store.delete(&path).await.is_ok(),
        "{name}: deleting nothing"
    );

    // Create-only: an existing archive is never replaced, even by identical bytes.
    let first = b"PK first archive".to_vec();
    store.put(&path, first.clone()).await.unwrap();
    assert_eq!(
        status(store.put(&path, b"PK other".to_vec()).await),
        Some(409)
    );
    assert_eq!(status(store.put(&path, first.clone()).await), Some(409));
    assert_eq!(store.get(&path).await.unwrap(), first);

    // Downloads are verified in full before they succeed.
    let (mut file, size) = store.download(&path, &sha256_hex(&first)).await.unwrap();
    let mut data = Vec::new();
    file.read_to_end(&mut data).await.unwrap();
    assert_eq!((size, data), (first.len() as u64, first.clone()));
    let corrupt = store.download(&path, &sha256_hex(b"corrupt")).await;
    assert_eq!(corrupt.unwrap_err().status, 502);

    // Concurrent publishers: exactly one write lands and the rest see a conflict.
    let writers = (0..6).map(|n| {
        let (store, raced) = (store.clone(), raced.clone());
        tokio::spawn(async move {
            let data = format!("PK writer {n}").into_bytes();
            (store.put(&raced, data.clone()).await, data)
        })
    });
    let mut winners = Vec::new();
    for joined in futures_util::future::join_all(writers).await {
        match joined.unwrap() {
            (Ok(()), data) => winners.push(data),
            (Err(err), _) => assert_eq!(err.status, 409, "{name}: {}", err.title),
        }
    }
    assert_eq!(winners.len(), 1, "{name}: concurrent writes");
    assert_eq!(store.get(&raced).await.unwrap(), winners[0]);

    // Size and path checks run before any request.
    let big = format!("{root}/big.zip");
    assert_eq!(status(store.put(&big, vec![0; LIMIT + 1]).await), Some(413));
    for bad in [
        "../escape.zip",
        "/absolute.zip",
        "a//b.zip",
        "a/./b.zip",
        "a\\b.zip",
        "a/b?.zip",
        "a/b%2e.zip",
    ] {
        assert_eq!(
            status(store.put(bad, b"x".to_vec()).await),
            Some(500),
            "{bad}"
        );
        assert_eq!(store.get(bad).await.unwrap_err().status, 500, "{bad}");
        assert_eq!(status(store.delete(bad).await), Some(500), "{bad}");
    }

    // Deletion is idempotent.
    for path in [&path, &raced] {
        store.delete(path).await.unwrap();
        store.delete(path).await.unwrap();
        assert_eq!(store.get(path).await.unwrap_err().status, 404);
    }
}

#[tokio::test]
async fn disk_store_honours_the_contract() {
    let dir = tempfile::tempdir().unwrap();
    let config = Config::test(&[
        ("Storage__Provider", "Disk"),
        ("Storage__LocalPath", dir.path().to_str().unwrap()),
    ]);
    let store = Store::new(Arc::new(config), Client::new()).unwrap();
    honours_the_contract(&store).await;
}

#[tokio::test]
async fn blob_store_honours_the_contract() {
    let Some(store) = blob_store(&[]).await else {
        return;
    };
    honours_the_contract(&store).await;
}

#[tokio::test]
async fn blob_refusals_are_never_mistaken_for_missing_archives() {
    let missing = format!(
        "missing-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    let Some(store) = blob_store(&[
        ("Storage__Container", &missing),
        ("Storage__CreateContainer", "false"),
    ])
    .await
    else {
        return;
    };
    assert!(!store.healthy().await);
    assert_eq!(store.get("team/a.zip").await.unwrap_err().status, 502);
    assert_eq!(store.delete("team/a.zip").await.unwrap_err().status, 502);

    let shared_key = storage_settings().is_some_and(|settings| {
        settings.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("Storage__Credential") && v.eq_ignore_ascii_case("SharedKey")
        })
    });
    if !shared_key {
        return;
    }
    let wrong = STANDARD.encode([7u8; 64]);
    let store = blob_store(&[
        ("Storage__AccountKey", &wrong),
        ("Storage__CreateContainer", "false"),
    ])
    .await
    .unwrap();
    assert!(!store.healthy().await);
    for err in [
        store.get("team/a.zip").await.unwrap_err(),
        store.put("team/a.zip", b"x".to_vec()).await.unwrap_err(),
        store.delete("team/a.zip").await.unwrap_err(),
    ] {
        assert_eq!(err.status, 502, "{}", err.title);
        assert!(err.title.contains("denied access"), "{}", err.title);
    }
}

#[test]
fn provider_selection_is_explicit_and_keeps_earlier_deployments_working() {
    let store = |settings: &[(&str, &str)]| {
        let mut config = Config::test(settings);
        config.development = settings.iter().any(|(k, _)| *k == "development");
        Store::new(Arc::new(config), Client::new()).map(|s| s.provider())
    };
    assert_eq!(store(&[]).unwrap(), "Artifact Keeper");
    assert_eq!(
        store(&[("ArtifactKeeper__LocalPath", "/srv/files")]).unwrap(),
        "local disk storage"
    );
    assert_eq!(
        store(&[
            ("Storage__Provider", "ArtifactKeeper"),
            ("ArtifactKeeper__LocalPath", "/srv/files"),
        ])
        .unwrap(),
        "Artifact Keeper"
    );
    assert_eq!(
        store(&[
            ("Storage__Provider", "disk"),
            ("ArtifactKeeper__LocalPath", "/srv")
        ])
        .unwrap(),
        "local disk storage"
    );
    let blob = [
        ("Storage__Provider", "Blob"),
        (
            "Storage__AccountUrl",
            "https://contoso.blob.core.windows.net",
        ),
        ("Storage__Container", "marketplace"),
        ("Storage__Credential", "ManagedIdentity"),
        // An explicit provider ignores a leftover disk path rather than falling back to it.
        ("ArtifactKeeper__LocalPath", "/srv/files"),
    ];
    assert_eq!(store(&blob).unwrap(), "Azure Blob Storage");
    assert!(store(&blob[..3]).is_err(), "incomplete Blob configuration");
    assert!(store(&[("Storage__Provider", "Disk")]).is_err());
    assert!(store(&[("Storage__Provider", "S3")]).is_err());
    let mut create = blob.to_vec();
    create.push(("Storage__CreateContainer", "true"));
    assert!(store(&create).is_err(), "outside Development");
    create.push(("development", ""));
    assert!(store(&create).is_ok());
}
