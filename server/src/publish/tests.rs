use super::archive::{
    diff_files, inspect_archive, prepare_upload, read_zip_files, root_prefix, survey_zip,
    UploadData,
};
use super::model::{
    approval_text, is_internal_url, merge_tags, normalize_tags, trust_tier, DryRunFile,
    McpServerFacts, PublishInput, RemovedPackage, RepositoryPackage, RepositoryPublish, SemVer,
    ValidationError, Visibility, APPROVAL_APPROVED, APPROVAL_NOT_REQUIRED, APPROVAL_PENDING,
    APPROVAL_REJECTED, MAX_FILES,
};
use super::repo::render_markdown;
use super::routes;
use super::service::publish_package;
use crate::auth::Team;
use crate::Identity;
use agent_plugins_package::hash::sha256_hex;
use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request, StatusCode};
use axum::Extension;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Cursor, Write as _};
use tower::ServiceExt as _;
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

const STDIO: &str = r#"{ "type": "stdio", "command": "uvx", "args": ["db-mcp"] }"#;

fn make_mcp_package(ns: &str, pkg_id: &str, server: &str) -> Vec<u8> {
    let manifest = format!(
        r#"{{
  "version": 2,
  "source": {{ "id": "{ns}", "name": "{ns}", "description": "Test packages." }},
  "packages": [{{
    "id": "{pkg_id}",
    "components": [{{ "kind": "mcpServer", "id": "database", "path": "mcp/database.json" }}]
  }}]
}}"#
    );
    let mcp_json = format!(
        r#"{{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": {{ "database": {server} }} }}"#
    );
    make_zip(&[
        ("agent-plugins.json", manifest.as_bytes()),
        ("mcp/database.json", mcp_json.as_bytes()),
    ])
}

