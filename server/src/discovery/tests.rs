use super::actions::cleanup_expired;
use super::catalog::{score, tokens, Candidate, DiscoveryPackage, DiscoveryVersion};
use super::guidance::{
    index_skills, inspect_skill, mcp_fingerprint, mcp_fingerprint_json, read_guidance,
    slice_utf16_page, verified_files, McpServerFacts, SkillFacts,
};
use super::tools::{schemas, ALL_TOOLS};
use super::{
    antiforgery_key, html_encode, parse_cookie, sign_antiforgery, verify_antiforgery,
    AntiforgeryOutcome, ANTIFORGERY_COOKIE,
};
use crate::facts::EnvVarFacts;
use crate::test_support::TestHarness;
use crate::{AppState, Config, Identity};
use agent_plugins_package::hash::sha256_hex;
use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode};
use axum::Router;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Cursor, Write as _};
use tower::ServiceExt as _;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in files {
        writer.start_file(*name, opts).expect("start zip entry");
        writer.write_all(bytes).expect("write zip entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn make_skill_package(ns: &str, pkg_id: &str, desc: &str, extra: Option<(&str, &str)>) -> Vec<u8> {
    let manifest = format!(
        r#"{{
  "version": 2,
  "source": {{ "id": "{ns}", "name": "{ns}", "description": "Test packages." }},
  "packages": [{{
    "id": "{pkg_id}",
    "name": "{pkg_id} skill",
    "description": "{desc}",
    "components": [{{ "kind": "skill", "path": "skills/{pkg_id}" }}]
  }}]
}}"#
    );
    let skill_md = format!(
        "---\nname: {pkg_id}\ndescription: {desc}\n---\n\n# {pkg_id}\n\nReply with a friendly greeting.\n"
    );
    let skill_path = format!("skills/{pkg_id}/SKILL.md");
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("agent-plugins.json".to_string(), manifest.into_bytes()),
        (skill_path, skill_md.into_bytes()),
    ];
    if let Some((rel, content)) = extra {
        entries.push((
            format!("skills/{pkg_id}/{rel}"),
            content.as_bytes().to_vec(),
        ));
    }
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    make_zip(&refs)
}

fn make_skill_and_mcp_package(ns: &str, pkg_id: &str, desc: &str, endpoint: &str) -> Vec<u8> {
    let manifest = format!(
        r#"{{
  "version": 2,
  "source": {{ "id": "{ns}", "name": "{ns}", "description": "Test packages." }},
  "packages": [{{
    "id": "{pkg_id}",
    "name": "{pkg_id} with a server",
    "description": "{desc}",
    "components": [
      {{ "kind": "skill", "id": "{pkg_id}", "path": "skills/{pkg_id}" }},
      {{ "kind": "mcpServer", "id": "database", "path": "mcp/database.json" }}
    ]
  }}]
}}"#
    );
    let skill_md =
        format!("---\nname: {pkg_id}\ndescription: {desc}\n---\n\nUse the database server.\n");
    let mcp_json = format!(
        r#"{{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": {{ "database": {{ "type": "streamable-http", "url": "{endpoint}", "headers": {{ "Authorization": "Bearer ${{DB_TOKEN}}" }} }} }} }}"#
    );
    let skill_path = format!("skills/{pkg_id}/SKILL.md");
    make_zip(&[
        ("agent-plugins.json", manifest.as_bytes()),
        (&skill_path, skill_md.as_bytes()),
        ("mcp/database.json", mcp_json.as_bytes()),
    ])
}

fn build_multipart_archive(archive: &[u8]) -> (String, Vec<u8>) {
    let boundary = "----ap-discovery-test-boundary";
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"archive\"; filename=\"package.zip\"\r\nContent-Type: application/zip\r\n\r\n",
    );
    body.extend_from_slice(archive);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

// ============================================================================
// Pure unit & golden parity tests (run without Postgres)
// ============================================================================

#[test]
fn golden_mcp_fingerprint_matches_dotnet_default_serializer() {
    // Vectors generated directly from .NET 10 Marketplace.Api.dll Guidance.Fingerprint(McpServerFacts).
    let case1 = McpServerFacts {
        remote: true,
        name: "database".to_string(),
        transport: "streamable-http".to_string(),
        url: Some("https://sky.contoso.internal/mcp".to_string()),
        command: None,
        args: vec![],
        auth: Some("none".to_string()),
        runtime: None,
        header_names: vec!["Authorization".to_string()],
        env: vec![EnvVarFacts {
            name: "DB_TOKEN".to_string(),
            required: true,
            secret: false,
            description: None,
            help_url: None,
        }],
        path: Some("mcp/database.json".to_string()),
    };
    assert_eq!(
        mcp_fingerprint_json(&case1),
        r#"{"Name":"database","Transport":"streamable-http","Url":"https://sky.contoso.internal/mcp","Command":null,"Args":[],"Auth":"none","Runtime":null,"HeaderNames":["Authorization"],"Env":[{"Name":"DB_TOKEN","Required":true,"Secret":false,"Description":null,"HelpUrl":null}],"Path":"mcp/database.json","Remote":true}"#
    );
    assert_eq!(
        mcp_fingerprint(&case1),
        "50581cc8a318524f5886439e4e8bdfa66284f8773c3f6b750d0e0b343d9b1635"
    );

    let case2 = McpServerFacts {
        remote: false,
        name: "analytics+ops".to_string(),
        transport: "streamable-http".to_string(),
        url: Some("https://api.contoso.internal/mcp?a=1&b=2+3<x>'\"\\".to_string()),
        command: None,
        args: vec![
            "--flag=a&b".to_string(),
            "a+b".to_string(),
            "<tag>".to_string(),
            "it's".to_string(),
            "em\u{2014}dash".to_string(),
            "\u{1F680}".to_string(),
            "\u{0000}\u{001F}\u{007F}`~".to_string(),
            "caf\u{00E9}".to_string(),
        ],
        auth: Some("entra".to_string()),
        runtime: None,
        header_names: vec!["X-Custom+Header".to_string(), "X-A&B".to_string()],
        env: vec![EnvVarFacts {
            name: "API_KEY".to_string(),
            required: false,
            secret: true,
            description: Some(
                "Key for <prod> & \"staging\" + 'dev' \u{2014} \u{1F680}".to_string(),
            ),
            help_url: Some("https://docs.contoso.internal/help?k=1&v=2+3".to_string()),
        }],
        path: Some("mcp/analytics.json".to_string()),
    };
    assert_eq!(
        mcp_fingerprint_json(&case2),
        r#"{"Name":"analytics\u002Bops","Transport":"streamable-http","Url":"https://api.contoso.internal/mcp?a=1\u0026b=2\u002B3\u003Cx\u003E\u0027\u0022\\","Command":null,"Args":["--flag=a\u0026b","a\u002Bb","\u003Ctag\u003E","it\u0027s","em\u2014dash","\uD83D\uDE80","\u0000\u001F\u007F\u0060~","caf\u00E9"],"Auth":"entra","Runtime":null,"HeaderNames":["X-Custom\u002BHeader","X-A\u0026B"],"Env":[{"Name":"API_KEY","Required":false,"Secret":true,"Description":"Key for \u003Cprod\u003E \u0026 \u0022staging\u0022 \u002B \u0027dev\u0027 \u2014 \uD83D\uDE80","HelpUrl":"https://docs.contoso.internal/help?k=1\u0026v=2\u002B3"}],"Path":"mcp/analytics.json","Remote":true}"#
    );
    assert_eq!(
        mcp_fingerprint(&case2),
        "9c109aec3101ef20c315008ed81be1a53c236a50ae47fa335b37ca1fd216c7f2"
    );

    let case3 = McpServerFacts {
        name: "minimal".to_string(),
        transport: "sse".to_string(),
        ..Default::default()
    };
    assert_eq!(
        mcp_fingerprint(&case3),
        "7b51c58239e7d1d8aa4d97c44c38ec4452a80ea177eb7f930cd10ab9eee5fb8b"
    );

    let case4 = McpServerFacts {
        name: "local".to_string(),
        transport: "stdio".to_string(),
        command: Some("uvx".to_string()),
        args: vec!["db-mcp".to_string()],
        runtime: Some("uv".to_string()),
        path: Some("mcp/local.json".to_string()),
        ..Default::default()
    };
    assert_eq!(
        mcp_fingerprint(&case4),
        "add88e33f9466f6bacd79572ba41261b959d16e6ff506f64cc20e0f50a44f846"
    );
}

