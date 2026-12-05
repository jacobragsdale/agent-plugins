//! Application and IPC DTOs. Commands serialize these; they do not own use-case logic.

use crate::agent_profiles::AgentProfileState;
use crate::install::ItemStatus;
use crate::resource::CompatibilityReport;
use serde::{Deserialize, Serialize};

/// How the last sync went, for the one offline banner.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Connectivity {
    /// The marketplace answered.
    #[default]
    Online,
    /// The marketplace could not be reached; everything shown is the saved copy.
    Offline,
    /// The marketplace answered with an error.
    Degraded,
}

/// What a package holds: only skills, only MCP servers, or both.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageKind {
    Skill,
    Mcp,
    Mixed,
}

impl PackageKind {
    pub fn of(skills: usize, mcp_servers: usize) -> Self {
        match (skills, mcp_servers) {
            (_, 0) => PackageKind::Skill,
            (0, _) => PackageKind::Mcp,
            _ => PackageKind::Mixed,
        }
    }
}

/// One package: from the catalog, installed, or both.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItemState {
    /// `namespace/package`.
    pub id: String,
    pub namespace: String,
    pub package_id: String,
    pub name: String,
    pub description: String,
    pub kind: PackageKind,
    pub tags: Vec<String>,
    /// The catalog's current version; `None` for a package the catalog no
    /// longer lists.
    pub version: Option<String>,
    /// The version on this computer, `local` for a folder install.
    pub installed_version: Option<String>,
    /// The version the person pinned this package at; it is not updated.
    pub pinned_version: Option<String>,
    /// `marketplace` or `local`.
    pub origin: String,
    pub manual_invocation: bool,
    pub components: Vec<ComponentState>,
    /// Per app, once the package's files are on this computer.
    pub compatibility: Vec<CompatibilityReport>,
    pub status: ItemStatus,
    /// True when installing this package runs an MCP server and needs the
    /// person's approval. The app asks before it installs.
    pub requires_approval: bool,
    /// One line per MCP server: what it runs, so a person can decide.
    pub risk_details: Vec<String>,
    /// Each MCP server in the package, as a person deciding needs to see it.
    pub connectors: Vec<ConnectorState>,
    /// The archive digest an approval covers. An approval sends back the one
    /// its dialog showed, so a package that changed meanwhile is asked about again.
    pub digest: String,
    /// `internal-remote`, `external-remote` or `local`, as the marketplace
    /// classified the package's MCP servers.
    pub trust_tier: Option<String>,
    pub deprecated: Option<DeprecationState>,
    pub provenance: Option<ProvenanceState>,
    /// Marketplace facts, when the catalog lists the package.
    pub marketplace: Option<MarketplaceMeta>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeprecationState {
    /// The package to switch to, `namespace/package`.
    pub replaced_by: Option<String>,
    pub message: Option<String>,
}

/// Where a published version was built from, when CI published it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvenanceState {
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_path: Option<String>,
    pub source_commit: Option<String>,
    pub managed_by_git: bool,
}