fn build_multipart(parts: &[(&str, Option<&str>, &[u8])]) -> (String, Vec<u8>) {
    let boundary = "----ap-publish-test-boundary";
    let mut body = Vec::new();
    for (name, filename, content) in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match filename {
            Some(fname) => {
                body.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{fname}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
                    )
                    .as_bytes(),
                );
            }
            None => {
                body.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
                );
            }
        }
        body.extend_from_slice(content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

// =========================================================================
// Pure unit tests (no database required)
// =========================================================================

#[test]
fn semver_parsing_and_next_patch() {
    assert_eq!(SemVer::try_parse("1.2.3"), Some(SemVer::new(1, 2, 3)));
    assert_eq!(SemVer::try_parse("0.0.0"), Some(SemVer::new(0, 0, 0)));
    assert_eq!(
        SemVer::try_parse(" 10.20.30 "),
        Some(SemVer::new(10, 20, 30))
    );
    assert!(SemVer::try_parse("01.0.0").is_none());
    assert!(SemVer::try_parse("1.0").is_none());
    assert!(SemVer::try_parse("1.0.0-beta.1").is_none());

    let pre = SemVer::parse_problem("1.0.0-alpha.1").expect_err("prerelease");
    assert_eq!(pre.status, 422);
    assert!(pre.title.contains("pre-release"));

    let bad = SemVer::parse_problem("v1.0.0").expect_err("bad version");
    assert_eq!(bad.status, 422);
    assert!(bad.title.contains("major.minor.patch"));

    assert_eq!(
        SemVer::next_patch_from(std::iter::empty()),
        SemVer::new(1, 0, 0)
    );
    assert_eq!(
        SemVer::next_patch_from(["1.0.0", "1.2.3", "1.1.9"]),
        SemVer::new(1, 2, 4)
    );
}

#[test]
fn tags_normalization_merging_and_limits() {
    let tags = normalize_tags(&[
        " Greeting ".to_string(),
        "demo".to_string(),
        "GREETING".to_string(),
        "".to_string(),
    ])
    .expect("valid tags");
    assert_eq!(tags, vec!["greeting", "demo"]);

    for bad in ["bad tag", "--x", "x-", "-x", &"a".repeat(33)] {
        let err = normalize_tags(&[bad.to_string()]).expect_err(bad);
        assert_eq!(err.status, 422);
    }

    let eleven: Vec<String> = (0..11).map(|i| format!("tag-{i}")).collect();
    assert_eq!(normalize_tags(&eleven).expect_err("too many").status, 422);

    let merged = merge_tags(
        &["first".to_string()],
        &[
            "Data Ops".to_string(),
            "first".to_string(),
            "invalid!!".to_string(),
            "second".to_string(),
        ],
    );
    assert_eq!(merged, vec!["first", "data-ops", "second"]);
}

#[test]
fn trust_tiers_approval_text_and_launch_spec() {
    assert_eq!(approval_text(APPROVAL_NOT_REQUIRED), "not-required");
    assert_eq!(approval_text(APPROVAL_PENDING), "pending");
    assert_eq!(approval_text(APPROVAL_APPROVED), "approved");
    assert_eq!(approval_text(APPROVAL_REJECTED), "rejected");

    let domains = vec![
        "*.contoso.internal".to_string(),
        "mcp.example.internal".to_string(),
    ];
    assert!(is_internal_url(
        Some("https://wiki.contoso.internal/mcp"),
        &domains
    ));
    assert!(is_internal_url(
        Some("https://MCP.EXAMPLE.INTERNAL/api"),
        &domains
    ));
    assert!(!is_internal_url(
        Some("http://wiki.contoso.internal/mcp"),
        &domains
    ));
    assert!(!is_internal_url(
        Some("https://contoso.internal/mcp"),
        &domains
    ));
    assert!(!is_internal_url(
        Some("https://evil.example.com/mcp"),
        &domains
    ));

    let make_srv = |name: &str, transport: &str, url: Option<&str>| McpServerFacts {
        server: agent_plugins_package::wire::McpServerFacts {
            name: name.to_string(),
            transport: transport.to_string(),
            url: url.map(str::to_string),
            headers: [("Authorization".to_string(), "Bearer ${TOK}".to_string())].into(),
            env: vec![agent_plugins_package::wire::EnvFact {
                name: "TOK".to_string(),
                required: true,
                ..Default::default()
            }],
            path: Some("mcp/s.json".to_string()),
        },
        ..Default::default()
    };

    let internal = make_srv(
        "a",
        "streamable-http",
        Some("https://wiki.contoso.internal/mcp"),
    );
    let external = make_srv("b", "streamable-http", Some("https://ext.example.com/mcp"));
    let local = make_srv("c", "stdio", None);

    assert_eq!(trust_tier::<McpServerFacts>(&[], &domains), None);
    assert_eq!(
        trust_tier(std::slice::from_ref(&internal), &domains).as_deref(),
        Some("internal-remote")
    );
    assert_eq!(
        trust_tier(&[internal.clone(), external.clone()], &domains).as_deref(),
        Some("external-remote")
    );
    assert_eq!(
        trust_tier(&[internal.clone(), local], &domains).as_deref(),
        Some("local")
    );

    // Launch spec is order-independent and changes when URL changes.
    assert_eq!(
        McpServerFacts::launch_spec(&[internal.clone(), external.clone()]),
        McpServerFacts::launch_spec(&[external.clone(), internal.clone()])
    );
    let mut changed = internal.clone();
    changed.server.url = Some("https://wiki2.contoso.internal/mcp".to_string());
    assert_ne!(
        McpServerFacts::launch_spec(&[internal]),
        McpServerFacts::launch_spec(&[changed])
    );
}

#[test]
fn archive_safety_checks_and_root_prefix() {
    assert_eq!(
        root_prefix(&[
            "wrap/skills/a/SKILL.md".to_string(),
            "wrap/agent-plugins.json".to_string()
        ]),
        "wrap/"
    );
    assert_eq!(
        root_prefix(&[
            "agent-plugins.json".to_string(),
            "skills/a/SKILL.md".to_string()
        ]),
        ""
    );

    // Non-zip
    assert_eq!(survey_zip(b"not a zip").expect_err("not zip").status, 422);

    // Backslashes, absolute paths, parent traversal, case collision, file-vs-dir collision
    for bad_name in [
        "skills\\a.md",
        "/etc/passwd",
        "C:/secret.txt",
        "../escape.txt",
        "skills/../escape.txt",
        "./skill.md",
    ] {
        let zip = make_zip(&[(bad_name, b"x")]);
        assert_eq!(
            survey_zip(&zip).expect_err(bad_name).status,
            422,
            "should reject {bad_name}"
        );
    }

    let dup_case = make_zip(&[("skills/A.md", b"1"), ("skills/a.md", b"2")]);
    assert_eq!(
        survey_zip(&dup_case).expect_err("case collision").status,
        422
    );

    let file_dir = make_zip(&[("skills", b"file"), ("skills/a.md", b"nested")]);
    assert_eq!(survey_zip(&file_dir).expect_err("file+dir").status, 422);

    // Symlink entry
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .add_symlink("link", "/etc/passwd", SimpleFileOptions::default())
        .unwrap();
    let sym_zip = writer.finish().unwrap().into_inner();
    assert_eq!(survey_zip(&sym_zip).expect_err("symlink").status, 422);

    // Oversized uncompressed zip bomb (> 50 MB of zeros compresses tiny!)
    let mut bomb_writer = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    bomb_writer.start_file("big.txt", opts).unwrap();
    let chunk = vec![b'0'; 1024 * 1024];
    for _ in 0..51 {
        bomb_writer.write_all(&chunk).unwrap();
    }
    let bomb_zip = bomb_writer.finish().unwrap().into_inner();
    assert!(bomb_zip.len() < 1024 * 1024, "bomb should compress small");
    assert_eq!(survey_zip(&bomb_zip).expect_err("zip bomb").status, 422);

    // Exceeds MAX_FILES
    let many_names: Vec<String> = (0..=MAX_FILES).map(|i| format!("f/{i}.txt")).collect();
    let many_refs: Vec<(&str, &[u8])> =
        many_names.iter().map(|s| (s.as_str(), &b"x"[..])).collect();
    let too_many = make_zip(&many_refs);
    assert_eq!(
        survey_zip(&too_many).expect_err("too many files").status,
        422
    );
}

#[tokio::test]
async fn prepare_upload_and_inspect_validation_rules() {
    // 1. Archive with manifest passes through byte-for-byte.
    let raw = make_skill_package("alice", "greet", "Says hello.", None);
    let prepared = prepare_upload(UploadData {
        namespace: "alice".to_string(),
        package_id: "greet".to_string(),
        files: Vec::new(),
        archive: Some(raw.clone()),
        name: None,
        description: None,
    })
    .await
    .expect("pass-through");
    assert_eq!(prepared, raw);

    let checked = inspect_archive("alice", "greet", prepared)
        .await
        .expect("valid archive");
    assert_eq!(checked.package.package_id, "greet");
    assert_eq!(checked.package.skills.len(), 1);
    assert!(!checked.package.skills[0].has_scripts);

    // 2. Bare skill uploaded via files + paths strips shared folder prefix and wraps manifest.
    let staged = prepare_upload(UploadData {
        namespace: "alice".to_string(),
        package_id: "notes".to_string(),
        files: vec![(
            "my-notes/SKILL.md".to_string(),
            b"---\nname: notes\ndescription: Takes meeting notes.\n---\nBody\n".to_vec(),
        )],
        archive: None,
        name: None,
        description: None,
    })
    .await
    .expect("stage bare skill");
    let checked = inspect_archive("alice", "notes", staged)
        .await
        .expect("valid staged skill");
    assert_eq!(checked.package.package_id, "notes");

    // 3. Stdio MCP server is refused with 422.
    let stdio = make_mcp_package("alice", "localdb", STDIO);
    let err = inspect_archive("alice", "localdb", stdio)
        .await
        .expect_err("stdio refused")
        .into_error();
    assert_eq!(err.status, 422);

    // 4. Compiled binary (.exe) is refused with 422.
    let binary = make_skill_package("alice", "binpkg", "Has binary.", Some(("helper.exe", "MZ")));
    let err = inspect_archive("alice", "binpkg", binary)
        .await
        .expect_err("exe refused")
        .into_error();
    assert_eq!(err.status, 422);

    // 5. Wrong namespace in manifest is refused with 422.
    let wrong_ns = make_skill_package("bob", "greet", "Wrong ns.", None);
    let err = inspect_archive("alice", "greet", wrong_ns)
        .await
        .expect_err("wrong ns")
        .into_error();
    assert_eq!(err.status, 422);
    assert!(err.title.contains("source.id bob"));
}

#[test]
fn markdown_rendering_and_diff_files_parity() {
    let mut live = BTreeMap::new();
    live.insert("a.md".to_string(), b"same".to_vec());
    live.insert("b.md".to_string(), b"old".to_vec());
    live.insert("c.md".to_string(), b"gone".to_vec());

    let mut proposed = BTreeMap::new();
    proposed.insert("a.md".to_string(), b"same".to_vec());
    proposed.insert("b.md".to_string(), b"new".to_vec());
    proposed.insert("d.md".to_string(), b"added".to_vec());

    assert_eq!(
        diff_files(&proposed, &live),
        vec![
            DryRunFile {
                path: "a.md".to_string(),
                status: "same".to_string()
            },
            DryRunFile {
                path: "b.md".to_string(),
                status: "changed".to_string()
            },
            DryRunFile {
                path: "c.md".to_string(),
                status: "removed".to_string()
            },
            DryRunFile {
                path: "d.md".to_string(),
                status: "new".to_string()
            },
        ]
    );

    let report = RepositoryPublish {
        namespace: "repo".to_string(),
        dry_run: false,
        plan_id: None,
        expires_at: None,
        source_root: None,
        provenance_mode: None,
        packages: vec![
            RepositoryPackage {
                package_id: Some("notes".to_string()),
                path: "skills/notes".to_string(),
                action: "unchanged".to_string(),
                version: Some("1.0.0".to_string()),
                live_version: Some("1.0.0".to_string()),
                listing_revision: None,
                content_digest: None,
                listing_digest: None,
                tags: Vec::new(),
                errors: Vec::new(),
                files: Vec::new(),
                warnings: Vec::new(),
            },
            RepositoryPackage {
                package_id: Some("review".to_string()),
                path: "skills/review".to_string(),
                action: "published".to_string(),
                version: Some("1.0.1".to_string()),
                live_version: Some("1.0.0".to_string()),
                listing_revision: None,
                content_digest: None,
                listing_digest: None,
                tags: Vec::new(),
                errors: Vec::new(),
                files: vec![DryRunFile {
                    path: "skills/review/checklist.md".to_string(),
                    status: "changed".to_string(),
                }],
                warnings: Vec::new(),
            },
        ],
        removed: vec![RemovedPackage {
            package_id: "old".to_string(),
            action: "reported".to_string(),
        }],
        failed: false,
    };
    let md = render_markdown(&report, "https://marketplace.test/");
    assert!(md.starts_with("### repo: published 1, 1 unchanged\n"));
    assert!(md.contains("[review](https://marketplace.test/p/repo/review)"));
    assert!(md.contains("1.0.0 \u{2192} 1.0.1"));
    assert!(md.contains("changed `skills/review/checklist.md`"));
    assert!(md.contains("No longer in the repository (publish with prune to archive them): old."));

    let failed_report = RepositoryPublish {
        namespace: "repo".to_string(),
        dry_run: false,
        plan_id: None,
        expires_at: None,
        source_root: None,
        provenance_mode: None,
        packages: vec![RepositoryPackage {
            package_id: None,
            path: "skills/broken".to_string(),
            action: "failed".to_string(),
            version: None,
            live_version: None,
            listing_revision: None,
            content_digest: None,
            listing_digest: None,
            tags: Vec::new(),
            errors: vec![ValidationError::new("SKILL.md", "missing header")],
            files: Vec::new(),
            warnings: Vec::new(),
        }],
        removed: Vec::new(),
        failed: true,
    };
    let failed_md = render_markdown(&failed_report, "https://marketplace.test");
    assert!(failed_md.starts_with("### repo: 1 of 1 failed, so nothing was published\n"));
    assert!(failed_md.contains("- `SKILL.md`: missing header"));
}

// =========================================================================
// PostgreSQL + Local Store + Axum Router parity tests
// =========================================================================

use crate::test_support::TestHarness;

impl TestHarness {
    async fn seed_person(&self, account: &str, ns: &str, is_admin: bool) -> Identity {
        let key = crate::auth::canonical(account);
        let user_id: i32 = sqlx::query_scalar(
            r#"INSERT INTO "Users" ("Key", "Account", "DisplayName", "Namespace", "CreatedAt", "LastSeenAt")
               VALUES ($1, $2, $3, $4, now(), now())
               RETURNING "Id""#,
        )
        .bind(&key)
        .bind(account)
        .bind(ns)
        .bind(ns)
        .fetch_one(&self.state.db)
        .await
        .expect("insert user");

        sqlx::query(
            r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "FirstSeenAt", "LastPublishedAt", "Kind", "OwnerUserId")
               VALUES ($1, $2, now(), now(), 'Personal', $3)"#,
        )
        .bind(ns)
        .bind(ns)
        .bind(user_id)
        .execute(&self.state.db)
        .await
        .expect("insert personal publisher");

        Identity {
            account: account.to_string(),
            namespace: ns.to_string(),
            display_name: ns.to_string(),
            department: None,
            title: None,
            user_id: Some(user_id),
            is_admin,
            is_blocked: false,
            is_machine: false,
            namespaces: vec![ns.to_string()],
            teams: Vec::new(),
            groups: Vec::new(),
            token: None,
        }
    }

    async fn seed_team(&self, ns: &str, owner: &mut Identity, publisher: Option<&mut Identity>) {
        sqlx::query(
            r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "FirstSeenAt", "LastPublishedAt", "Kind")
               VALUES ($1, $2, now(), now(), 'Team')"#,
        )
        .bind(ns)
        .bind(format!("{ns} Team"))
        .execute(&self.state.db)
        .await
        .expect("insert team");

        sqlx::query(
            r#"INSERT INTO "TeamMembers" ("Namespace", "JoinedAt", "UserId", "Role")
               VALUES ($1, now(), $2, 'Owner')"#,
        )
        .bind(ns)
        .bind(owner.user_id.unwrap())
        .execute(&self.state.db)
        .await
        .expect("insert owner member");
        owner.namespaces.push(ns.to_string());
        owner.teams.push(Team {
            namespace: ns.to_string(),
            display_name: format!("{ns} Team"),
            role: "Owner".to_string(),
            owner: true,
        });

        if let Some(pub_user) = publisher {
            sqlx::query(
                r#"INSERT INTO "TeamMembers" ("Namespace", "JoinedAt", "UserId", "Role")
                   VALUES ($1, now(), $2, 'Publisher')"#,
            )
            .bind(ns)
            .bind(pub_user.user_id.unwrap())
            .execute(&self.state.db)
            .await
            .expect("insert publisher member");
            pub_user.namespaces.push(ns.to_string());
            pub_user.teams.push(Team {
                namespace: ns.to_string(),
                display_name: format!("{ns} Team"),
                role: "Publisher".to_string(),
                owner: false,
            });
        }
    }

    async fn send(
        &self,
        user: &Identity,
        req: Request<Body>,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let app = routes()
            .layer(Extension(user.clone()))
            .with_state(self.state.clone());
        let resp = app.oneshot(req).await.expect("oneshot response");
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = to_bytes(resp.into_body(), 10 * 1024 * 1024)
            .await
            .expect("read body")
            .to_vec();
        (status, headers, bytes)
    }

    async fn post_publish(
        &self,
        user: &Identity,
        ns: &str,
        pkg_id: &str,
        parts: &[(&str, Option<&str>, &[u8])],
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        let (ct, body) = build_multipart(parts);
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/packages/{ns}/{pkg_id}/versions"))
            .header(header::CONTENT_TYPE, ct)
            .body(Body::from(body))
            .unwrap();
        let (status, headers, bytes) = self.send(user, req).await;
        let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, headers, json)
    }
}