#[test]
fn utf16_pagination_handles_non_ascii_surrogates_and_rejects_low_surrogate() {
    // Place an em-dash, arrow, and ellipsis in the first 7,999 UTF-16 units,
    // then place a supplementary-plane emoji (2 UTF-16 units) straddling index 7999..8001.
    let mut text = String::new();
    text.push_str("\u{2014}\u{2192}\u{2026}"); // 3 UTF-16 units, 9 UTF-8 bytes
    text.push_str(&"a".repeat(7_996)); // total 7,999 UTF-16 units
    text.push('\u{1F680}'); // UTF-16 indices 7999 (high surrogate) and 8000 (low surrogate)
    text.push_str("tail-after-rocket");

    let (page1, next1) = slice_utf16_page(&text, 0).expect("page 1");
    assert_eq!(next1, Some(7_999));
    assert_eq!(page1.encode_utf16().count(), 7_999);
    assert!(!page1.contains('\u{1F680}'));

    // Mid-surrogate offset (index 8000 = low surrogate) must be rejected with 422.
    let mid_err = slice_utf16_page(&text, 8_000).expect_err("mid-surrogate must fail");
    assert_eq!(mid_err.status, 422);

    // Negative and out-of-range offsets must fail with 422.
    assert_eq!(slice_utf16_page(&text, -1).expect_err("neg").status, 422);
    let total_units = text.encode_utf16().count() as i32;
    assert_eq!(
        slice_utf16_page(&text, total_units + 1)
            .expect_err("oob")
            .status,
        422
    );

    let (page2, next2) = slice_utf16_page(&text, 7_999).expect("page 2");
    assert_eq!(next2, None);
    assert!(page2.starts_with('\u{1F680}'));
    assert_eq!(format!("{page1}{page2}"), text);

    // Exact end offset returns empty slice with nextOffset = None.
    let (end_page, end_next) = slice_utf16_page(&text, total_units).expect("exact end");
    assert!(end_page.is_empty());
    assert_eq!(end_next, None);
}

#[test]
fn skill_indexing_and_reference_verification_enforce_safety() {
    let base_skill = SkillFacts {
        name: "demo".to_string(),
        description: Some("Demo skill".to_string()),
        tags: Some(vec![]),
        path: Some("skills/demo".to_string()),
        has_scripts: false,
        manual: Some(false),
        ..Default::default()
    };

    let mut files = BTreeMap::new();
    files.insert("skills/demo/SKILL.md".to_string(), b"# Demo\n".to_vec());
    for i in 0..30 {
        files.insert(
            format!("skills/demo/references/doc-{i:02}.md"),
            format!("ref {i}\n").into_bytes(),
        );
    }

    let indexed = index_skills(std::slice::from_ref(&base_skill), &files);
    let fp = indexed[0]
        .fingerprint
        .clone()
        .expect("eligible skill has fingerprint");
    assert_eq!(fp.len(), 64);

    // Manual = None or true, or has_scripts = true => no fingerprint.
    let mut manual_null = base_skill.clone();
    manual_null.manual = None;
    assert!(inspect_skill(&manual_null, &files).fingerprint.is_none());

    let mut manual_true = base_skill.clone();
    manual_true.manual = Some(true);
    assert!(inspect_skill(&manual_true, &files).fingerprint.is_none());

    let mut scripted = base_skill.clone();
    scripted.has_scripts = true;
    assert!(inspect_skill(&scripted, &files).fingerprint.is_none());

    // Disallowed file types, shebang, NUL, nested SKILL.md, invalid UTF-8.
    let mut with_py = files.clone();
    with_py.insert("skills/demo/helper.py".to_string(), b"print(1)\n".to_vec());
    assert!(inspect_skill(&base_skill, &with_py).fingerprint.is_none());

    let mut with_shebang = files.clone();
    with_shebang.insert("skills/demo/note.txt".to_string(), b"#!/bin/sh\n".to_vec());
    assert!(inspect_skill(&base_skill, &with_shebang)
        .fingerprint
        .is_none());

    let mut with_nul = files.clone();
    with_nul.insert("skills/demo/note.txt".to_string(), b"abc\0def".to_vec());
    assert!(inspect_skill(&base_skill, &with_nul).fingerprint.is_none());

    let mut with_nested = files.clone();
    with_nested.insert("skills/demo/sub/SKILL.md".to_string(), b"# Nested".to_vec());
    assert!(inspect_skill(&base_skill, &with_nested)
        .fingerprint
        .is_none());

    let mut with_bad_utf8 = files.clone();
    with_bad_utf8.insert("skills/demo/bad.txt".to_string(), vec![0xFF, 0xFE]);
    assert!(inspect_skill(&base_skill, &with_bad_utf8)
        .fingerprint
        .is_none());

    // Build zip with manifest at root (matching real package archives) and verify read_guidance
    // caps references to 25 and blocks path traversal.
    let mut zip_entries: Vec<(&str, &[u8])> = vec![("agent-plugins.json", b"{}")];
    zip_entries.extend(files.iter().map(|(k, v)| (k.as_str(), v.as_slice())));
    let archive = make_zip(&zip_entries);
    let digest = sha256_hex(&archive);

    let read = read_guidance(&indexed[0], &archive, &digest, None, 0, vec![]).expect("read skill");
    assert_eq!(read.text, "# Demo\n");
    assert_eq!(read.references.len(), 25);
    assert_eq!(read.references[0], "references/doc-00.md");

    // Also verify a zip wrapped in a single enclosing folder unwraps identically.
    let wrapped_entries: Vec<(String, &[u8])> = zip_entries
        .iter()
        .map(|(k, v)| (format!("wrap/{k}"), *v))
        .collect();
    let wrapped_refs: Vec<(&str, &[u8])> = wrapped_entries
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    let wrapped_archive = make_zip(&wrapped_refs);
    let wrapped_digest = sha256_hex(&wrapped_archive);
    let wrapped_read = read_guidance(
        &indexed[0],
        &wrapped_archive,
        &wrapped_digest,
        None,
        0,
        vec![],
    )
    .expect("read wrapped skill");
    assert_eq!(wrapped_read.text, "# Demo\n");
    assert_eq!(wrapped_read.references.len(), 25);

    let traversal = read_guidance(
        &indexed[0],
        &archive,
        &digest,
        Some("../SKILL.md"),
        0,
        vec![],
    )
    .expect_err("traversal must 404");
    assert_eq!(traversal.status, 404);

    // Wrong digest -> 409; wrong fingerprint -> 409.
    assert_eq!(
        verified_files(&indexed[0], &archive, &"0".repeat(64))
            .expect_err("bad digest")
            .status,
        409
    );
    let mut tampered = indexed[0].clone();
    tampered.fingerprint = Some("f".repeat(64));
    assert_eq!(
        verified_files(&tampered, &archive, &digest)
            .expect_err("tampered fp")
            .status,
        409
    );
}