/// One MCP server in a package.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorState {
    pub component_id: String,
    /// The name the AI apps list it under.
    pub name: String,
    /// `stdio`, `streamable-http` or `sse`.
    pub transport: String,
    /// The address of a remote server.
    pub url: Option<String>,
    /// The program a local server starts.
    pub command: Option<String>,
    /// `negotiate` or `entra` for a remote server that signs in.
    pub auth: Option<String>,
    /// "Starts a program called uvx on this computer." or "Sends requests to
    /// mcp.contoso.internal."
    pub summary: String,
    /// The exact command line or address, for people who read those.
    pub detail: String,
    /// Environment variables it reads. Only whether each is set, never its value.
    pub environment: Vec<EnvVarState>,
    /// `uv`, `node` or `docker`: what a local server needs installed.
    pub runtime: Option<String>,
    /// What to install first when its program is not on this computer.
    pub missing_program: Option<String>,
    /// `local`, `internal-remote` or `external-remote`.
    pub trust_tier: String,
    /// The apps that get it, by display name.
    pub apps: Vec<String>,
    /// The apps it is in now, by display name; empty until it is installed.
    pub installed_apps: Vec<String>,
    /// It is installed and this version changes what it runs.
    pub changed: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvVarState {
    pub name: String,
    pub is_set: bool,
    pub required: bool,
    pub secret: bool,
    pub description: Option<String>,
    pub help_url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceMeta {
    pub publisher: String,
    pub publisher_account: String,
    pub team_name: Option<String>,
    pub published_at: Option<String>,
    pub installs: u64,
    pub active_users: u64,
    pub restricted: bool,
    pub shared_with_you: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Composition {
    pub skills: u32,
    pub mcp_servers: u32,
}

/// A bundle from the catalog: packages that install together.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleState {
    pub id: String,
    pub namespace: String,
    pub bundle_id: String,
    pub name: String,
    pub description: String,
    /// Canonical ids of the members this person may see.
    pub members: Vec<String>,
    pub composition: Composition,
    pub updated_at: Option<String>,
    pub restricted: bool,
    pub shared_with_you: bool,
}

/// A team's starter bundle, offered to its members.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterKitState {
    pub namespace: String,
    pub team_name: Option<String>,
    /// The bundle id, `namespace/bundle`.
    pub bundle: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceIdentity {
    pub account: String,
    pub namespace: String,
    pub display_name: String,
    pub admin: bool,
    pub auth_mode: String,
    /// Every space this person may publish to.
    #[serde(default)]
    pub namespaces: Vec<String>,
    #[serde(default)]
    pub teams: Vec<crate::marketplace::TeamMembership>,
    #[serde(default)]
    pub suggestions_waiting: u64,
    /// Open reports and feedback on this person's packages.
    #[serde(default)]
    pub reports_waiting: u64,
    #[serde(default)]
    pub unread_notifications: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentState {
    pub id: String,
    /// `skill` or `mcpServer`.
    pub kind: String,
    pub description: String,
    pub manual_invocation: bool,
    pub status: ItemStatus,
    pub requires_approval: bool,
    /// Target IDs the person kept this component out of.
    pub excluded_apps: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemReference {
    pub id: String,
    /// For an update: the versions before and after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_version: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemFailure {
    pub id: String,
    pub message: String,
}

/// A managed skill someone changed, put back to the published version.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoredItem {
    pub name: String,
    /// Where the changed copies were kept.
    pub backup_paths: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoUpdateReport {
    pub updated_items: Vec<ItemReference>,
    pub failed_items: Vec<ItemFailure>,
    /// Installed packages whose changed files the sync put back (Always in Sync).
    pub restored_items: Vec<RestoredItem>,
    /// Display names of installed packages whose missing files the sync put back.
    pub repaired_items: Vec<String>,
    /// Display names of installed packages the sync added to newly found agents.
    pub extended_items: Vec<String>,
    /// Display names of installed packages the sync took out of agents no
    /// longer found, or kept out.
    pub released_items: Vec<String>,
    /// A pulled package still in an app whose settings file was busy or
    /// damaged: why, one line each. The next sync tries again.
    pub still_pulled: Vec<String>,
    /// Display names of packages the sync uninstalled because their publisher
    /// or an admin pulled them from every PC.
    pub removed_items: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    /// When a sync last reached the marketplace; 0 when none has yet.
    pub checked_at_epoch_seconds: u64,
    pub connectivity: Connectivity,
    /// A sync is running right now; a fresher state follows when it ends.
    pub sync_in_progress: bool,
    /// `state.db`'s revision when this state was read; a `state-changed`
    /// event with a higher one means it is out of date.
    pub state_revision: u64,
    pub auto_update_report: AutoUpdateReport,
    pub catalog_message: Option<String>,
    pub items: Vec<CatalogItemState>,
    pub bundles: Vec<BundleState>,
    /// Starter bundles of the teams this person belongs to.
    pub starter_kits: Vec<StarterKitState>,
    /// The bundle a first run offers, `namespace/bundle`.
    pub onboarding_bundle: Option<String>,
    pub agent_profiles: Vec<AgentProfileState>,
    pub marketplace_url: Option<String>,
    /// Where a person downloads a newer client, when the build configures one.
    pub download_url: Option<String>,
    pub identity: Option<MarketplaceIdentity>,
    pub preflight: Option<crate::preflight::PreflightReport>,
    /// Marketplace news that arrived since the last sync.
    pub notifications: Vec<crate::marketplace::Notification>,
    /// Where the app writes its log, for "Open logs".
    pub log_path: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkPlanEntry {
    pub id: String,
    pub status: ItemStatus,
    pub will_run: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BulkAction {
    Install,
    Replace,
    Uninstall,
}

/// What installing or removing a list of packages would do.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemsPlan {
    pub action: BulkAction,
    pub entries: Vec<BulkPlanEntry>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkFailure {
    pub id: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkResult {
    pub completed: Vec<String>,
    pub failures: Vec<BulkFailure>,
    pub backup_paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ScheduledSync {
    Updated { state: Box<AppState> },
    Failed { error: crate::ipc_error::IpcError },
}

impl ScheduledSync {
    pub fn from_result(result: Result<AppState, String>) -> Self {
        match result {
            Ok(state) => Self::Updated {
                state: Box::new(state),
            },
            Err(message) => Self::Failed {
                error: message.into(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src/ipc/fixtures/app-state.json"
    );

    fn text(value: &str) -> String {
        value.to_string()
    }

    fn component(id: &str, kind: &str, status: ItemStatus, approval: bool) -> ComponentState {
        ComponentState {
            id: text(id),
            kind: text(kind),
            description: format!("The {id} {kind}."),
            manual_invocation: false,
            status,
            requires_approval: approval,
            excluded_apps: Vec::new(),
        }
    }

    /// A single-skill package; callers adjust what differs.
    fn item(namespace: &str, package_id: &str, name: &str, status: ItemStatus) -> CatalogItemState {
        let installed = !matches!(status, ItemStatus::Available);
        CatalogItemState {
            id: format!("{namespace}/{package_id}"),
            namespace: text(namespace),
            package_id: text(package_id),
            name: text(name),
            description: format!("{name} for the whole company."),
            kind: PackageKind::Skill,
            tags: vec![text("writing")],
            version: (status != ItemStatus::Removed).then(|| text("1.4.0")),
            installed_version: installed.then(|| text("1.4.0")),
            pinned_version: None,
            origin: text("marketplace"),
            manual_invocation: false,
            components: vec![component(package_id, "skill", status, false)],
            compatibility: Vec::new(),
            status,
            requires_approval: false,
            risk_details: Vec::new(),
            connectors: Vec::new(),
            digest: "0".repeat(64),
            trust_tier: None,
            deprecated: None,
            provenance: None,
            marketplace: None,
        }
    }

    fn profile(
        target: crate::agent_profiles::TargetId,
        dialect: &str,
        detected: bool,
        directory: &str,
    ) -> AgentProfileState {
        let name = target.display_name();
        AgentProfileState {
            target_id: target,
            display_name: text(name),
            tier1: target.is_tier1(),
            enabled: true,
            scopes: vec![text("user")],
            dialect_id: text(dialect),
            detected,
            detected_version: detected.then(|| text("1.2.3")),
            detection_message: None,
            verification_guidance: format!("Open {name} and look for the new skills."),
            reload_guidance: format!("Quit {name} and open it again."),
            skill_directory: text(directory),
            skill_directory_shared: true,
        }
    }

    /// A realistic offline state: every status the window draws, a pinned,
    /// a deprecated and a local package, MCP facts, and the auto-update
    /// report of the last good sync.
    fn fixture_state() -> AppState {
        use crate::agent_profiles::TargetId;
        use crate::preflight::{CheckStatus, PreflightCheck, PreflightReport, Remediation};
        use crate::resource::CapabilityResult;

        let mut publish = item("official", "publish", "Publish", ItemStatus::Installed);
        publish.manual_invocation = true;
        publish.components[0].manual_invocation = true;
        publish.compatibility = vec![CompatibilityReport {
            component_id: text("publish"),
            target_id: text("pi"),
            capability: CapabilityResult::LossyTranslation {
                losses: vec![text("Scripts are not supported.")],
            },
        }];
        publish.provenance = Some(ProvenanceState {
            source_repo_url: Some(text("https://git.contoso.internal/platform/skills")),
            source_branch: Some(text("main")),
            source_path: Some(text("skills/publish")),
            source_commit: Some(text("9f8e7d6c")),
            managed_by_git: true,
        });
        publish.marketplace = Some(MarketplaceMeta {
            publisher: text("Platform team"),
            publisher_account: text("CONTOSO\\platform"),
            team_name: Some(text("Platform")),
            published_at: Some(text("2026-09-01T12:00:00Z")),
            installs: 120,
            active_users: 87,
            restricted: false,
            shared_with_you: false,
        });

        let mut warehouse = item(
            "data-team",
            "warehouse",
            "Warehouse",
            ItemStatus::PartiallyInstalled,
        );
        warehouse.kind = PackageKind::Mixed;
        warehouse.tags = vec![text("data"), text("sql")];
        warehouse.pinned_version = Some(text("1.4.0"));
        warehouse.version = Some(text("1.5.0"));
        warehouse.components = vec![
            component("sql-style", "skill", ItemStatus::Installed, false),
            component("query", "mcpServer", ItemStatus::Available, true),
        ];
        warehouse.compatibility = vec![CompatibilityReport {
            component_id: text("query"),
            target_id: text("chatgpt"),
            capability: CapabilityResult::Unsupported {
                reason: text("ChatGPT does not load local servers."),
            },
        }];
        warehouse.requires_approval = true;
        warehouse.risk_details = vec![text(
            "data-team-query connects to https://warehouse.contoso.internal/mcp",
        )];
        warehouse.trust_tier = Some(text("internal-remote"));
        warehouse.connectors = vec![ConnectorState {
            component_id: text("query"),
            name: text("data-team-query"),
            transport: text("streamable-http"),
            url: Some(text("https://warehouse.contoso.internal/mcp")),
            command: None,
            auth: Some(text("negotiate")),
            summary: text("Sends your requests to warehouse.contoso.internal."),
            detail: text("data-team-query connects to https://warehouse.contoso.internal/mcp"),
            environment: vec![EnvVarState {
                name: text("WAREHOUSE_REGION"),
                is_set: false,
                required: true,
                secret: false,
                description: Some(text("The warehouse region, such as west.")),
                help_url: None,
            }],
            runtime: None,
            missing_program: None,
            trust_tier: text("internal-remote"),
            apps: vec![text("Claude Desktop"), text("Cursor")],
            installed_apps: Vec::new(),
            changed: false,
        }];

        let mut legacy = item(
            "official",
            "legacy-style",
            "Legacy style",
            ItemStatus::UpdateAvailable,
        );
        legacy.version = Some(text("2.0.0"));
        legacy.deprecated = Some(DeprecationState {
            replaced_by: Some(text("official/style")),
            message: Some(text("Use the new style guide.")),
        });

        let mut draft = item("acme", "draft", "Draft", ItemStatus::Installed);
        draft.origin = text("local");
        draft.version = None;
        draft.installed_version = Some(text("local"));

        let items = vec![
            publish,
            warehouse,
            item("data-team", "charts", "Charts", ItemStatus::Conflict),
            item("official", "review", "Review", ItemStatus::Available),
            legacy,
            item(
                "official",
                "meeting-notes",
                "Meeting notes",
                ItemStatus::Missing,
            ),
            item("official", "retired", "Retired", ItemStatus::Removed),
            draft,
        ];

        AppState {
            checked_at_epoch_seconds: 1_790_000_000,
            connectivity: Connectivity::Offline,
            sync_in_progress: false,
            state_revision: 42,
            auto_update_report: AutoUpdateReport {
                updated_items: vec![ItemReference {
                    id: text("official/publish"),
                    from_version: Some(text("1.3.2")),
                    to_version: Some(text("1.4.0")),
                }],
                failed_items: vec![ItemFailure {
                    id: text("data-team/warehouse"),
                    message: text("Could not replace C:\\Users\\sam\\.agents\\skills\\data-team-sql-style: another app is using it. Close that app, then try again."),
                }],
                restored_items: vec![RestoredItem {
                    name: text("Review"),
                    backup_paths: vec![text("C:\\Users\\sam\\.agents\\.agent-plugins-backups\\20261205T153000Z\\official-review")],
                }],
                repaired_items: vec![text("Meeting notes")],
                extended_items: vec![text("Publish")],
                released_items: Vec::new(),
                still_pulled: Vec::new(),
                removed_items: Vec::new(),
            },
            catalog_message: None,
            items,
            bundles: vec![BundleState {
                id: text("data-team/starter"),
                namespace: text("data-team"),
                bundle_id: text("starter"),
                name: text("Data starter kit"),
                description: text("Everything a new analyst needs."),
                members: vec![text("data-team/warehouse"), text("data-team/charts")],
                composition: Composition {
                    skills: 2,
                    mcp_servers: 1,
                },
                updated_at: Some(text("2026-09-20T12:00:00Z")),
                restricted: false,
                shared_with_you: false,
            }],
            starter_kits: vec![StarterKitState {
                namespace: text("data-team"),
                team_name: Some(text("Data Team")),
                bundle: text("data-team/starter"),
            }],
            onboarding_bundle: Some(text("official/onboarding")),
            agent_profiles: vec![
                profile(
                    TargetId::ClaudeDesktop,
                    "claude-desktop-2026-12",
                    true,
                    "C:\\Users\\sam\\.agents\\skills",
                ),
                profile(TargetId::Pi, "pi", false, "~/.agents/skills"),
            ],
            marketplace_url: Some(text("https://marketplace.contoso.internal")),
            download_url: None,
            identity: Some(MarketplaceIdentity {
                account: text("CONTOSO\\sam"),
                namespace: text("sam"),
                display_name: text("Sam Lee"),
                admin: false,
                auth_mode: text("Windows sign-in (Kerberos)"),
                namespaces: vec![text("sam"), text("data-team")],
                teams: vec![crate::marketplace::TeamMembership {
                    namespace: text("data-team"),
                    display_name: text("Data Team"),
                    owner: true,
                }],
                suggestions_waiting: 0,
                reports_waiting: 0,
                unread_notifications: 0,
            }),
            preflight: Some(PreflightReport {
                started_at_epoch_seconds: 1_789_999_000,
                duration_millis: 1_840,
                blocked: false,
                auth_mode: text("Windows sign-in (Kerberos)"),
                checks: vec![
                    PreflightCheck {
                        id: text("server.health"),
                        group: text("server"),
                        title: text("Marketplace server"),
                        status: CheckStatus::Fail,
                        detail: text("Could not reach marketplace.contoso.internal."),
                        remediation: Some(Remediation::Manual {
                            text: text("Check your network connection."),
                        }),
                        blocking: true,
                        duration_millis: 120,
                    },
                    PreflightCheck {
                        id: text("dependencies.uv"),
                        group: text("dependencies"),
                        title: text("uv"),
                        status: CheckStatus::Ok,
                        detail: text("uv is installed."),
                        remediation: Some(Remediation::AutoFixed),
                        blocking: false,
                        duration_millis: 30,
                    },
                ],
            }),
            notifications: vec![crate::marketplace::Notification {
                id: 41,
                kind: text("suggestion.created"),
                text: text("Dana suggested a change to Warehouse."),
                link: Some(text("/suggestions/12")),
                read: false,
            }],
            log_path: Some(text("C:\\Users\\sam\\AppData\\Local\\agent-plugins\\agent-plugins.log")),
        }
    }

    /// The window's contract test parses this file. Regenerate with
    /// `UPDATE_FIXTURES=1 cargo test -p agent-plugins-core app_state_fixture`,
    /// then `pnpm exec prettier --write src/ipc/fixtures/app-state.json`; the
    /// comparison is by value, so Prettier's layout does not matter.
    #[test]
    fn app_state_fixture_matches_the_checked_in_contract() {
        let state = fixture_state();
        if std::env::var_os("UPDATE_FIXTURES").is_some_and(|value| value == "1") {
            // From the struct, not a `Value`, so fields keep their declared order.
            let mut text = serde_json::to_string_pretty(&state).expect("json");
            text.push('\n');
            std::fs::write(FIXTURE, text).expect("write fixture");
            return;
        }
        let generated = serde_json::to_value(&state).expect("json");
        let checked_in: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(FIXTURE).expect("read fixture"))
                .expect("parse fixture");
        assert!(
            generated == checked_in,
            "{FIXTURE} is out of date; rerun this test with UPDATE_FIXTURES=1"
        );
    }

    #[test]
    fn app_state_json_is_camel_case_without_sources() {
        let value = serde_json::to_value(fixture_state()).expect("json");
        assert!(value.get("sources").is_none());
        assert!(value.get("repositories").is_none());
        assert_eq!(value["stateRevision"], 42);
        assert_eq!(value["items"][1]["kind"], "mixed");
        assert_eq!(value["items"][1]["pinnedVersion"], "1.4.0");
        assert_eq!(
            value["items"][1]["connectors"][0]["environment"][0]["isSet"],
            false
        );
        assert!(value["items"][1]["connectors"][0]["environment"][0]
            .get("value")
            .is_none());
        assert_eq!(
            value["items"][4]["deprecated"]["replacedBy"],
            "official/style"
        );
        assert_eq!(value["bundles"][0]["composition"]["mcpServers"], 1);
        assert_eq!(value["starterKits"][0]["bundle"], "data-team/starter");
        assert_eq!(value["agentProfiles"][0]["tier1"], true);
        assert_eq!(value["agentProfiles"][1]["tier1"], false);
    }
}