#[tokio::test]
async fn pg_publish_version_idempotency_dry_run_and_validation() {
    let Some(h) = TestHarness::setup().await else {
        eprintln!("skipping pg test: TEST_DATABASE_URL not set");
        return;
    };
    let alice = h.seed_person(r"TEST\pubone", "pubone", false).await;
    let mallory = h.seed_person(r"TEST\mallory", "mallory", false).await;
    let mut curator = h.seed_person(r"TEST\curator", "curator", false).await;
    curator.namespaces.push("official".to_string());

    // 1. Unauthorized publish -> 403 even before multipart parsing.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/packages/pubone/greet/versions")
        .body(Body::empty())
        .unwrap();
    let (status, _, _) = h.send(&mallory, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 2. Non-multipart Content-Type -> 415.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/packages/pubone/greet/versions")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (status, _, _) = h.send(&alice, req).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // 3. Publish 1.0.0 with tags, changelog, visibility=private.
    let v1 = make_skill_package("pubone", "greet", "Says hello.", None);
    let expected_digest = sha256_hex(&v1);
    let (status, headers, body) = h
        .post_publish(
            &alice,
            "pubone",
            "greet",
            &[
                ("archive", Some("pkg.zip"), &v1),
                ("tags", None, b"Greeting, demo"),
                ("changelog", None, b"Initial release"),
                ("visibility", None, b"private"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        headers.get(header::LOCATION).and_then(|v| v.to_str().ok()),
        Some("/api/v2/packages/pubone/greet")
    );
    assert_eq!(body["id"], "pubone/greet");
    assert_eq!(body["version"], "1.0.0");
    assert_eq!(body["archiveDigest"], expected_digest);
    assert_eq!(body["approval"], "not-required");
    assert_eq!(body["tags"], json!(["greeting", "demo"]));

    // Verify digest-specific storage path, SkillsJson fingerprint, AccessRule Private, AuditEvent.
    let (storage_path, skills_json, readme): (String, Option<sqlx::types::Json<Value>>, Option<String>) =
        sqlx::query_as(
            r#"SELECT v."StoragePath", v."SkillsJson", v."Readme"
               FROM "PackageVersions" v
               JOIN "Packages" p ON p."Id" = v."PackageId"
               WHERE p."Namespace" = 'pubone' AND p."PackageId" = 'greet' AND v."Version" = '1.0.0'"#,
        )
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert!(
        storage_path == "pubone/greet/1.0.0.zip",
        "storage_path={storage_path}"
    );
    assert_eq!(h.state.store.get(&storage_path).await.unwrap(), v1);
    assert_eq!(skills_json.unwrap().0[0]["name"], "greet");
    assert!(readme.unwrap().contains("Reply with a friendly greeting."));

    let vis: String = sqlx::query_scalar(
        r#"SELECT "Visibility" FROM "AccessRules" WHERE "Target" = 'pubone/greet'"#,
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    assert_eq!(vis, "Private");

    // 4. Idempotent retry with identical archive -> 200 OK.
    let (status, headers, retry_body) = h
        .post_publish(
            &alice,
            "pubone",
            "greet",
            &[
                ("archive", Some("pkg.zip"), &v1),
                ("version", None, b"1.0.0"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{retry_body}");
    assert_eq!(retry_body["version"], "1.0.0");

    assert!(!headers.contains_key(header::LOCATION));
    assert_eq!(retry_body["archiveDigest"], expected_digest);

    // A preview of a reused version conflicts even when the bytes are identical.
    let (status, _, preview) = h
        .post_publish(
            &alice,
            "pubone",
            "greet",
            &[
                ("archive", Some("pkg.zip"), &v1),
                ("version", None, b"1.0.0"),
                ("dryRun", None, b"true"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{preview}");
    assert_eq!(preview["suggestedVersion"], "1.0.1");

    // 5. Conflicting bytes for 1.0.0 -> 409 with suggestedVersion 1.0.1.
    let v2 = make_skill_package(
        "pubone",
        "greet",
        "Says hello politely.",
        Some(("extra.md", "hi")),
    );
    let (status, _, conflict) = h
        .post_publish(
            &alice,
            "pubone",
            "greet",
            &[
                ("archive", Some("pkg.zip"), &v2),
                ("version", None, b"1.0.0"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["suggestedVersion"], "1.0.1");

    // 6. Dry run compares files and stores nothing.
    let (status, _, dry) = h
        .post_publish(
            &alice,
            "pubone",
            "greet",
            &[("archive", Some("pkg.zip"), &v2), ("dryRun", None, b"true")],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{dry}");
    assert_eq!(dry["version"], "1.0.1");
    let files = dry["files"].as_array().unwrap();
    assert!(files
        .iter()
        .any(|f| f["path"] == "skills/greet/extra.md" && f["status"] == "new"));
    let version_count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "PackageVersions""#)
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert_eq!(version_count, 1);

    assert!(h.state.store.get("pubone/greet/1.0.1.zip").await.is_err());
    assert_eq!(publish_events(&h).await, 1);

    // 7. Auto next patch -> 1.0.1, then lower version 0.9.0 -> 409.
    let (status, _, body2) = h
        .post_publish(
            &alice,
            "pubone",
            "greet",
            &[("archive", Some("pkg.zip"), &v2)],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body2}");
    assert_eq!(body2["version"], "1.0.1");

    let (status, _, lower) = h
        .post_publish(
            &alice,
            "pubone",
            "greet",
            &[
                ("archive", Some("pkg.zip"), &v2),
                ("version", None, b"0.9.0"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{lower}");
    assert_eq!(lower["suggestedVersion"], "1.0.2");

    // 8. Official namespace claims its Publisher row automatically on first publish.
    let official_zip = make_skill_package("official", "tips", "Onboarding tips.", None);
    let (status, _, off_body) = h
        .post_publish(
            &curator,
            "official",
            "tips",
            &[("archive", Some("pkg.zip"), &official_zip)],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{off_body}");
    assert_eq!(off_body["id"], "official/tips");

    // 9. Browser upload via files + paths (and mismatched files/paths -> 422).
    let (status, _, _) = h
        .post_publish(
            &alice,
            "pubone",
            "browser-skill",
            &[
                (
                    "files",
                    Some("SKILL.md"),
                    b"---\nname: browser-skill\ndescription: Uploaded from browser.\n---\nHi.\n",
                ),
                ("paths", None, b"folder/SKILL.md"),
                ("paths", None, b"folder/extra.md"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, _, browser_body) = h
        .post_publish(
            &alice,
            "pubone",
            "browser-skill",
            &[
                (
                    "files",
                    Some("SKILL.md"),
                    b"---\nname: browser-skill\ndescription: Uploaded from browser.\n---\nHi.\n",
                ),
                ("paths", None, b"folder/SKILL.md"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{browser_body}");
    assert_eq!(browser_body["id"], "pubone/browser-skill");
    assert_eq!(browser_body["version"], "1.0.0");

    // 10. Pre-existing identical blob in store is adopted on retry; tampered blob at same path -> 409.
    let adopt_zip = make_skill_package("pubone", "adopted", "Adopted blob.", None);
    let adopt_path = "pubone/adopted/1.0.0.zip".to_owned();
    h.state
        .store
        .put(&adopt_path, adopt_zip.clone())
        .await
        .expect("pre-seed identical blob");
    let (status, _, adopted_body) = h
        .post_publish(
            &alice,
            "pubone",
            "adopted",
            &[("archive", Some("pkg.zip"), &adopt_zip)],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{adopted_body}");

    let tampered_zip = make_skill_package("pubone", "tampered", "Tampered blob.", None);
    let tampered_path = "pubone/tampered/1.0.0.zip".to_owned();
    h.state
        .store
        .put(&tampered_path, b"corrupted bytes".to_vec())
        .await
        .expect("pre-seed corrupted blob");
    let (status, _, _) = h
        .post_publish(
            &alice,
            "pubone",
            "tampered",
            &[("archive", Some("pkg.zip"), &tampered_zip)],
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    h.cleanup().await;
}

#[tokio::test]
async fn pg_mcp_review_queue_carry_forward_and_admin_decisions() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let owner = h.seed_person(r"TEST\mcpdev", "mcpdev", false).await;
    let admin = h.seed_person(r"TEST\admin", "admin", true).await;

    // External remote MCP server -> pending, waiting for public review.
    let v1 = make_skill_and_mcp_package(
        "mcpdev",
        "dbtool",
        "Queries DB.",
        "https://db.contoso.example/mcp",
    );
    let (status, _, body) = h
        .post_publish(
            &owner,
            "mcpdev",
            "dbtool",
            &[("archive", Some("pkg.zip"), &v1)],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["approval"], "pending");
    assert_eq!(body["trustTier"], "external-remote");
    assert!(!body["warnings"].as_array().unwrap().is_empty());

    sqlx::query(
        r#"INSERT INTO "Heartbeats" ("OccurredAt", "ClientVersion", "OsBuild", "Agents", "Installed",
            "ChecksJson", "ReceivedAt", "Device", "InstalledVersionsJson", "UserId")
           VALUES (now(), '2.0.0', 'win', '{}', ARRAY['mcpdev/dbtool'], '{}', now(), 'pc1', '{}', $1),
                  (now() - interval '45 days', '2.0.0', 'win', '{}', ARRAY['mcpdev/dbtool'], '{}', now(), 'pc2', '{}', $2)"#,
    )
    .bind(owner.user_id)
    .bind(admin.user_id)
    .execute(&h.state.db).await.unwrap();

    // Admin sees it in GET /admin/reviews; non-admin gets 403.
    let req = Request::builder()
        .uri("/admin/reviews")
        .body(Body::empty())
        .unwrap();
    let (status, _, _) = h.send(&owner, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let req = Request::builder()
        .uri("/admin/reviews")
        .body(Body::empty())
        .unwrap();
    let (status, _, bytes) = h.send(&admin, req).await;
    assert_eq!(status, StatusCode::OK);
    let reviews: Value = serde_json::from_slice(&bytes).unwrap();
    let review = reviews.as_array().unwrap().first().expect("one review");
    assert_eq!(review["id"], "mcpdev/dbtool");
    assert_eq!(review["version"], "1.0.0");
    assert_eq!(review["audience"], "Everyone");
    assert_eq!(review["installedBase"], 1);
    assert_eq!(review["mcpServers"][0]["transport"], "streamable-http");

    // Reject without note -> 422.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/admin/reviews/mcpdev/dbtool")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"decision":"reject","version":"1.0.0"}"#))
        .unwrap();
    let (status, _, _) = h.send(&admin, req).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Approve 1.0.0 -> 204 + notification to owner.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/admin/reviews/mcpdev/dbtool")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"decision":"approve","version":"1.0.0"}"#))
        .unwrap();
    let (status, _, _) = h.send(&admin, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Same launch spec carries approval forward to 1.0.1.
    let v2 = make_skill_and_mcp_package(
        "mcpdev",
        "dbtool",
        "Queries DB faster.",
        "https://db.contoso.example/mcp",
    );
    let (status, _, body2) = h
        .post_publish(
            &owner,
            "mcpdev",
            "dbtool",
            &[("archive", Some("pkg.zip"), &v2)],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body2["approval"], "approved");

    // Changed URL requires review again -> pending, warning mentions 1.0.1.
    let v3 = make_skill_and_mcp_package(
        "mcpdev",
        "dbtool",
        "Queries DB v2.",
        "https://db-v2.contoso.example/mcp",
    );
    let (status, _, body3) = h
        .post_publish(
            &owner,
            "mcpdev",
            "dbtool",
            &[("archive", Some("pkg.zip"), &v3)],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body3["approval"], "pending");
    assert!(body3["warnings"][0].as_str().unwrap().contains("1.0.1"));

    // The approved address with a new header asks for someone's token: that is a new decision too.
    let asks_for_a_token = make_mcp_package(
        "mcpdev",
        "dbtool",
        r#"{"type":"streamable-http","url":"https://db.contoso.example/mcp","headers":{"X-Github":"${GITHUB_TOKEN}"}}"#,
    );
    let (status, _, preview) = h
        .post_publish(
            &owner,
            "mcpdev",
            "dbtool",
            &[
                ("archive", Some("pkg.zip"), &asks_for_a_token),
                ("dryRun", None, b"true"),
            ],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["approval"], "pending");

    // Reject 1.0.2 with note -> 204 + notification contains note.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/admin/reviews/mcpdev/dbtool")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"decision":"reject","version":"1.0.2","note":"Pin endpoint."}"#,
        ))
        .unwrap();
    let (status, _, _) = h.send(&admin, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let decisions: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT "Action", "Detail" FROM "AuditEvents"
           WHERE "Target" = 'mcpdev/dbtool' AND "Action" LIKE 'review.%'
           ORDER BY "Action""#,
    )
    .fetch_all(&h.state.db)
    .await
    .unwrap();
    assert_eq!(
        decisions,
        [
            ("review.approve".into(), "1.0.0".into()),
            ("review.reject".into(), "1.0.2: Pin endpoint.".into())
        ]
    );

    // Internal remote MCP auto-approves.
    let internal = make_skill_and_mcp_package(
        "mcpdev",
        "wiki",
        "Internal wiki.",
        "https://wiki.contoso.internal/mcp",
    );
    let (status, _, int_body) = h
        .post_publish(
            &owner,
            "mcpdev",
            "wiki",
            &[("archive", Some("pkg.zip"), &internal)],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(int_body["approval"], "approved");
    assert_eq!(int_body["trustTier"], "internal-remote");

    h.cleanup().await;
}

#[tokio::test]
async fn pg_yank_revoke_deprecate_purge_and_delete() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let mut owner = h.seed_person(r"TEST\life-owner", "life-owner", false).await;
    let mut publisher = h.seed_person(r"TEST\life-pub", "life-pub", false).await;
    let admin = h.seed_person(r"TEST\admin", "admin", true).await;
    h.seed_team("lifeteam", &mut owner, Some(&mut publisher))
        .await;

    let v1 = make_skill_package("lifeteam", "tool", "First description.", None);
    let v2 = make_skill_package("lifeteam", "tool", "Second description.", None);
    assert_eq!(
        h.post_publish(
            &publisher,
            "lifeteam",
            "tool",
            &[("archive", Some("a.zip"), &v1)]
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        h.post_publish(
            &publisher,
            "lifeteam",
            "tool",
            &[("archive", Some("b.zip"), &v2)]
        )
        .await
        .0,
        StatusCode::CREATED
    );

    // Yank 1.0.1 -> listing falls back to 1.0.0 description.
    let req = Request::builder()
        .method(Method::PUT)
        .uri("/packages/lifeteam/tool/versions/1.0.1/yank")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&publisher, req).await.0, StatusCode::NO_CONTENT);
    let desc: String = sqlx::query_scalar(
        r#"SELECT "Description" FROM "Packages" WHERE "Namespace" = 'lifeteam' AND "PackageId" = 'tool'"#,
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    assert_eq!(desc, "First description.");

    // Unyank 1.0.1 -> restores second description.
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/packages/lifeteam/tool/versions/1.0.1/yank")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&publisher, req).await.0, StatusCode::NO_CONTENT);

    // Deprecate with bad replacedBy -> 422; valid -> 204; undeprecate -> 204.
    let req = Request::builder()
        .method(Method::PUT)
        .uri("/packages/lifeteam/tool/deprecation")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"replacedBy":"not-canonical"}"#))
        .unwrap();
    assert_eq!(
        h.send(&publisher, req).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let req = Request::builder()
        .method(Method::PUT)
        .uri("/packages/lifeteam/tool/deprecation")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"replacedBy":"lifeteam/other","message":"Use other"}"#,
        ))
        .unwrap();
    assert_eq!(h.send(&publisher, req).await.0, StatusCode::NO_CONTENT);

    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/packages/lifeteam/tool/deprecation")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&publisher, req).await.0, StatusCode::NO_CONTENT);

    // Non-owner team publisher cannot revoke (403); admin revoke sets RevokedByAdmin and notifies team owners/publishers.
    let req = Request::builder()
        .method(Method::PUT)
        .uri("/packages/lifeteam/tool/revoke")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&publisher, req).await.0, StatusCode::FORBIDDEN);

    let req = Request::builder()
        .method(Method::PUT)
        .uri("/packages/lifeteam/tool/revoke")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&admin, req).await.0, StatusCode::NO_CONTENT);

    // Owner cannot unrevoke or delete an admin-revoked package.
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/packages/lifeteam/tool/revoke")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&owner, req).await.0, StatusCode::FORBIDDEN);

    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/packages/lifeteam/tool")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&owner, req).await.0, StatusCode::FORBIDDEN);

    // Admin unrevokes, then purges 1.0.1 -> blob removed, unyank returns 409.
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/packages/lifeteam/tool/revoke")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&admin, req).await.0, StatusCode::NO_CONTENT);

    let v2_path: String = sqlx::query_scalar(
        r#"SELECT v."StoragePath" FROM "PackageVersions" v
           JOIN "Packages" p ON p."Id" = v."PackageId"
           WHERE p."Namespace" = 'lifeteam' AND p."PackageId" = 'tool' AND v."Version" = '1.0.1'"#,
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/admin/packages/lifeteam/tool/versions/1.0.1")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&admin, req).await.0, StatusCode::NO_CONTENT);
    assert_eq!(
        h.state
            .store
            .get(&v2_path)
            .await
            .expect_err("purged")
            .status,
        404
    );

    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/packages/lifeteam/tool/versions/1.0.1/yank")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&owner, req).await.0, StatusCode::CONFLICT);

    // Non-admin cannot delete a package with an install event (409); admin can.
    sqlx::query(
        r#"INSERT INTO "Events" ("Kind", "OccurredAt", "ClientVersion", "PackageId", "Agents", "ReceivedAt", "UserId")
           VALUES ('install', now(), '2.0.0', 'lifeteam/tool', ARRAY[]::text[], now(), $1)"#,
    )
    .bind(publisher.user_id.unwrap())
    .execute(&h.state.db)
    .await
    .unwrap();
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/packages/lifeteam/tool")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&owner, req).await.0, StatusCode::CONFLICT);

    // Add a bundle whose sole member is lifeteam/tool; admin deleting the package removes the bundle too.
    sqlx::query(
        r#"INSERT INTO "Bundles" ("Namespace", "BundleId", "Name", "Description", "Members", "UpdatedBy", "CreatedAt", "UpdatedAt", "GrantTeamItems")
           VALUES ('lifeteam', 'only', 'Only', '', ARRAY['lifeteam/tool'], $1, now(), now(), false)"#,
    )
    .bind(&owner.account)
    .execute(&h.state.db)
    .await
    .unwrap();

    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/packages/lifeteam/tool")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&admin, req).await.0, StatusCode::NO_CONTENT);

    let bundle_count: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM "Bundles" WHERE "Namespace" = 'lifeteam' AND "BundleId" = 'only'"#,
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    assert_eq!(bundle_count, 0);

    // Republishing a freed ID wipes stale Events from the deleted package.
    assert_eq!(
        h.post_publish(
            &owner,
            "lifeteam",
            "tool",
            &[("archive", Some("c.zip"), &v1)]
        )
        .await
        .0,
        StatusCode::CREATED
    );
    let stale_events: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Events" WHERE "PackageId" = 'lifeteam/tool'"#)
            .fetch_one(&h.state.db)
            .await
            .unwrap();
    assert_eq!(stale_events, 0);

    h.cleanup().await;
}

#[tokio::test]
async fn pg_repository_publish_markdown_prune_and_detach_git() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let mut owner = h.seed_person(r"TEST\repo-owner", "repo-owner", false).await;
    h.seed_team("repo", &mut owner, None).await;
    let pipeline = Identity {
        account: "github:contoso/skills".to_string(),
        namespace: String::new(),
        display_name: "github:contoso/skills".to_string(),
        department: None,
        title: None,
        user_id: None,
        is_admin: false,
        is_blocked: false,
        is_machine: true,
        namespaces: vec!["repo".to_string()],
        teams: Vec::new(),
        groups: Vec::new(),
        token: None,
    };

    let repo_zip_1 = make_zip(&[
        ("skills-main/README.md", b"# Repo\n"),
        (
            "skills-main/skills/review/SKILL.md",
            b"---\nname: review\ndescription: Reviews changes.\nmetadata:\n  tags: [checklist]\n---\nFollow checklist.\n",
        ),
        ("skills-main/skills/review/checklist.md", b"- Tests pass\n"),
        (
            "skills-main/skills/notes/SKILL.md",
            b"---\nname: notes\ndescription: Takes notes.\n---\nNotes.\n",
        ),
        (
            "skills-main/mcp/warehouse.json",
            br#"{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": { "warehouse": { "type": "streamable-http", "url": "https://warehouse.contoso.internal/mcp" } } }"#,
        ),
    ]);

    // 1. Dry run
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_zip_1),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/contoso/skills",
        ),
        ("sourceBranch", None, b"main"),
        (
            "sourceCommit",
            None,
            b"0123456789abcdef0123456789abcdef01234567",
        ),
        ("dryRun", None, b"true"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/repo/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (status, _, bytes) = h.send(&pipeline, req).await;
    assert_eq!(status, StatusCode::OK);
    let plan: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(plan["failed"], false);
    assert_eq!(plan["packages"].as_array().unwrap().len(), 3);
    assert!(plan["packages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p["action"] == "would-publish"));

    // 2. Real publish
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_zip_1),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/contoso/skills",
        ),
        ("sourceBranch", None, b"main"),
        (
            "sourceCommit",
            None,
            b"0123456789abcdef0123456789abcdef01234567",
        ),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/repo/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (status, _, bytes) = h.send(&pipeline, req).await;
    assert_eq!(status, StatusCode::OK);
    let rep: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(rep["packages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p["action"] == "published" && p["version"] == "1.0.0"));

    // 3. Hand publish against Git-managed package -> 409.
    let manual_zip = make_skill_package("repo", "review", "Manual edit.", None);
    let (status, _, _) = h
        .post_publish(
            &owner,
            "repo",
            "review",
            &[("archive", Some("a.zip"), &manual_zip)],
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 4. Rerun with review edited + notes removed -> Markdown response + reported; then prune -> archived.
    let repo_zip_2 = make_zip(&[
        (
            "skills-main/skills/review/SKILL.md",
            b"---\nname: review\ndescription: Reviews changes.\nmetadata:\n  tags: [checklist]\n---\nFollow checklist.\n",
        ),
        (
            "skills-main/skills/review/checklist.md",
            b"- Tests pass\n- Docs updated\n",
        ),
        (
            "skills-main/mcp/warehouse.json",
            br#"{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": { "warehouse": { "type": "streamable-http", "url": "https://warehouse.contoso.internal/mcp" } } }"#,
        ),
    ]);
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_zip_2),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/contoso/skills",
        ),
        ("sourceBranch", None, b"main"),
        (
            "sourceCommit",
            None,
            b"1111111111111111111111111111111111111111",
        ),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/repo/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .header(header::ACCEPT, "text/markdown")
        .body(Body::from(body))
        .unwrap();
    let (status, headers, bytes) = h.send(&pipeline, req).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/markdown"));
    let md = String::from_utf8(bytes).unwrap();
    assert!(md.starts_with("### repo: published 1, 1 unchanged"), "{md}");
    assert!(md.contains("1.0.0 \u{2192} 1.0.1"), "{md}");
    assert!(md.contains("notes"), "{md}");

    // Prune without an explicit manifest is refused (422).
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_zip_2),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/contoso/skills",
        ),
        ("prune", None, b"true"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/repo/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (status, _, _) = h.send(&pipeline, req).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Prune WITH an explicit manifest archives removed package.
    let repo_zip_2_manifest = make_zip(&[
        (
            "skills-main/agent-plugins.json",
            br#"{
                "version": 2,
                "source": { "id": "repo", "name": "Repo", "description": "Repo packages" },
                "packages": [
                    {
                        "id": "review",
                        "name": "review",
                        "description": "Reviews changes.",
                        "components": [{ "kind": "skill", "path": "skills/review" }]
                    },
                    {
                        "id": "warehouse",
                        "name": "warehouse",
                        "description": "Warehouse MCP",
                        "components": [{ "kind": "mcpServer", "path": "mcp/warehouse.json" }]
                    }
                ]
            }"#,
        ),
        (
            "skills-main/skills/review/SKILL.md",
            b"---\nname: review\ndescription: Reviews changes.\nmetadata:\n  tags: [checklist]\n---\nFollow checklist.\n",
        ),
        (
            "skills-main/skills/review/checklist.md",
            b"- Tests pass\n- Docs updated\n",
        ),
        (
            "skills-main/mcp/warehouse.json",
            br#"{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": { "warehouse": { "type": "streamable-http", "url": "https://warehouse.contoso.internal/mcp" } } }"#,
        ),
    ]);
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_zip_2_manifest),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/contoso/skills",
        ),
        ("prune", None, b"true"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/repo/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (status, _, bytes) = h.send(&pipeline, req).await;
    assert_eq!(status, StatusCode::OK);
    let pruned: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        pruned["removed"],
        json!([{"packageId":"notes","action":"archived"}])
    );

    // 5. Broken skill blocks entire repository (422, nothing published).
    let broken_zip = make_zip(&[
        ("skills-main/skills/broken/SKILL.md", b"# no frontmatter\n"),
        (
            "skills-main/skills/review/SKILL.md",
            b"---\nname: review\ndescription: Changed again.\n---\nNew body.\n",
        ),
    ]);
    let (ct, body) = build_multipart(&[("archive", Some("repo.zip"), &broken_zip)]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/repo/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (status, _, bytes) = h.send(&pipeline, req).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let broken_report: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(broken_report["failed"], true);
    assert!(broken_report["packages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p["action"] != "published"));

    // 6. Detach git lets owner publish manually again.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/packages/repo/review/detach-git")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&owner, req).await.0, StatusCode::NO_CONTENT);
    let (status, _, _) = h
        .post_publish(
            &owner,
            "repo",
            "review",
            &[("archive", Some("a.zip"), &manual_zip)],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    h.cleanup().await;
}

#[tokio::test]
async fn pg_concurrent_publish_race() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let alice = h.seed_person(r"TEST\garden", "garden", false).await;

    // Concurrent race with different bytes for version 1.0.0: one wins, one gets 409, winning blob intact!
    let race_a = make_skill_package("garden", "race", "Winner A.", None);
    let race_b = make_skill_package("garden", "race", "Winner B.", None);
    let input_a = PublishInput {
        namespace: "garden".to_string(),
        package_id: "race".to_string(),
        version: "1.0.0".to_string(),
        tags: Vec::new(),
        changelog: None,
        archive: race_a,
        visibility: Some(Visibility::Private),
        groups: Vec::new(),
        provenance: None,
        if_plan: None,
    };
    let input_b = PublishInput {
        namespace: "garden".to_string(),
        package_id: "race".to_string(),
        version: "1.0.0".to_string(),
        tags: Vec::new(),
        changelog: None,
        archive: race_b,
        visibility: Some(Visibility::Private),
        groups: Vec::new(),
        provenance: None,
        if_plan: None,
    };
    let (res_a, res_b) = tokio::join!(
        publish_package(&h.state, &alice, input_a, None),
        publish_package(&h.state, &alice, input_b, None),
    );
    let (winner, loser) = match (res_a, res_b) {
        (Ok(w), Err(l)) | (Err(l), Ok(w)) => (w, l.into_error()),
        other => panic!("expected one winner and one conflict, got {other:?}"),
    };
    assert!(winner.created);
    assert_eq!(loser.status, 409);

    let (stored_path, stored_digest): (String, String) = sqlx::query_as(
        r#"SELECT v."StoragePath", v."ArchiveDigest"
           FROM "PackageVersions" v
           JOIN "Packages" p ON p."Id" = v."PackageId"
           WHERE p."Namespace" = 'garden' AND p."PackageId" = 'race' AND v."Version" = '1.0.0'"#,
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    let blob = h
        .state
        .store
        .get(&stored_path)
        .await
        .expect("winning blob readable");
    assert_eq!(sha256_hex(&blob), stored_digest);
    assert!(read_zip_files(&blob)
        .unwrap()
        .contains_key("agent-plugins.json"));

    h.cleanup().await;
}

async fn publish_events(h: &TestHarness) -> i64 {
    sqlx::query_scalar(r#"SELECT count(*) FROM "AuditEvents" WHERE "Action" = 'publish'"#)
        .fetch_one(&h.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn pg_identical_publishers_adopt_an_existing_archive_once() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let user = h.seed_person(r"TEST\garden", "garden", false).await;
    let archive = make_skill_package("garden", "seed", "Seeds.", None);
    // Simulate an upload whose database transaction rolled back.
    let path = "garden/seed/1.0.0.zip";
    h.state.store.put(path, archive.clone()).await.unwrap();
    let parts = [
        ("archive", Some("pkg.zip"), archive.as_slice()),
        ("version", None, b"1.0.0".as_slice()),
    ];
    let publish = || h.post_publish(&user, "garden", "seed", &parts);
    let (a, b) = tokio::join!(publish(), publish());
    let mut statuses = [a.0, b.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CREATED]);
    assert_eq!(a.2["archiveDigest"], b.2["archiveDigest"]);
    assert_eq!(h.state.store.get(path).await.unwrap(), archive);
    assert_eq!(publish_events(&h).await, 1);
    h.cleanup().await;
}

#[tokio::test]
async fn pg_bound_plans_repo_bindings_adopt_collision_and_safe_detach() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let mut owner = h.seed_person(r"TEST\boundowner", "boundowner", false).await;
    let mut member = h
        .seed_person(r"TEST\boundmember", "boundmember", false)
        .await;
    h.seed_team("plat", &mut owner, Some(&mut member)).await;

    // 1. Register two disjoint repo bindings (skills-a, skills-b); overlapping root returns 409.
    let create_a = Request::builder()
        .method(Method::POST)
        .uri("/teams/plat/bindings")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({
                "repoUrl": "https://git.contoso.internal/plat/monorepo",
                "sourceRoot": "skills-a",
                "protectedRef": "main"
            })
            .to_string(),
        ))
        .unwrap();
    let (st, _, body) = h.send(&owner, create_a).await;
    assert_eq!(st, StatusCode::CREATED);
    let binding_a: Value = serde_json::from_slice(&body).unwrap();
    let binding_a_id = binding_a["id"].as_i64().unwrap() as i32;

    let create_b = Request::builder()
        .method(Method::POST)
        .uri("/teams/plat/bindings")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({
                "repoUrl": "https://git.contoso.internal/plat/monorepo",
                "sourceRoot": "skills-b",
                "protectedRef": "main"
            })
            .to_string(),
        ))
        .unwrap();
    assert_eq!(h.send(&owner, create_b).await.0, StatusCode::CREATED);

    let overlap = Request::builder()
        .method(Method::POST)
        .uri("/teams/plat/bindings")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({
                "repoUrl": "https://git.contoso.internal/plat/monorepo",
                "sourceRoot": "skills-a/sub",
                "protectedRef": "main"
            })
            .to_string(),
        ))
        .unwrap();
    assert_eq!(h.send(&owner, overlap).await.0, StatusCode::CONFLICT);

    // 2. Direct publish a package, then verify publish-repo refuses silent takeover until owner adopts!
    let direct_archive = make_skill_package("plat", "handoff", "Handoff helper.", None);
    let (st, _, _) = h
        .post_publish(
            &owner,
            "plat",
            "handoff",
            &[
                ("archive", Some("pkg.zip"), direct_archive.as_slice()),
                ("version", None, b"1.0.0".as_slice()),
                ("visibility", None, b"private".as_slice()),
            ],
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let pipeline_a = Identity {
        account: "token:ci-a".to_string(),
        display_name: "token:ci-a".to_string(),
        is_machine: true,
        namespaces: vec!["plat".to_string()],
        token: Some(crate::auth::Token {
            id: 501,
            name: "ci-a".to_string(),
            scope: "Publish".to_string(),
            namespace: "plat".to_string(),
            bundle: None,
            binding_id: Some(binding_a_id),
        }),
        ..Default::default()
    };

    let repo_a_zip = make_zip(&[
        (
            "skills/handoff/SKILL.md",
            b"---\nname: handoff\ndescription: Handoff helper from Git.\n---\nGit body.\n",
        ),
        (
            "skills/handoff/discovery.yaml",
            b"version: 1\nsummary: Handoff incidents across shifts.\ncategory: operations\ncapabilities:\n  - shift-handoff\nsystems:\n  - pager\naudience:\n  roles:\n    - sre\ndiscovery:\n  examples:\n    - Prepare shift handoff\n    - Summarize overnight issues\n    - List open P1 incidents for incoming on-call\n  negativeExamples:\n    - Reset password\n    - Approve vacation requests\n  prerequisites: []\ndependencies:\n  required: []\n  optional: []\nbehavior:\n  sideEffects:\n    - read\n",
        ),
    ]);
    // Token pinned to binding_a cannot publish under sourceRoot=skills-b -> 403!
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_a_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/monorepo",
        ),
        ("sourceRoot", None, b"skills-b"),
        ("sourceBranch", None, b"main"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    assert_eq!(h.send(&pipeline_a, req).await.0, StatusCode::FORBIDDEN);

    // Nor from another branch, or without saying which branch it is.
    for branch in [Some("feature"), None] {
        let mut parts: Vec<(&str, Option<&str>, &[u8])> = vec![
            ("archive", Some("repo.zip"), &repo_a_zip),
            (
                "sourceRepoUrl",
                None,
                b"https://git.contoso.internal/plat/monorepo",
            ),
            ("sourceRoot", None, b"skills-a"),
        ];
        if let Some(branch) = branch {
            parts.push(("sourceBranch", None, branch.as_bytes()));
        }
        let (ct, body) = build_multipart(&parts);
        let req = Request::builder()
            .method(Method::POST)
            .uri("/namespaces/plat/publish-repo")
            .header(header::CONTENT_TYPE, ct)
            .body(Body::from(body))
            .unwrap();
        assert_eq!(h.send(&pipeline_a, req).await.0, StatusCode::FORBIDDEN);
    }

    // And it cannot go around the repository with a direct publish.
    let direct = make_skill_package("plat", "rogue", "Not from the repository.", None);
    let (status, _, refused) = h
        .post_publish(
            &pipeline_a,
            "plat",
            "rogue",
            &[("archive", Some("pkg.zip"), &direct)],
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(refused["title"].as_str().unwrap().contains("publish-repo"));

    // Silent takeover of direct package is refused (422 report with failed package)!
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_a_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/monorepo",
        ),
        ("sourceRoot", None, b"skills-a"),
        ("sourceBranch", None, b"main"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (st, _, bytes) = h.send(&pipeline_a, req).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let takeover_report: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        takeover_report["packages"][0]["errors"][0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("adoption"),
        "expected adoption refusal: {takeover_report}"
    );

    // Owner approves Git adoption -> now bound preview + apply succeeds!
    let adopt = Request::builder()
        .method(Method::POST)
        .uri("/packages/plat/handoff/adopt-git")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({
                "bindingId": binding_a_id,
                "sourceRepoUrl": "https://git.contoso.internal/plat/monorepo",
                "sourceRoot": "skills-a",
                "sourceBranch": "main"
            })
            .to_string(),
        ))
        .unwrap();
    assert_eq!(h.send(&owner, adopt).await.0, StatusCode::NO_CONTENT);

    // Dry-run issues a bound planId!
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_a_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/monorepo",
        ),
        ("sourceRoot", None, b"skills-a"),
        ("sourceBranch", None, b"main"),
        (
            "sourceCommit",
            None,
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ),
        ("dryRun", None, b"true"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (st, _, bytes) = h.send(&pipeline_a, req).await;
    assert_eq!(st, StatusCode::OK);
    let plan_resp: Value = serde_json::from_slice(&bytes).unwrap();
    let plan_id = plan_resp["planId"].as_str().expect("planId").to_string();
    assert!(plan_resp["expiresAt"].is_string());

    // Read-only plan lookup shows pending.
    let status_req = Request::builder()
        .method(Method::GET)
        .uri(format!("/publish-plans/{plan_id}"))
        .body(Body::empty())
        .unwrap();
    let (st, _, bytes) = h.send(&pipeline_a, status_req).await;
    assert_eq!(st, StatusCode::OK);
    let plan_status: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(plan_status["status"], "pending");

    // Drifted archive with same ifPlan -> 409 Conflict!
    let drifted_zip = make_zip(&[(
        "skills/handoff/SKILL.md",
        b"---\nname: handoff\ndescription: Drifted body.\n---\nDrifted.\n",
    )]);
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &drifted_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/monorepo",
        ),
        ("sourceRoot", None, b"skills-a"),
        ("sourceBranch", None, b"main"),
        ("ifPlan", None, plan_id.as_bytes()),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    assert_eq!(h.send(&pipeline_a, req).await.0, StatusCode::CONFLICT);

    // Matching archive with ifPlan -> 200 OK, applied!
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_a_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/monorepo",
        ),
        ("sourceRoot", None, b"skills-a"),
        ("sourceBranch", None, b"main"),
        (
            "sourceCommit",
            None,
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ),
        ("ifPlan", None, plan_id.as_bytes()),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (st, _, bytes) = h.send(&pipeline_a, req).await;
    assert_eq!(st, StatusCode::OK);
    let applied: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(applied["packages"][0]["action"], "published");

    // Replaying the same ifPlan returns the recorded result without error or double publish!
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_a_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/monorepo",
        ),
        ("sourceRoot", None, b"skills-a"),
        ("sourceBranch", None, b"main"),
        ("ifPlan", None, plan_id.as_bytes()),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (st, _, bytes) = h.send(&pipeline_a, req).await;
    assert_eq!(st, StatusCode::OK);
    let replayed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        replayed["packages"][0]["version"],
        applied["packages"][0]["version"]
    );

    // Unregistered repo trying to publish to a team with active bindings -> 403 Forbidden.
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_a_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/other-repo",
        ),
        ("sourceRoot", None, b"."),
        ("sourceBranch", None, b"main"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (st, _, _) = h.send(&owner, req).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Source collision: another registered root (skills-b) trying to publish plat/handoff fails!
    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_a_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/monorepo",
        ),
        ("sourceRoot", None, b"skills-b"),
        ("sourceBranch", None, b"main"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (st, _, bytes) = h.send(&owner, req).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let collision: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        collision["packages"][0]["errors"][0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("different CI repository binding"),
        "expected binding collision: {collision}"
    );

    // Detach from Git prevents the original repo from silently reclaiming it!
    let detach = Request::builder()
        .method(Method::POST)
        .uri("/packages/plat/handoff/detach-git")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&owner, detach).await.0, StatusCode::NO_CONTENT);

    let (ct, body) = build_multipart(&[
        ("archive", Some("repo.zip"), &repo_a_zip),
        (
            "sourceRepoUrl",
            None,
            b"https://git.contoso.internal/plat/monorepo",
        ),
        ("sourceRoot", None, b"skills-a"),
        ("sourceBranch", None, b"main"),
    ]);
    let req = Request::builder()
        .method(Method::POST)
        .uri("/namespaces/plat/publish-repo")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let (st, _, bytes) = h.send(&pipeline_a, req).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let reclaim: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(reclaim["packages"][0]["errors"][0]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("detached from Git"));

    h.cleanup().await;
}

#[tokio::test]
async fn pg_copy_archives_is_verified_resumable_and_honours_purges() {
    use crate::storage::{copy::copy_archives, copy::Summary, Store};
    // The source is the harness store: disk, or Blob when TEST_STORAGE__* configures it.
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let user = h.seed_person(r"TEST\mover", "mover", false).await;
    let admin = h.seed_person(r"TEST\admin", "admin", true).await;
    for description in ["One.", "Two.", "Three."] {
        let archive = make_skill_package("mover", "tool", description, None);
        let parts = [("archive", Some("a.zip"), archive.as_slice())];
        let published = h.post_publish(&user, "mover", "tool", &parts).await;
        assert_eq!(published.0, StatusCode::CREATED);
    }
    let purge = Request::builder()
        .method(Method::DELETE)
        .uri("/admin/packages/mover/tool/versions/1.0.1")
        .body(Body::empty())
        .unwrap();
    assert_eq!(h.send(&admin, purge).await.0, StatusCode::NO_CONTENT);
    let paths: Vec<String> = sqlx::query_scalar(
        r#"SELECT v."StoragePath" FROM "PackageVersions" v JOIN "Packages" p ON p."Id" = v."PackageId"
           WHERE p."Namespace" = 'mover' ORDER BY v."Id""#,
    )
    .fetch_all(&h.state.db)
    .await
    .unwrap();
    let [kept, purged, latest] = paths.as_slice() else {
        panic!("three versions")
    };
    let source = &h.state.store;
    let disk = || {
        let dir = tempfile::tempdir().unwrap();
        let config = crate::Config::test(&[
            ("Storage__Provider", "Disk"),
            ("Storage__LocalPath", dir.path().to_str().unwrap()),
        ]);
        let store = Store::new(std::sync::Arc::new(config), reqwest::Client::new()).unwrap();
        (dir, store)
    };
    let run = |target, apply| copy_archives(&h.state.db, source, target, apply);

    // A rollback target that still holds a purged archive and a stale copy of another release.
    let (_dir, target) = disk();
    target.put(purged, b"secret".to_vec()).await.unwrap();
    target.put(latest, b"stale".to_vec()).await.unwrap();
    let planned = run(&target, false).await.unwrap();
    assert_eq!(
        planned,
        Summary {
            copied: 1,
            erased: 1,
            conflicts: 1,
            ..Summary::default()
        }
    );
    assert!(!planned.clean());
    assert_eq!(target.get(kept).await.unwrap_err().status, 404, "dry run");
    assert_eq!(target.get(purged).await.unwrap(), b"secret");

    let applied = run(&target, true).await.unwrap();
    assert_eq!(
        (applied.copied, applied.erased, applied.conflicts),
        (1, 1, 1)
    );
    assert_eq!(
        target.get(kept).await.unwrap(),
        source.get(kept).await.unwrap()
    );
    assert_eq!(target.get(purged).await.unwrap_err().status, 404);
    assert_eq!(
        target.get(latest).await.unwrap(),
        b"stale",
        "never overwritten"
    );

    // Once the operator clears the conflict, a rerun finishes the copy and then has nothing to do.
    target.delete(latest).await.unwrap();
    let resumed = run(&target, true).await.unwrap();
    assert_eq!((resumed.present, resumed.copied), (1, 1));
    assert!(resumed.clean());
    let settled = run(&target, true).await.unwrap();
    assert_eq!(
        settled,
        Summary {
            present: 2,
            ..Summary::default()
        }
    );

    // Gaps in the source block cutover, and unfinished purges in the source are reported.
    source.delete(kept).await.unwrap();
    source.put(purged, b"leftover".to_vec()).await.unwrap();
    let (_dir2, fresh) = disk();
    let gaps = run(&fresh, false).await.unwrap();
    assert_eq!(
        gaps,
        Summary {
            copied: 1,
            missing: 1,
            purged_in_source: 1,
            ..Summary::default()
        }
    );
    assert!(!gaps.clean());
    source.delete(purged).await.unwrap();
    h.cleanup().await;
}