#[test]
fn ranking_scoring_noise_and_negative_examples() {
    assert_eq!(tokens("The a in of overnight processing!"), {
        let mut expected = std::collections::HashSet::new();
        expected.insert("overnight".to_string());
        expected.insert("processing".to_string());
        expected
    });

    let pkg = DiscoveryPackage {
        id: 1,
        namespace: "garden".to_string(),
        package_id: "planting".to_string(),
        name: "Planting".to_string(),
        description: "Explain the growing season.".to_string(),
        tags: vec!["agriculture".to_string()],
        revoked_at: None,
        deprecated_at: None,
        versions: vec![],
    };
    let ver = DiscoveryVersion {
        id: 1,
        version: "1.0.0".to_string(),
        storage_path: "garden/planting/1.0.0.zip".to_string(),
        archive_digest: "a".repeat(64),
        tags: vec!["version-tag".to_string()],
        yanked: false,
        purged_at: None,
        mcp_approval: "NotRequired".to_string(),
        mcp_servers_json: None,
        skills_json: None,
    };
    let skill = SkillFacts {
        name: "planting".to_string(),
        description: Some("Explain the growing season.".to_string()),
        tags: Some(vec![]),
        path: Some("skills/planting".to_string()),
        has_scripts: false,
        manual: Some(false),
        aliases: Some(vec!["sowing".to_string()]),
        examples: Some(vec!["plant carrots".to_string()]),
        negative_examples: Some(vec!["plant roses".to_string()]),
        depends_on_mcp: None,
        fingerprint: Some("b".repeat(64)),
    };
    let candidate = Candidate {
        package: pkg.clone(),
        version: ver.clone(),
        component: "planting".to_string(),
        fingerprint: "b".repeat(64),
        description: "Explain the growing season.".to_string(),
        skill: Some(skill),
        source: "garden".to_string(),
    };

    assert_eq!(score(&candidate, &tokens("plant roses")), 0);
    assert!(score(&candidate, &tokens("plant carrots")) >= 6);
    assert_eq!(score(&candidate, &tokens("sowing")), 5);
    assert_eq!(score(&candidate, &tokens("unrelated stuff")), 0);

    // MCP candidate falls back to version.tags when skill is None.
    let mcp_candidate = Candidate {
        package: pkg,
        version: ver,
        component: "db".to_string(),
        fingerprint: "c".repeat(64),
        description: "Remote database.".to_string(),
        skill: None,
        source: "garden".to_string(),
    };
    assert_eq!(score(&mcp_candidate, &tokens("version tag")), 6);
}

#[test]
fn tool_schemas_and_strict_argument_validation() {
    let list = schemas();
    assert_eq!(list.len(), 9);
    assert!(list.iter().any(|t| t["name"] == "discover"));
    assert!(list
        .iter()
        .all(|t| t["inputSchema"]["additionalProperties"] == false));

    let read_skill = ALL_TOOLS
        .iter()
        .find(|t| t.name == "read_skill")
        .expect("read_skill");
    assert!(read_skill
        .validate(&json!({"id": "a/b/c", "selection": "abc", "offset": 0}))
        .is_ok());
    assert!(read_skill
        .validate(&json!({"id": "a/b/c", "selection": "abc", "offset": -1}))
        .is_err());
    assert!(read_skill
        .validate(&json!({"id": "a/b/c", "selection": "abc", "offset": 1.5}))
        .is_err());
    assert!(read_skill
        .validate(&json!({"id": "a/b/c", "selection": "abc", "extra": "no"}))
        .is_err());
    assert!(read_skill.validate(&json!({"id": "a/b/c"})).is_err());
    assert!(read_skill
        .validate(&json!({"id": "   ", "selection": "abc"}))
        .is_err());
    assert!(read_skill
        .validate(&json!({"id": "a\0b", "selection": "abc"}))
        .is_err());

    let discover = ALL_TOOLS
        .iter()
        .find(|t| t.name == "discover")
        .expect("discover");
    assert!(discover
        .validate(&json!({"query": "a".repeat(512)}))
        .is_ok());
    assert!(discover
        .validate(&json!({"query": "a".repeat(513)}))
        .is_err());
}

#[test]
fn antiforgery_hmac_double_submit_and_restart_safety() {
    let mut config_a = Config::test(&[(
        "Auth__UserJwt__SigningKey",
        "0123456789abcdef0123456789abcdef-persistent-test-key",
    )]);
    config_a.development = false;
    let mut config_b = Config::test(&[(
        "Auth__UserJwt__SigningKey",
        "0123456789abcdef0123456789abcdef-persistent-test-key",
    )]);
    config_b.development = false;

    let review_id = Uuid::new_v4();
    let expires = (Utc::now() + Duration::minutes(10)).timestamp();
    let nonce = "abcdefghijklmnopqrstuv";
    let token = sign_antiforgery(&config_a, review_id, 42, nonce, expires).expect("sign");

    // Verifies across a separate Config instance (process restart / replica).
    assert_eq!(
        verify_antiforgery(&config_b, review_id, 42, nonce, &token).expect("verify"),
        AntiforgeryOutcome::Valid
    );
    // Wrong user, wrong review, wrong cookie, tampered signature all fail.
    assert_eq!(
        verify_antiforgery(&config_b, review_id, 99, nonce, &token).expect("wrong user"),
        AntiforgeryOutcome::Invalid
    );
    assert_eq!(
        verify_antiforgery(&config_b, Uuid::new_v4(), 42, nonce, &token).expect("wrong review"),
        AntiforgeryOutcome::Invalid
    );
    assert_eq!(
        verify_antiforgery(&config_b, review_id, 42, "differentnonce12345678", &token)
            .expect("wrong cookie"),
        AntiforgeryOutcome::Invalid
    );
    assert_eq!(
        verify_antiforgery(&config_b, review_id, 42, nonce, &format!("{token}x"))
            .expect("tampered"),
        AntiforgeryOutcome::Invalid
    );

    // Valid signature on expired timestamp reports Expired (distinct from Invalid).
    let expired_ts = (Utc::now() - Duration::seconds(5)).timestamp();
    let expired_tok = sign_antiforgery(&config_a, review_id, 42, nonce, expired_ts).expect("sign");
    assert_eq!(
        verify_antiforgery(&config_b, review_id, 42, nonce, &expired_tok).expect("expired"),
        AntiforgeryOutcome::Expired
    );

    // Production without SigningKey fails closed; Development falls back to ephemeral key.
    let prod_no_key = Config::default();
    assert!(antiforgery_key(&prod_no_key).is_err());
    let mut dev_no_key = Config::default();
    dev_no_key.development = true;
    assert!(antiforgery_key(&dev_no_key).is_ok());

    // Cookie parsing and HTML encoding.
    let mut headers = HeaderMap::new();
    headers.append(
        header::COOKIE,
        HeaderValue::from_static("other=1; ap_review_csrf=tok123; third=2"),
    );
    assert_eq!(
        parse_cookie(&headers, ANTIFORGERY_COOKIE).as_deref(),
        Some("tok123")
    );
    assert_eq!(
        html_encode("<script>\"'&</script>"),
        "&lt;script&gt;&quot;&#39;&amp;&lt;/script&gt;"
    );
}

// ============================================================================
// PostgreSQL + Local Store + Axum Router integration parity tests
// ============================================================================

async fn rebuild_state(base: &AppState, overrides: &[(&str, &str)]) -> AppState {
    let mut config = Config::test(&[
        (
            "ConnectionStrings__Marketplace",
            base.config
                .get("ConnectionStrings__Marketplace")
                .expect("db url"),
        ),
        (
            "ArtifactKeeper__LocalPath",
            base.config
                .get("ArtifactKeeper__LocalPath")
                .expect("local store path"),
        ),
        ("Mcp__AllowedRemoteDomains__0", "*.contoso.internal"),
        ("Server__PublicBaseUrl", "https://marketplace.test"),
        ("Auth__AdminAccounts__0", r"TEST\admin"),
        ("Auth__OfficialPublishers__0", r"TEST\curator"),
        ("Catalog__OnboardingBundle", "official/onboarding"),
    ]);
    if let Some(key) = base.config.get("Auth__UserJwt__SigningKey") {
        config.extend(&[("Auth__UserJwt__SigningKey", key)]);
    }
    config.extend(overrides);
    AppState::new(config).await.expect("rebuilt AppState")
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    user: Option<&str>,
    groups: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(u) = user {
        builder = builder.header("X-Dev-User", u);
    }
    if let Some(g) = groups {
        builder = builder.header("X-Dev-Groups", g);
    }
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = builder.body(Body::from(body)).expect("build request");
    let res = app.clone().oneshot(req).await.expect("router response");
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = to_bytes(res.into_body(), 4 * 1024 * 1024)
        .await
        .expect("read body")
        .to_vec();
    (status, headers, bytes)
}

async fn call_tool(
    app: &Router,
    user: &str,
    groups: Option<&str>,
    name: &str,
    arguments: Value,
    expected_error_status: Option<u64>,
) -> Value {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments },
    });
    let (status, headers, bytes) = send(
        app,
        Method::POST,
        "/api/v2/mcp",
        Some(user),
        groups,
        &[("content-type", "application/json")],
        serde_json::to_vec(&payload).expect("json"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "unexpected status: {}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(
        headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let doc: Value = serde_json::from_slice(&bytes).expect("parse rpc response");
    let result = doc
        .get("result")
        .unwrap_or_else(|| panic!("no result: {doc}"));
    assert_eq!(
        result["isError"].as_bool(),
        Some(expected_error_status.is_some()),
        "unexpected isError: {doc}"
    );
    let data = result["structuredContent"].clone();
    if let Some(err_status) = expected_error_status {
        assert_eq!(
            data["status"].as_u64(),
            Some(err_status),
            "unexpected tool error status: {doc}"
        );
    }
    data
}

fn review_path(change: &Value) -> String {
    let url = change["reviewUrl"].as_str().expect("reviewUrl");
    url::Url::parse(url)
        .expect("parse reviewUrl")
        .path()
        .to_string()
}

fn extract_form_token(html: &str) -> String {
    html.split("name=\"__RequestVerificationToken\" value=\"")
        .nth(1)
        .expect("hidden token input")
        .split('"')
        .next()
        .expect("token value")
        .to_string()
}

fn extract_cookie_pair(headers: &HeaderMap) -> String {
    let raw = headers
        .get(header::SET_COOKIE)
        .expect("Set-Cookie header")
        .to_str()
        .expect("utf8 cookie");
    raw.split(';').next().expect("name=value").to_string()
}

async fn decide(
    app: &Router,
    user: &str,
    groups: Option<&str>,
    change: &Value,
    decision: &str,
    expected: StatusCode,
) -> String {
    let path = review_path(change);
    let (get_status, get_headers, get_body) =
        send(app, Method::GET, &path, Some(user), groups, &[], vec![]).await;
    assert_eq!(
        get_status,
        StatusCode::OK,
        "GET {path} failed: {}",
        String::from_utf8_lossy(&get_body)
    );
    let html = String::from_utf8(get_body).expect("utf8 html");
    let token = extract_form_token(&html);
    let cookie = extract_cookie_pair(&get_headers);
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("__RequestVerificationToken", &token)
        .append_pair("decision", decision)
        .finish();
    let (post_status, _, post_body) = send(
        app,
        Method::POST,
        &path,
        Some(user),
        groups,
        &[
            ("content-type", "application/x-www-form-urlencoded"),
            ("cookie", &cookie),
        ],
        form.into_bytes(),
    )
    .await;
    let body_text = String::from_utf8_lossy(&post_body).into_owned();
    assert_eq!(post_status, expected, "POST {path} body: {body_text}");
    let (after_status, _, _) = send(app, Method::GET, &path, Some(user), groups, &[], vec![]).await;
    assert_eq!(after_status, StatusCode::NOT_FOUND);
    body_text
}

async fn publish_archive(app: &Router, user: &str, ns: &str, pkg: &str, archive: &[u8]) {
    let (ct, body) = build_multipart_archive(archive);
    let (status, _, resp) = send(
        app,
        Method::POST,
        &format!("/api/v2/packages/{ns}/{pkg}/versions"),
        Some(user),
        None,
        &[("content-type", &ct)],
        body,
    )
    .await;
    assert!(
        status == StatusCode::CREATED || status == StatusCode::OK,
        "publish {ns}/{pkg} failed ({status}): {}",
        String::from_utf8_lossy(&resp)
    );
}

async fn create_team(app: &Router, user: &str, ns: &str, display_name: &str) {
    let payload = json!({ "namespace": ns, "displayName": display_name });
    let (status, _, resp) = send(
        app,
        Method::POST,
        "/api/v2/teams",
        Some(user),
        None,
        &[("content-type", "application/json")],
        serde_json::to_vec(&payload).expect("json"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "create team failed: {}",
        String::from_utf8_lossy(&resp)
    );
}

#[tokio::test]
async fn pg_personal_review_lifecycle_controls_and_antiforgery() {
    let Some(harness) = TestHarness::configured(&[(
        "Auth__UserJwt__SigningKey",
        "test-discovery-signing-key-at-least-32-bytes-long!",
    )])
    .await
    else {
        return;
    };
    let app = crate::router(harness.state.clone());
    let dawn = r"TEST\dawn";
    let dusk = r"TEST\dusk";

    let pkg = make_skill_package(
        "dawn",
        "sundial",
        "Says hello when asked to greet someone.",
        Some(("references/time.md", "extra content\n")),
    );
    publish_archive(&app, dawn, "dawn", "sundial", &pkg).await;

    let pending = call_tool(
        &app,
        dawn,
        None,
        "update_preferences",
        json!({"mode": "automatic"}),
        None,
    )
    .await;
    let path = review_path(&pending);

    // Another user gets 404.
    let (other_status, _, _) = send(&app, Method::GET, &path, Some(dusk), None, &[], vec![]).await;
    assert_eq!(other_status, StatusCode::NOT_FOUND);

    // Empty POST without antiforgery returns 403 and leaves review pending.
    let (empty_post, _, _) = send(&app, Method::POST, &path, Some(dawn), None, &[], vec![]).await;
    assert_eq!(empty_post, StatusCode::FORBIDDEN);

    // Fetch review page and inspect CSP, Cache-Control, and HttpOnly cookie.
    let (get_status, get_headers, get_body) =
        send(&app, Method::GET, &path, Some(dawn), None, &[], vec![]).await;
    assert_eq!(get_status, StatusCode::OK);
    let csp = get_headers
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(csp.contains("form-action 'self'"), "CSP was {csp}");
    assert_eq!(
        get_headers
            .get(header::REFERRER_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        get_headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let set_cookie = get_headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Lax"));
    assert!(set_cookie.contains("Path=/api/v2/discovery/review/"));

    let html = String::from_utf8(get_body).expect("html");
    let token = extract_form_token(&html);
    let cookie = extract_cookie_pair(&get_headers);
    let valid_form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("__RequestVerificationToken", &token)
        .append_pair("decision", "approve")
        .finish();

    // Cross-site Sec-Fetch-Site, evil Origin, wrong cookie, tampered token all return 403.
    let (csrf_site, _, _) = send(
        &app,
        Method::POST,
        &path,
        Some(dawn),
        None,
        &[
            ("content-type", "application/x-www-form-urlencoded"),
            ("cookie", &cookie),
            ("sec-fetch-site", "cross-site"),
        ],
        valid_form.as_bytes().to_vec(),
    )
    .await;
    assert_eq!(csrf_site, StatusCode::FORBIDDEN);

    let (csrf_origin, _, _) = send(
        &app,
        Method::POST,
        &path,
        Some(dawn),
        None,
        &[
            ("content-type", "application/x-www-form-urlencoded"),
            ("cookie", &cookie),
            ("origin", "https://evil.example"),
        ],
        valid_form.as_bytes().to_vec(),
    )
    .await;
    assert_eq!(csrf_origin, StatusCode::FORBIDDEN);

    let (bad_cookie, _, _) = send(
        &app,
        Method::POST,
        &path,
        Some(dawn),
        None,
        &[
            ("content-type", "application/x-www-form-urlencoded"),
            ("cookie", "ap_review_csrf=wrongnonce"),
        ],
        valid_form.as_bytes().to_vec(),
    )
    .await;
    assert_eq!(bad_cookie, StatusCode::FORBIDDEN);

    // Still Manual: discover returns 403, search_marketplace returns listing without selection.
    call_tool(
        &app,
        dawn,
        None,
        "discover",
        json!({"query": "sundial"}),
        Some(403),
    )
    .await;
    let search = call_tool(
        &app,
        dawn,
        None,
        "search_marketplace",
        json!({"query": "sundial"}),
        None,
    )
    .await;
    let pkgs = search["packages"].as_array().expect("packages");
    assert_eq!(pkgs.len(), 1);
    assert!(pkgs[0].get("selection").is_none());

    // Queue a second opt-in link, then rebuild AppState (simulating server restart) before approving the first.
    let stale = call_tool(
        &app,
        dawn,
        None,
        "update_preferences",
        json!({"mode": "automatic"}),
        None,
    )
    .await;
    let restarted_state = rebuild_state(&harness.state, &[]).await;
    let restarted_app = crate::router(restarted_state.clone());
    let (approve_status, _, _) = send(
        &restarted_app,
        Method::POST,
        &path,
        Some(dawn),
        None,
        &[
            ("content-type", "application/x-www-form-urlencoded"),
            ("cookie", &cookie),
        ],
        valid_form.into_bytes(),
    )
    .await;
    restarted_state.db.close().await;
    assert_eq!(approve_status, StatusCode::OK);

    // Replay returns 404.
    let (replay, _, _) = send(&app, Method::GET, &path, Some(dawn), None, &[], vec![]).await;
    assert_eq!(replay, StatusCode::NOT_FOUND);

    // Second stale review conflicts with 409 because revision changed.
    decide(&app, dawn, None, &stale, "approve", StatusCode::CONFLICT).await;

    // Discover and read skill + reference.
    let found = call_tool(
        &app,
        dawn,
        None,
        "discover",
        json!({"query": "sundial"}),
        None,
    )
    .await;
    let hit = &found["matches"].as_array().expect("matches")[0];
    let id = "dawn/sundial/sundial";
    assert_eq!(hit["id"].as_str(), Some(id));
    let selection = hit["selection"].as_str().expect("selection").to_string();

    call_tool(
        &app,
        dawn,
        None,
        "read_skill",
        json!({"id": id, "selection": "stale"}),
        Some(409),
    )
    .await;
    let skill = call_tool(
        &app,
        dawn,
        None,
        "read_skill",
        json!({"id": id, "selection": selection}),
        None,
    )
    .await;
    assert!(skill["guidance"]["text"]
        .as_str()
        .unwrap_or_default()
        .contains("friendly greeting"));

    let doc = call_tool(
        &app,
        dawn,
        None,
        "read_reference",
        json!({"id": id, "selection": selection, "reference": "references/time.md"}),
        None,
    )
    .await;
    assert_eq!(doc["guidance"]["text"].as_str(), Some("extra content\n"));

    call_tool(
        &app,
        dawn,
        None,
        "read_reference",
        json!({"id": id, "selection": selection, "reference": "../SKILL.md"}),
        Some(404),
    )
    .await;

    // Explain via get_preferences(id) and view preferences via get_preferences().
    let explained = call_tool(&app, dawn, None, "get_preferences", json!({"id": id}), None).await;
    assert_eq!(explained["id"].as_str(), Some(id));
    let prefs = call_tool(&app, dawn, None, "get_preferences", json!({}), None).await;
    assert_eq!(prefs["preferences"]["mode"].as_str(), Some("automatic"));
    assert_eq!(prefs["personalNamespace"].as_str(), Some("dawn"));

    // Exclusion and opt-out apply immediately.
    call_tool(
        &app,
        dawn,
        None,
        "update_preferences",
        json!({"exclude": id}),
        None,
    )
    .await;
    call_tool(
        &app,
        dawn,
        None,
        "read_skill",
        json!({"id": id, "selection": selection}),
        Some(404),
    )
    .await;

    call_tool(
        &app,
        dawn,
        None,
        "update_preferences",
        json!({"mode": "manual"}),
        None,
    )
    .await;
    call_tool(
        &app,
        dawn,
        None,
        "read_skill",
        json!({"id": id, "selection": selection}),
        Some(403),
    )
    .await;

    // Explicit opt-out while already manual invalidates an open opt-in link.
    let pending_opt_in = call_tool(
        &app,
        dawn,
        None,
        "update_preferences",
        json!({"mode": "automatic"}),
        None,
    )
    .await;
    call_tool(
        &app,
        dawn,
        None,
        "update_preferences",
        json!({"mode": "manual"}),
        None,
    )
    .await;
    decide(
        &app,
        dawn,
        None,
        &pending_opt_in,
        "approve",
        StatusCode::CONFLICT,
    )
    .await;

    harness.cleanup().await;
}

#[tokio::test]
async fn pg_endorsements_legacy_backfill_releases_and_group_changes() {
    let Some(harness) = TestHarness::setup().await else {
        return;
    };
    let app = crate::router(harness.state.clone());
    let owner = r"TEST\sunowner";
    let author = r"TEST\sunwriter";
    let reader = r"TEST\sunreader";

    create_team(&app, owner, "solar", "Solar team").await;
    let (bind_status, _, _) = send(
        &app,
        Method::PUT,
        "/api/v2/teams/solar/groups",
        Some(owner),
        None,
        &[("content-type", "application/json")],
        serde_json::to_vec(&json!({"group": "nightshift", "role": "member"})).expect("json"),
    )
    .await;
    assert_eq!(bind_status, StatusCode::OK);

    // Also publish an eligible remote MCP package under solar so we can verify check-host-connection later.
    let mcp_dep = make_skill_and_mcp_package(
        "solar",
        "tools",
        "Solar remote tools.",
        "https://solar.contoso.internal/mcp",
    );
    publish_archive(&app, owner, "solar", "tools", &mcp_dep).await;

    let opt_in = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "update_preferences",
        json!({"mode": "automatic"}),
        None,
    )
    .await;
    decide(
        &app,
        reader,
        Some("nightshift"),
        &opt_in,
        "approve",
        StatusCode::OK,
    )
    .await;

    let pack = |first: &str, second: &str| {
        let manifest = r#"{"version":2,"source":{"id":"sunwriter","name":"Sun","description":"Test packages."},"packages":[{"id":"sunset","name":"Sunset","description":"Overnight check.","components":[{"id":"daily","kind":"skill","path":"skills/daily"},{"id":"weekly","kind":"skill","path":"skills/weekly"}]}]}"#;
        let daily = format!(
            "---\nname: daily\ndescription: Check the nightly run.\nmetadata:\n  aliases: [moonbeam]\n  dependsOnMcp: [solar/tools/missing, solar/tools/database]\n---\n{first}"
        );
        let weekly =
            format!("---\nname: weekly\ndescription: Check moonbeam again.\n---\n{second}");
        make_zip(&[
            ("agent-plugins.json", manifest.as_bytes()),
            ("skills/daily/SKILL.md", daily.as_bytes()),
            ("skills/weekly/SKILL.md", weekly.as_bytes()),
            ("skills/weekly/check", b"executable"),
        ])
    };
    publish_archive(&app, author, "sunwriter", "sunset", &pack("one", "one")).await;

    // Unendorsed community package is invisible to member's automatic discover.
    let initial_hits = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert!(initial_hits["matches"]
        .as_array()
        .expect("matches")
        .is_empty());

    let id = "sunwriter/sunset/daily";
    call_tool(
        &app,
        reader,
        Some("nightshift"),
        "endorse",
        json!({"team": "solar", "id": id}),
        Some(403),
    )
    .await;
    call_tool(
        &app,
        owner,
        None,
        "endorse",
        json!({"team": "solar", "id": "sunwriter/sunset/weekly"}),
        Some(422),
    )
    .await;

    // Simulate a legacy publication with manual: null and no fingerprint.
    sqlx::query(
        r#"UPDATE "PackageVersions" v
           SET "SkillsJson" = '[{"name":"daily","tags":[],"path":"skills/daily"}]'::jsonb
           FROM "Packages" p
           WHERE v."PackageId" = p."Id" AND p."Namespace" = 'sunwriter'"#,
    )
    .execute(&harness.state.db)
    .await
    .expect("seed legacy skills json");

    let author_opt = call_tool(
        &app,
        author,
        None,
        "update_preferences",
        json!({"mode": "automatic"}),
        None,
    )
    .await;
    decide(&app, author, None, &author_opt, "approve", StatusCode::OK).await;
    let author_hits = call_tool(
        &app,
        author,
        None,
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert!(author_hits["matches"]
        .as_array()
        .expect("matches")
        .is_empty());

    // Owner explicit endorsement re-inspects verified archive and backfills SkillsJson.
    let endorse_req = call_tool(
        &app,
        owner,
        None,
        "endorse",
        json!({"team": "solar", "id": id}),
        None,
    )
    .await;
    decide(&app, owner, None, &endorse_req, "approve", StatusCode::OK).await;

    let hits_v1 = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert_eq!(hits_v1["matches"][0]["version"].as_str(), Some("1.0.0"));

    // v1.0.1 changes only sibling weekly -> unchanged daily advances to 1.0.1.
    publish_archive(&app, author, "sunwriter", "sunset", &pack("one", "two")).await;
    let hits_v1_1 = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert_eq!(hits_v1_1["matches"][0]["version"].as_str(), Some("1.0.1"));

    // v1.0.2 changes daily -> member falls back to reviewed 1.0.0.
    publish_archive(&app, author, "sunwriter", "sunset", &pack("two", "two")).await;
    let hits_v1_2 = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    let hit = &hits_v1_2["matches"][0];
    assert_eq!(hit["version"].as_str(), Some("1.0.0"));
    let old_selection = hit["selection"].as_str().expect("selection").to_string();

    // Former member (no nightshift group) loses access immediately on read_skill.
    call_tool(
        &app,
        reader,
        None,
        "read_skill",
        json!({"id": id, "selection": old_selection}),
        Some(404),
    )
    .await;

    // Current member reads 1.0.0 and sees both unavailable and check-host-connection dependencies.
    let guide = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "read_skill",
        json!({"id": id, "selection": old_selection}),
        None,
    )
    .await;
    let deps = guide["guidance"]["dependencies"].as_array().expect("deps");
    assert_eq!(deps.len(), 2);
    assert_eq!(deps[0]["status"].as_str(), Some("unavailable"));
    assert_eq!(deps[1]["status"].as_str(), Some("check-host-connection"));
    assert_eq!(deps[1]["version"].as_str(), Some("1.0.0"));
    assert_eq!(deps[1]["auth"].as_str(), Some("none"));

    // Owner renews endorsement: review page shows "Changed SKILL.md".
    let renewal = call_tool(
        &app,
        owner,
        None,
        "endorse",
        json!({"team": "solar", "id": id}),
        None,
    )
    .await;
    let (rev_status, _, rev_body) = send(
        &app,
        Method::GET,
        &review_path(&renewal),
        Some(owner),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(rev_status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&rev_body).contains("Changed SKILL.md"));
    decide(&app, owner, None, &renewal, "approve", StatusCode::OK).await;

    let hits_renewed = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert_eq!(
        hits_renewed["matches"][0]["version"].as_str(),
        Some("1.0.2")
    );
    call_tool(
        &app,
        reader,
        Some("nightshift"),
        "read_skill",
        json!({"id": id, "selection": old_selection}),
        Some(409),
    )
    .await;

    // Team exclusion and re-inclusion (requiring review).
    call_tool(
        &app,
        reader,
        Some("nightshift"),
        "update_preferences",
        json!({"exclude": "team:solar"}),
        None,
    )
    .await;
    let after_exc = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert!(after_exc["matches"].as_array().expect("matches").is_empty());

    let reinclude = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "update_preferences",
        json!({"include": "team:solar"}),
        None,
    )
    .await;
    decide(
        &app,
        reader,
        Some("nightshift"),
        &reinclude,
        "approve",
        StatusCode::OK,
    )
    .await;
    let after_inc = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert_eq!(after_inc["matches"].as_array().expect("matches").len(), 1);

    // Owner withdraws endorsement.
    let withdraw = call_tool(
        &app,
        owner,
        None,
        "endorse",
        json!({"team": "solar", "id": id, "remove": true}),
        None,
    )
    .await;
    decide(&app, owner, None, &withdraw, "approve", StatusCode::OK).await;
    let after_withdraw = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert!(after_withdraw["matches"]
        .as_array()
        .expect("matches")
        .is_empty());
    call_tool(
        &app,
        reader,
        Some("nightshift"),
        "read_skill",
        json!({"id": id, "selection": old_selection}),
        Some(404),
    )
    .await;

    // Endorse a remote MCP server under team solar and verify review text, DB fingerprint, and discovery.
    let mcp_endorse = call_tool(
        &app,
        owner,
        None,
        "endorse",
        json!({"team": "solar", "id": "solar/tools/database"}),
        None,
    )
    .await;
    let (mcp_rev_status, _, mcp_rev_body) = send(
        &app,
        Method::GET,
        &review_path(&mcp_endorse),
        Some(owner),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(mcp_rev_status, StatusCode::OK);
    let mcp_rev_html = String::from_utf8_lossy(&mcp_rev_body);
    assert!(mcp_rev_html.contains("Remote server https://solar.contoso.internal/mcp"));
    assert!(mcp_rev_html.contains("Sign-in: none"));
    decide(&app, owner, None, &mcp_endorse, "approve", StatusCode::OK).await;

    let mcp_discover = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "database solar"}),
        None,
    )
    .await;
    let mcp_match = mcp_discover["matches"]
        .as_array()
        .expect("matches")
        .iter()
        .find(|m| m["id"] == "solar/tools/database")
        .expect("endorsed remote mcp");
    assert_eq!(mcp_match["kind"].as_str(), Some("mcp"));
    assert_eq!(mcp_match["source"].as_str(), Some("endorsed by solar"));

    // Official curator endorses a component under "official" (claiming official publisher row) so officialOnly users see it.
    let curator = r"TEST\curator";
    let off_endorse = call_tool(
        &app,
        curator,
        None,
        "endorse",
        json!({"team": "official", "id": id}),
        None,
    )
    .await;
    decide(&app, curator, None, &off_endorse, "approve", StatusCode::OK).await;
    call_tool(
        &app,
        reader,
        Some("nightshift"),
        "update_preferences",
        json!({"officialOnly": true}),
        None,
    )
    .await;
    let off_hits = call_tool(
        &app,
        reader,
        Some("nightshift"),
        "discover",
        json!({"query": "moonbeam"}),
        None,
    )
    .await;
    assert_eq!(
        off_hits["matches"][0]["source"].as_str(),
        Some("endorsed by official")
    );

    harness.cleanup().await;
}

#[tokio::test]
async fn pg_manual_scripted_caps_pause_switch_and_cleanup() {
    let Some(harness) = TestHarness::setup().await else {
        return;
    };
    let app = crate::router(harness.state.clone());
    let garden = r"TEST\garden";

    let opt_in = call_tool(
        &app,
        garden,
        None,
        "update_preferences",
        json!({"mode": "automatic"}),
        None,
    )
    .await;
    decide(&app, garden, None, &opt_in, "approve", StatusCode::OK).await;

    let body = "---\nname: planting\ndescription: Explain the growing season.\nmetadata:\n  examples: [plant carrots]\n  negativeExamples: [plant roses]\n---\nNever include this body in a search.";
    let draft = call_tool(
        &app,
        garden,
        None,
        "publish_skill",
        json!({"package": "garden/planting", "body": body}),
        None,
    )
    .await;
    decide(&app, garden, None, &draft, "approve", StatusCode::OK).await;

    let neg = call_tool(
        &app,
        garden,
        None,
        "discover",
        json!({"query": "plant roses"}),
        None,
    )
    .await;
    assert!(neg["matches"].as_array().expect("matches").is_empty());

    let pos = call_tool(
        &app,
        garden,
        None,
        "discover",
        json!({"query": "plant carrots"}),
        None,
    )
    .await;
    assert_eq!(pos["matches"].as_array().expect("matches").len(), 1);
    assert!(!pos.to_string().contains("Never include"));

    // Updating to disable-model-invocation: true omits the skill.
    let manual_body = body.replace(
        "name: planting",
        "name: planting\ndisable-model-invocation: true",
    );
    let draft2 = call_tool(
        &app,
        garden,
        None,
        "publish_skill",
        json!({"package": "garden/planting", "body": manual_body}),
        None,
    )
    .await;
    decide(&app, garden, None, &draft2, "approve", StatusCode::OK).await;
    let after_manual = call_tool(
        &app,
        garden,
        None,
        "discover",
        json!({"query": "plant carrots"}),
        None,
    )
    .await;
    assert!(after_manual["matches"]
        .as_array()
        .expect("matches")
        .is_empty());

    // Scripted skill omitted.
    let harvest = make_skill_package(
        "garden",
        "harvest",
        "Harvesting script.",
        Some(("scripts/script.py", "print('hi')\n")),
    );
    publish_archive(&app, garden, "garden", "harvest", &harvest).await;
    let after_script = call_tool(
        &app,
        garden,
        None,
        "discover",
        json!({"query": "harvest"}),
        None,
    )
    .await;
    assert!(after_script["matches"]
        .as_array()
        .expect("matches")
        .is_empty());

    // Cap discover results at 5.
    for i in 0..6 {
        let name = format!("plan-{i}");
        let zip = make_skill_package("garden", &name, "Winter garden planning.", None);
        publish_archive(&app, garden, "garden", &name, &zip).await;
    }
    let winter = call_tool(
        &app,
        garden,
        None,
        "discover",
        json!({"query": "winter"}),
        None,
    )
    .await;
    assert_eq!(winter["matches"].as_array().expect("matches").len(), 5);

    // Pilot pause switch blocks discover with 403 while search_marketplace still works.
    let paused_state =
        rebuild_state(&harness.state, &[("Server__DiscoveryEnabled", "false")]).await;
    let paused_app = crate::router(paused_state.clone());
    call_tool(
        &paused_app,
        garden,
        None,
        "discover",
        json!({"query": "winter"}),
        Some(403),
    )
    .await;
    let paused_search = call_tool(
        &paused_app,
        garden,
        None,
        "search_marketplace",
        json!({"query": "winter"}),
        None,
    )
    .await;
    paused_state.db.close().await;
    assert_eq!(
        paused_search["packages"]
            .as_array()
            .expect("packages")
            .len(),
        5
    );

    // officialOnly = true hides personal namespace immediately.
    call_tool(
        &app,
        garden,
        None,
        "update_preferences",
        json!({"officialOnly": true}),
        None,
    )
    .await;
    let after_official = call_tool(
        &app,
        garden,
        None,
        "discover",
        json!({"query": "winter"}),
        None,
    )
    .await;
    assert!(after_official["matches"]
        .as_array()
        .expect("matches")
        .is_empty());

    // Expired review rows return 404 and are swept by cleanup_expired while live rows remain.
    let uid: i32 = sqlx::query_scalar(r#"SELECT "Id" FROM "Users" WHERE "Namespace" = 'garden'"#)
        .fetch_one(&harness.state.db)
        .await
        .expect("garden user id");
    let expired_id = Uuid::new_v4();
    let active_id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "DiscoveryReviews" ("Id", "UserId", "Action", "Payload", "Summary", "ExpiresAt")
           VALUES ($1, $2, 'Change discovery', '{}', 'expired', $3),
                  ($4, $2, 'Change discovery', '{}', 'active', $5)"#,
    )
    .bind(expired_id)
    .bind(uid)
    .bind(Utc::now() - Duration::minutes(1))
    .bind(active_id)
    .bind(Utc::now() + Duration::minutes(10))
    .execute(&harness.state.db)
    .await
    .expect("seed reviews");

    let (exp_status, _, _) = send(
        &app,
        Method::GET,
        &format!("/api/v2/discovery/review/{expired_id}"),
        Some(garden),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(exp_status, StatusCode::NOT_FOUND);

    let swept = cleanup_expired(&harness.state.db)
        .await
        .expect("cleanup_expired");
    assert_eq!(swept, 1);
    let remaining: i64 = sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "DiscoveryReviews""#)
        .fetch_one(&harness.state.db)
        .await
        .expect("count remaining");
    assert_eq!(remaining, 1);

    // Max 20 open reviews per user returns 429 on the 21st.
    for _ in 0..19 {
        call_tool(
            &app,
            garden,
            None,
            "update_preferences",
            json!({"officialOnly": false}),
            None,
        )
        .await;
    }
    call_tool(
        &app,
        garden,
        None,
        "update_preferences",
        json!({"officialOnly": false}),
        Some(429),
    )
    .await;

    harness.cleanup().await;
}

#[tokio::test]
async fn pg_protocol_mcp_servers_publish_and_feedback() {
    let Some(harness) = TestHarness::setup().await else {
        return;
    };
    let app = crate::router(harness.state.clone());
    let user = r"TEST\observatory";
    let init = json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "initialize",
        "params": { "protocolVersion": "2025-06-18" },
    });

    // Anonymous POST -> 401; GET -> 405; wrong Content-Type -> 415; bad protocol -> 400; bad Origin -> 403.
    let (anon, _, _) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        None,
        None,
        &[("content-type", "application/json")],
        serde_json::to_vec(&init).expect("json"),
    )
    .await;
    assert_eq!(anon, StatusCode::UNAUTHORIZED);

    let (get_mcp, _, _) = send(
        &app,
        Method::GET,
        "/api/v2/mcp",
        Some(user),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(get_mcp, StatusCode::METHOD_NOT_ALLOWED);

    let (bad_ct, _, _) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        Some(user),
        None,
        &[("content-type", "text/plain")],
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(bad_ct, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let (bad_proto, _, _) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        Some(user),
        None,
        &[
            ("content-type", "application/json"),
            ("mcp-protocol-version", "1999-01-01"),
        ],
        serde_json::to_vec(&init).expect("json"),
    )
    .await;
    assert_eq!(bad_proto, StatusCode::BAD_REQUEST);

    let (bad_origin, _, _) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        Some(user),
        None,
        &[
            ("content-type", "application/json"),
            ("origin", "https://unrelated.example"),
        ],
        serde_json::to_vec(&init).expect("json"),
    )
    .await;
    assert_eq!(bad_origin, StatusCode::FORBIDDEN);

    // Invalid JSON -> -32700; unknown method -> -32601; initialize -> 2025-06-18; notifications -> 202; ping -> {}.
    let (inv_status, _, inv_body) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        Some(user),
        None,
        &[("content-type", "application/json")],
        b"{not json".to_vec(),
    )
    .await;
    assert_eq!(inv_status, StatusCode::OK);
    let inv_json: Value = serde_json::from_slice(&inv_body).expect("json");
    assert_eq!(inv_json["error"]["code"].as_i64(), Some(-32700));

    let (init_status, _, init_body) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        Some(user),
        None,
        &[("content-type", "application/json")],
        serde_json::to_vec(&init).expect("json"),
    )
    .await;
    assert_eq!(init_status, StatusCode::OK);
    let hello: Value = serde_json::from_slice(&init_body).expect("json");
    assert_eq!(
        hello["result"]["protocolVersion"].as_str(),
        Some("2025-06-18")
    );

    let (notif_status, _, _) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        Some(user),
        None,
        &[("content-type", "application/json")],
        serde_json::to_vec(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .expect("json"),
    )
    .await;
    assert_eq!(notif_status, StatusCode::ACCEPTED);

    let (list_status, _, list_body) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        Some(user),
        None,
        &[("content-type", "application/json")],
        serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
            .expect("json"),
    )
    .await;
    assert_eq!(list_status, StatusCode::OK);
    let tools_doc: Value = serde_json::from_slice(&list_body).expect("json");
    assert!(tools_doc["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .any(|t| t["name"] == "discover"));

    // Opt in, verify pending external MCP is hidden, internal remote MCP is discoverable without leaking DB_TOKEN.
    let opt_in = call_tool(
        &app,
        user,
        None,
        "update_preferences",
        json!({"mode": "automatic"}),
        None,
    )
    .await;
    decide(&app, user, None, &opt_in, "approve", StatusCode::OK).await;

    let ext = make_skill_and_mcp_package(
        "observatory",
        "nebula",
        "Spectral readings.",
        "https://db.contoso.example/mcp",
    );
    publish_archive(&app, user, "observatory", "nebula", &ext).await;
    let ext_hits = call_tool(
        &app,
        user,
        None,
        "discover",
        json!({"query": "nebula"}),
        None,
    )
    .await;
    assert!(ext_hits["matches"].as_array().expect("matches").is_empty());

    let internal = make_skill_and_mcp_package(
        "observatory",
        "nebula",
        "Spectral readings.",
        "https://sky.contoso.internal/mcp",
    );
    publish_archive(&app, user, "observatory", "nebula", &internal).await;
    let int_hits = call_tool(
        &app,
        user,
        None,
        "discover",
        json!({"query": "nebula"}),
        None,
    )
    .await;
    let mcp_hit = int_hits["matches"]
        .as_array()
        .expect("matches")
        .iter()
        .find(|m| m["kind"] == "mcp")
        .expect("mcp hit");
    assert!(!int_hits.to_string().contains("DB_TOKEN"));
    call_tool(
        &app,
        user,
        None,
        "read_skill",
        json!({"id": mcp_hit["id"], "selection": mcp_hit["selection"]}),
        Some(409),
    )
    .await;

    // Machine/scoped token cannot call /api/v2/mcp (403).
    create_team(&app, user, "astro", "Astro").await;
    let (tok_status, _, tok_body) = send(
        &app,
        Method::POST,
        "/api/v2/tokens",
        Some(user),
        None,
        &[("content-type", "application/json")],
        serde_json::to_vec(&json!({"namespace": "astro", "scope": "read", "name": "worker"}))
            .expect("json"),
    )
    .await;
    assert_eq!(tok_status, StatusCode::CREATED);
    let token_val: Value = serde_json::from_slice(&tok_body).expect("json");
    let secret = token_val["token"].as_str().expect("token");
    let (worker_mcp, _, _) = send(
        &app,
        Method::POST,
        "/api/v2/mcp",
        None,
        None,
        &[
            ("authorization", &format!("Bearer {secret}")),
            ("content-type", "application/json"),
        ],
        serde_json::to_vec(&init).expect("json"),
    )
    .await;
    assert_eq!(worker_mcp, StatusCode::FORBIDDEN);

    // Publish skill + feedback review (cancel then approve).
    let stargazer = r"TEST\stargazer";
    let pub_review = call_tool(
        &app,
        stargazer,
        None,
        "publish_skill",
        json!({
            "package": "stargazer/stars",
            "body": "---\nname: stars\ndescription: Find stars in the sky.\n---\nLook up."
        }),
        None,
    )
    .await;
    let (pre_pkg, _, _) = send(
        &app,
        Method::GET,
        "/api/v2/packages/stargazer/stars",
        Some(stargazer),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(pre_pkg, StatusCode::NOT_FOUND);

    let pub_text = decide(
        &app,
        stargazer,
        None,
        &pub_review,
        "approve",
        StatusCode::OK,
    )
    .await;
    assert_eq!(pub_text, "Published stargazer/stars 1.0.0.");
    let (post_pkg, _, _) = send(
        &app,
        Method::GET,
        "/api/v2/packages/stargazer/stars",
        Some(stargazer),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(post_pkg, StatusCode::OK);

    let report_args = json!({
        "package": "stargazer/stars",
        "kind": "bug",
        "text": "Missing the southern sky."
    });
    let cancel_review =
        call_tool(&app, stargazer, None, "feedback", report_args.clone(), None).await;
    let cancel_text = decide(
        &app,
        stargazer,
        None,
        &cancel_review,
        "cancel",
        StatusCode::OK,
    )
    .await;
    assert_eq!(cancel_text, "Cancelled. Nothing was applied.");

    let (fb1_status, _, fb1_body) = send(
        &app,
        Method::GET,
        "/api/v2/packages/stargazer/stars/feedback",
        Some(stargazer),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(fb1_status, StatusCode::OK);
    let fb1: Value = serde_json::from_slice(&fb1_body).expect("json");
    assert!(fb1.as_array().expect("feedback array").is_empty());

    let approve_review = call_tool(&app, stargazer, None, "feedback", report_args, None).await;
    decide(
        &app,
        stargazer,
        None,
        &approve_review,
        "approve",
        StatusCode::OK,
    )
    .await;

    let (fb2_status, _, fb2_body) = send(
        &app,
        Method::GET,
        "/api/v2/packages/stargazer/stars/feedback",
        Some(stargazer),
        None,
        &[],
        vec![],
    )
    .await;
    assert_eq!(fb2_status, StatusCode::OK);
    let fb2: Value = serde_json::from_slice(&fb2_body).expect("json");
    assert_eq!(fb2.as_array().expect("feedback array").len(), 1);
    assert_eq!(fb2[0]["context"]["version"].as_str(), Some("1.0.0"));

    // Editing a multi-file package via publish_skill returns 409 because it would remove sibling files.
    let multi = make_skill_package(
        "stargazer",
        "atlas",
        "Star atlas.",
        Some(("references/map.md", "north\n")),
    );
    publish_archive(&app, stargazer, "stargazer", "atlas", &multi).await;
    call_tool(
        &app,
        stargazer,
        None,
        "publish_skill",
        json!({
            "package": "stargazer/atlas",
            "body": "---\nname: atlas\ndescription: Star atlas updated.\n---\nLook up."
        }),
        Some(409),
    )
    .await;

    // Guard: non-person directly calling tools::call gets 403.
    let worker_id = Identity {
        account: "app:worker".to_string(),
        is_machine: true,
        ..Default::default()
    };
    let worker_err = super::tools::call(&harness.state, &worker_id, "get_preferences", &json!({}))
        .await
        .expect_err("worker must fail");
    match worker_err {
        super::tools::ToolError::Problem(err) => assert_eq!(err.status, 403),
        super::tools::ToolError::InvalidArg(msg) => panic!("unexpected invalid arg: {msg}"),
    }

    harness.cleanup().await;
}
