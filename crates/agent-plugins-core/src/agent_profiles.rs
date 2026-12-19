//! Detected agent profiles. Detection is the configuration set.

use crate::paths::SystemPaths;
use crate::process;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The `state.db` setting that holds the profiles.
pub const KV_NAME: &str = "agent-profiles";
const PROFILES_VERSION: u8 = 1;
const DETECTION_TIMEOUT: Duration = Duration::from_secs(3);
const DETECTION_FRESH_FOR: Duration = Duration::from_secs(60);

/// MSIX package family of Claude Desktop on Windows.
pub const CLAUDE_DESKTOP_MSIX: &str = "Claude_pzs8sxrjxfjjc";
/// What to do when no supported agent is installed, primary apps first.
pub const INSTALL_AN_APP: &str = "Install a supported AI agent, then scan again.";
const NOT_DETECTED: Detection = Detection {
    detected: false,
    version: None,
    message: None,
    inconclusive: false,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TargetId {
    Cursor,
    ClaudeCode,
    Codex,
    #[serde(rename = "opencode")]
    OpenCode,
    GrokBuild,
    GithubCopilot,
    ClaudeDesktop,
    Chatgpt,
    Pi,
}

impl TargetId {
    /// The Tier-1 targets come first; the window lists apps in this order.
    pub const ALL: [Self; 9] = [
        Self::ClaudeDesktop,
        Self::Cursor,
        Self::GrokBuild,
        Self::GithubCopilot,
        Self::ClaudeCode,
        Self::OpenCode,
        Self::Pi,
        Self::Codex,
        Self::Chatgpt,
    ];

    /// The agents V2 supports first: verified end to end and shown first.
    pub fn is_tier1(self) -> bool {
        matches!(
            self,
            Self::ClaudeDesktop | Self::Cursor | Self::GrokBuild | Self::GithubCopilot
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cursor => "cursor",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::GrokBuild => "grok-build",
            Self::GithubCopilot => "github-copilot",
            Self::ClaudeDesktop => "claude-desktop",
            Self::Chatgpt => "chatgpt",
            Self::Pi => "pi",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Cursor => "Cursor",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::GrokBuild => "Grok Build",
            Self::GithubCopilot => "GitHub Copilot",
            Self::ClaudeDesktop => "Claude Desktop",
            // The app's skills and MCP servers live in its Codex mode.
            Self::Chatgpt => "ChatGPT (Codex)",
            Self::Pi => "pi",
        }
    }

    /// The dialect carries the month its configuration contract was verified.
    pub fn current_dialect(self) -> String {
        let verified = match self {
            Self::Pi => "2026-09",
            // Remote streamable-http servers go through mcp-bridge for every MCP-capable app.
            _ => "2026-12",
        };
        format!("{}-{verified}", self.as_str())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AgentProfile {
    pub target_id: TargetId,
    pub enabled: bool,
    pub scopes: Vec<String>,
    pub dialect_id: String,
}

impl AgentProfile {
    fn disabled(target_id: TargetId) -> Self {
        Self {
            target_id,
            enabled: false,
            scopes: vec!["user".to_string()],
            dialect_id: target_id.current_dialect(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfileState {
    pub selected: bool,
    pub target_id: TargetId,
    pub display_name: String,
    pub tier1: bool,
    pub enabled: bool,
    pub scopes: Vec<String>,
    pub dialect_id: String,
    pub detected: bool,
    pub detected_version: Option<String>,
    pub detection_message: Option<String>,
    pub verification_guidance: String,
    pub reload_guidance: String,
    pub skill_directory: String,
    pub skill_directory_shared: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProfilesFile {
    version: u8,
    profiles: Vec<AgentProfile>,
}

/// Profiles are read one by one, so an app this version no longer supports
/// (Microsoft 365 Copilot) drops out instead of making the file unusable.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct StoredProfilesFile {
    version: u8,
    profiles: Vec<serde_json::Value>,
}

/// Serializes the read-merge-write of the profiles file. Detection runs
/// outside it, so a slow probe never holds it.
static PROFILES_LOCK: Mutex<()> = Mutex::new(());

fn profiles_lock() -> std::sync::MutexGuard<'static, ()> {
    PROFILES_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Never fails: an unusable profiles file falls back to the previous copy,
/// then to nothing, which the next detection pass fills in again.
pub fn read(paths: &SystemPaths) -> Vec<AgentProfile> {
    let (configured, _) = read_configured(paths);
    materialize(&configured)
}

/// Without a setup choice (for example, on headless hosts), detection alone
/// still determines which apps are enabled.
pub const SETUP_APPS: &str = "setup-apps";

/// Enables what detection finds and disables what it no longer finds. A probe
/// that timed out or failed keeps the agent as it was. Never fails: a profile
/// file that cannot be written is logged and retried on the next pass.
pub fn apply_detected_defaults(paths: &SystemPaths) {
    apply_detections(paths, &detect_all());
}

/// Looks at the machine again: forgets cached detection, then applies what it
/// finds. Returns true when an agent was enabled or disabled.
pub fn refresh_detection() -> bool {
    clear_detection_cache();
    match SystemPaths::from_system() {
        Ok(paths) => apply_detections(&paths, &detect_all()).1,
        Err(error) => {
            eprintln!("Could not look for installed agents: {error}");
            false
        }
    }
}

fn apply_detections(
    paths: &SystemPaths,
    detections: &BTreeMap<TargetId, Detection>,
) -> (Vec<AgentProfile>, bool) {
    let selected = crate::state::kv_get::<Vec<TargetId>>(paths, SETUP_APPS);
    let (detected, inconclusive) = match &selected {
        Ok(Some(apps)) => (apps.clone(), Vec::new()),
        Ok(None) => (
            detections
                .iter()
                .filter(|(_, detection)| detection.detected)
                .map(|(target, _)| *target)
                .collect::<Vec<_>>(),
            detections
                .iter()
                .filter(|(_, detection)| detection.inconclusive)
                .map(|(target, _)| *target)
                .collect::<Vec<_>>(),
        ),
        Err(_) => (Vec::new(), Vec::new()),
    };
    let _guard = profiles_lock();
    let (configured, damaged) = read_configured(paths);
    let enabled_before = enabled_targets(&configured);
    let (next, changed) = merge_detected_defaults(configured, &detected, &inconclusive);
    if changed || damaged {
        if let Err(error) = write(
            paths,
            &next.values().cloned().collect::<Vec<AgentProfile>>(),
        ) {
            eprintln!("Agent Plugins could not save the detected agents: {error}");
        }
    }
    let enabled_changed = enabled_targets(&next) != enabled_before;
    (materialize(&next), enabled_changed)
}

fn enabled_targets(configured: &BTreeMap<TargetId, AgentProfile>) -> Vec<TargetId> {
    configured
        .values()
        .filter(|profile| profile.enabled)
        .map(|profile| profile.target_id)
        .collect()
}

fn detect_all() -> BTreeMap<TargetId, Detection> {
    let detections = crate::parallel::map(&TargetId::ALL, |target| detect(*target));
    TargetId::ALL.into_iter().zip(detections).collect()
}

/// Only tests choose an agent by hand; the app enables what it detects.
#[cfg(test)]
pub fn set_enabled(
    paths: &SystemPaths,
    target_id: TargetId,
    enabled: bool,
) -> Result<Vec<AgentProfile>, String> {
    let _guard = profiles_lock();
    let (mut configured, _) = read_configured(paths);
    configured
        .entry(target_id)
        .or_insert_with(|| AgentProfile::disabled(target_id))
        .enabled = enabled;
    write(
        paths,
        &configured.values().cloned().collect::<Vec<AgentProfile>>(),
    )?;
    Ok(materialize(&configured))
}

pub fn saved_setup_apps(paths: &SystemPaths) -> Vec<TargetId> {
    crate::state::kv_get(paths, SETUP_APPS)
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Choices for the marketplace helper, distinct from the full CLI compatibility list.
/// Cursor desktop and Grok Build can coexist with separate connector files.
/// Preserve an existing selection, otherwise prefer the desktop adapter.
pub fn setup_agents(paths: &SystemPaths) -> Result<Vec<AgentProfileState>, String> {
    let mut agents = states(paths)?;
    agents.retain(|a| a.detected && a.target_id != TargetId::Pi);
    let cursor = agents.iter().find(|a| a.target_id == TargetId::Cursor);
    let grok = agents.iter().find(|a| a.target_id == TargetId::GrokBuild);
    if let (Some(c), Some(g)) = (cursor, grok) {
        let hide = if g.selected && !c.selected {
            TargetId::Cursor
        } else {
            TargetId::GrokBuild
        };
        agents.retain(|a| a.target_id != hide);
    }
    Ok(agents)
}

pub fn states(paths: &SystemPaths) -> Result<Vec<AgentProfileState>, String> {
    let selected = saved_setup_apps(paths);
    let mut detections = detect_all();
    read(paths)
        .into_iter()
        .map(|profile| {
            let detection = detections
                .remove(&profile.target_id)
                .unwrap_or(NOT_DETECTED);
            Ok(AgentProfileState {
                selected: selected.contains(&profile.target_id),
                target_id: profile.target_id,
                display_name: profile.target_id.display_name().to_string(),
                tier1: profile.target_id.is_tier1(),
                enabled: profile.enabled,
                scopes: profile.scopes,
                dialect_id: profile.dialect_id,
                detected: detection.detected,
                detected_version: detection.version,
                // A probe that timed out says nothing about an app that was
                // never set up here; only a configured one "couldn't be checked".
                detection_message: detection
                    .message
                    .filter(|_| profile.enabled || !detection.inconclusive),
                verification_guidance: verification_guidance(profile.target_id).to_string(),
                reload_guidance: reload_guidance(profile.target_id).to_string(),
                skill_directory: crate::adapters::skill_display_root(profile.target_id).to_string(),
                skill_directory_shared: crate::adapters::reads_shared_agents(profile.target_id),
            })
        })
        .collect()
}

fn verification_guidance(target: TargetId) -> &'static str {
    match target {
        TargetId::Cursor => "Inspect the Plugins and MCP settings surfaces.",
        TargetId::ClaudeCode => {
            "Run `claude mcp list` and inspect the effective user instructions."
        }
        TargetId::Codex => "Inspect configured MCP servers and the effective instruction chain.",
        TargetId::OpenCode => "Run `opencode mcp list` and inspect loaded skills and instructions.",
        TargetId::GrokBuild => "Inspect the configured skills and MCP servers in Grok Build.",
        TargetId::GithubCopilot => {
            "Inspect Copilot skills in VS Code, Visual Studio, JetBrains, or Copilot CLI."
        }
        TargetId::ClaudeDesktop => {
            "Open Claude Desktop Settings > Developer to see local MCP servers. Skills are managed at claude.ai under Customize > Skills."
        }
        TargetId::Chatgpt => "Open ChatGPT, switch to Codex, and check its skills and MCP servers.",
        TargetId::Pi => "Start pi and type `/skill:` to list the skills it found.",
    }
}

fn reload_guidance(target: TargetId) -> &'static str {
    match target {
        TargetId::Cursor => "Reload the Cursor window after configuration changes.",
        TargetId::GithubCopilot => {
            "Reload the IDE window or start a fresh Copilot session after configuration changes."
        }
        TargetId::ClaudeCode | TargetId::Codex | TargetId::OpenCode | TargetId::GrokBuild => {
            "Start a fresh client session after configuration changes."
        }
        TargetId::Pi => "Start a new pi session, or run /reload in the current one.",
        TargetId::ClaudeDesktop | TargetId::Chatgpt => {
            "Quit and reopen the agent after configuration changes."
        }
    }
}

#[derive(Clone)]
struct Detection {
    detected: bool,
    version: Option<String>,
    message: Option<String>,
    /// The probe timed out or failed, which says nothing about whether the
    /// agent is installed.
    inconclusive: bool,
}

/// Detection runs `<agent> --version` for most targets, and under antivirus
/// each launch can take seconds. What it found is kept until a sync, a window
/// focus, or diagnostics looks again, so reloading the window's state after a
/// click never launches a process.
fn detection_cache() -> &'static Mutex<BTreeMap<TargetId, (Instant, Detection)>> {
    static CACHE: OnceLock<Mutex<BTreeMap<TargetId, (Instant, Detection)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Forgets what detection found, so the next read probes the machine again.
pub fn clear_detection_cache() {
    if let Ok(mut cache) = detection_cache().lock() {
        cache.clear();
    }
}

/// Forgets detections older than a minute. A sync right after the window
/// opened or regained focus reuses what that just found instead of launching
/// every agent a second time.
pub fn expire_detection_cache() {
    if let Ok(mut cache) = detection_cache().lock() {
        cache.retain(|_, (found_at, _)| found_at.elapsed() < DETECTION_FRESH_FOR);
    }
}

fn detect(target: TargetId) -> Detection {
    if let Ok(cache) = detection_cache().lock() {
        if let Some((_, detection)) = cache.get(&target) {
            return detection.clone();
        }
    }
    let detection = detect_now(target);
    if let Ok(mut cache) = detection_cache().lock() {
        cache.insert(target, (Instant::now(), detection.clone()));
    }
    detection
}

/// A target counts when one of its apps does: a desktop app, an editor with
/// the agent built in, or the agent's command on PATH. V2 looks only where the
/// apps install themselves; it no longer hunts for programs to open.
fn detect_now(target: TargetId) -> Detection {
    let home = dirs::home_dir();
    match target {
        TargetId::ClaudeDesktop => detect_claude_desktop(home.as_deref()),
        TargetId::Chatgpt => detect_chatgpt(),
        TargetId::Pi => detect_pi(home.as_deref(), find_program("pi").as_deref()),
        TargetId::Cursor => first_detected(
            editor_programs(Editor::Cursor)
                .into_iter()
                .filter_map(|program| detect_cursor(&program)),
        ),
        TargetId::GithubCopilot => {
            let extensions = |folder: &str| home.as_ref().map(|home| home.join(folder));
            let editors = [
                (Editor::Vscode, ".vscode/extensions"),
                (Editor::VscodeInsiders, ".vscode-insiders/extensions"),
            ]
            .into_iter()
            .flat_map(|(editor, folder)| {
                let extensions = extensions(folder);
                editor_programs(editor)
                    .into_iter()
                    .filter_map(move |program| {
                        detect_vscode_copilot_at(&program, extensions.as_deref()?)
                    })
            });
            let cli = std::iter::once_with(|| {
                find_program("copilot").map(|program| {
                    github_copilot_cli(detect_program(&program, TargetId::GithubCopilot))
                })
            })
            .flatten();
            let jetbrains = std::iter::once_with(detect_jetbrains_copilot).flatten();
            first_detected(editors.chain(cli).chain(jetbrains))
        }
        TargetId::ClaudeCode | TargetId::OpenCode | TargetId::Codex | TargetId::GrokBuild => {
            command_name(target)
                .and_then(find_program)
                .map_or(NOT_DETECTED, |program| detect_program(&program, target))
        }
    }
}

/// The first detection that found the agent, else the first that could not
/// tell, else not detected.
fn first_detected(detections: impl Iterator<Item = Detection>) -> Detection {
    let mut fallback = NOT_DETECTED;
    for detection in detections {
        if detection.detected {
            return detection;
        }
        if detection.inconclusive && !fallback.inconclusive {
            fallback = detection;
        }
    }
    fallback
}

/// The command a CLI agent runs as.
fn command_name(target: TargetId) -> Option<&'static str> {
    match target {
        TargetId::ClaudeCode => Some("claude"),
        TargetId::OpenCode => Some("opencode"),
        TargetId::Codex => Some("codex"),
        TargetId::GrokBuild => Some("grok"),
        _ => None,
    }
}

fn find_program(name: &str) -> Option<PathBuf> {
    crate::env::find_program(name)
}

/// The VS Code-style editors detection reads `product.json` from.
#[derive(Clone, Copy)]
enum Editor {
    Vscode,
    VscodeInsiders,
    Cursor,
}

impl Editor {
    fn command(self) -> &'static str {
        match self {
            Self::Vscode => "code",
            Self::VscodeInsiders => "code-insiders",
            Self::Cursor => "cursor",
        }
    }

    /// Where the per-user and per-machine Windows installers put the editor.
    #[cfg(windows)]
    fn windows_programs(self) -> Vec<PathBuf> {
        let (folder, exe) = match self {
            Self::Vscode => ("Microsoft VS Code", "Code.exe"),
            Self::VscodeInsiders => ("Microsoft VS Code Insiders", "Code - Insiders.exe"),
            Self::Cursor => ("cursor", "Cursor.exe"),
        };
        let mut programs = Vec::new();
        if let Some(local) = dirs::data_local_dir() {
            programs.push(local.join("Programs").join(folder).join(exe));
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            programs.push(PathBuf::from(program_files).join(folder).join(exe));
        }
        if matches!(self, Self::Cursor) {
            for folder in [
                dirs::data_local_dir().map(|p| p.join("Programs")),
                std::env::var_os("ProgramFiles").map(PathBuf::from),
            ]
            .into_iter()
            .flatten()
            {
                programs.push(folder.join("Grok Build").join("Grok Build.exe"));
            }
        }
        programs
    }
}

/// The editor's programs that exist here: its installer locations on
/// Windows, then its command on PATH (resolved through symlinks, so
/// `/usr/bin/code` leads to `/usr/share/code`).
fn editor_programs(editor: Editor) -> Vec<PathBuf> {
    #[cfg(windows)]
    let mut programs = editor
        .windows_programs()
        .into_iter()
        .filter(|program| program.is_file())
        .collect::<Vec<_>>();
    #[cfg(not(windows))]
    let mut programs = Vec::new();
    if let Some(program) = find_program(editor.command()) {
        programs.push(fs::canonicalize(&program).unwrap_or(program));
    }
    programs
}

/// The folder of a VS Code-style app that holds `resources/app`.
fn editor_root(program: &Path) -> Option<&Path> {
    let folder = program.parent()?;
    if folder.ends_with("bin") {
        folder.parent()
    } else {
        Some(folder)
    }
}

fn found(version: Option<String>) -> Detection {
    Detection {
        detected: true,
        version,
        message: None,
        inconclusive: false,
    }
}

/// The Microsoft Store (MSIX) build or the Squirrel build winget still
/// installs on Windows; the beta package or its settings folder on Linux.
fn detect_claude_desktop(home: Option<&Path>) -> Detection {
    if let Some(package) = msix_package(CLAUDE_DESKTOP_MSIX) {
        return found(msix_version(&package));
    }
    if cfg!(windows) {
        let squirrel = dirs::data_local_dir().map(|local| local.join("AnthropicClaude"));
        return match squirrel.filter(|root| root.join("claude.exe").is_file()) {
            Some(root) => found(newest_squirrel_version(&root)),
            None => NOT_DETECTED,
        };
    }
    let configured = home.is_some_and(|home| home.join(".config/Claude").is_dir());
    if configured || find_program("claude-desktop").is_some() {
        found(None)
    } else {
        NOT_DETECTED
    }
}

/// Squirrel keeps each version in `app-<version>` until it cleans up, so the
/// first folder listed can be an old one.
fn newest_squirrel_version(root: &Path) -> Option<String> {
    read_child_paths(root)
        .into_iter()
        .filter(|path| path.is_dir())
        .filter_map(|path| {
            path.file_name()?
                .to_str()?
                .strip_prefix("app-")
                .map(str::to_string)
        })
        .max_by_key(|version| {
            version
                .split('.')
                .map(|part| part.parse::<u64>().unwrap_or(0))
                .collect::<Vec<_>>()
        })
}

/// The ChatGPT app with Codex, whose package is still named `OpenAI.Codex`.
/// ChatGPT Classic, which has no Codex mode, is another package.
const CHATGPT_MSIX: &str = "OpenAI.Codex_2p2nqsd0c76g0";

/// Only the ChatGPT app with Codex counts, and only on Windows.
fn detect_chatgpt() -> Detection {
    msix_package(CHATGPT_MSIX).map_or(NOT_DETECTED, |package| found(msix_version(&package)))
}

#[cfg(windows)]
fn msix_package_full_names() -> Vec<String> {
    const MSIX_REPOSITORY: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(MSIX_REPOSITORY)
        .map(|key| key.enum_keys().flatten().collect())
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn msix_package_full_names() -> Vec<String> {
    Vec::new()
}

/// The registered package of an MSIX family, as its full name.
fn msix_package(family: &str) -> Option<String> {
    msix_full_name(&msix_package_full_names(), family).map(str::to_string)
}

/// A family is `<name>_<publisher>`; a registered full name is
/// `<name>_<version>_<arch>__<publisher>`.
fn msix_full_name<'a>(full_names: &'a [String], family: &str) -> Option<&'a str> {
    let (name, publisher) = family.rsplit_once('_')?;
    let suffix = format!("__{publisher}");
    full_names.iter().map(String::as_str).find(|full| {
        full.strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('_'))
            && full.ends_with(&suffix)
    })
}

/// The version in an MSIX package's full name.
fn msix_version(full_name: &str) -> Option<String> {
    full_name.split('_').nth(1).map(str::to_string)
}

/// `pi` is a common word, so a command alone is not proof: pi creates
/// `~/.pi/agent` on its first run. The folder without the command is what an
/// uninstall leaves. The command only supplies the version.
fn detect_pi(home: Option<&Path>, program: Option<&Path>) -> Detection {
    match program {
        Some(program) if home.is_some_and(|home| home.join(".pi").join("agent").is_dir()) => {
            Detection {
                detected: true,
                inconclusive: false,
                message: None,
                ..detect_program(program, TargetId::Pi)
            }
        }
        _ => NOT_DETECTED,
    }
}

/// AWS's Copilot CLI is also called `copilot`; GitHub's says
/// `GitHub Copilot CLI 1.0.88.`
fn github_copilot_cli(detection: Detection) -> Detection {
    // No version means the probe timed out, which says nothing against it.
    let other = detection
        .version
        .as_deref()
        .is_some_and(|version| !version.starts_with("GitHub Copilot CLI"));
    if detection.detected && other {
        return NOT_DETECTED;
    }
    detection
}

/// Cursor counts with its `product.json`, which a leftover folder lacks.
fn detect_cursor(program: &Path) -> Option<Detection> {
    let product = find_vscode_like_product_json(editor_root(program)?)?;
    Some(found(read_json_string_field(&product, "version")))
}

fn find_vscode_like_product_json(root: &Path) -> Option<PathBuf> {
    [root.join("resources/app/product.json")]
        .into_iter()
        .find(|path| path.is_file())
        .or_else(|| {
            // Windows installs now keep the app in a versioned folder: <root>\<commit>\resources\app.
            fs::read_dir(root)
                .ok()?
                .flatten()
                .map(|entry| entry.path().join("resources/app/product.json"))
                .find(|path| path.is_file())
        })
}

fn read_json_string_field(path: &Path, field: &str) -> Option<String> {
    let value = serde_json::from_slice::<serde_json::Value>(&fs::read(path).ok()?).ok()?;
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn detect_jetbrains_copilot() -> Option<Detection> {
    let home = dirs::home_dir()?;
    detect_jetbrains_copilot_from(&jetbrains_app_roots(&home), &jetbrains_config_roots(&home))
}

/// VS Code now ships Copilot Chat built in; older installs have it as a user
/// extension, which counts only while the editor is installed.
fn detect_vscode_copilot_at(program: &Path, extensions: &Path) -> Option<Detection> {
    let product = find_vscode_like_product_json(editor_root(program)?)?;
    let builtin = product
        .parent()
        .map(|app| app.join("extensions/copilot"))
        .filter(|dir| dir.join("package.json").is_file());
    builtin
        .or_else(|| first_dir_with_prefix(extensions, "github.copilot"))
        .map(|dir| found(read_json_string_field(&dir.join("package.json"), "version")))
}

fn detect_jetbrains_copilot_from(
    app_roots: &[PathBuf],
    config_roots: &[PathBuf],
) -> Option<Detection> {
    for app in app_roots {
        let Some(data_directory) = jetbrains_data_directory_name(app) else {
            continue;
        };
        for config_root in config_roots {
            let config_dir = config_root.join(&data_directory);
            if let Some(plugin) = jetbrains_copilot_plugin(&config_dir) {
                return Some(Detection {
                    detected: true,
                    version: read_json_string_field(&plugin.join("package.json"), "version"),
                    message: None,
                    inconclusive: false,
                });
            }
        }
    }
    None
}

fn jetbrains_data_directory_name(app_root: &Path) -> Option<String> {
    read_json_string_field(&find_jetbrains_product_info(app_root)?, "dataDirectoryName")
}

fn find_jetbrains_product_info(app_root: &Path) -> Option<PathBuf> {
    [
        app_root.join("Contents/Resources/product-info.json"),
        app_root.join("product-info.json"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

fn jetbrains_copilot_plugin(config_dir: &Path) -> Option<PathBuf> {
    let plugins = config_dir.join("plugins");
    first_dir_with_prefix(&plugins, "github-copilot")
        .or_else(|| first_dir_with_prefix(&plugins, "copilot-intellij"))
}

fn jetbrains_app_roots(home: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for search in jetbrains_app_search_roots(home) {
        roots.extend(jetbrains_apps_in(&search));
    }
    roots.extend(toolbox_ide_roots(&home.join(toolbox_apps_relative())));
    roots.sort();
    roots.dedup();
    roots
}

fn jetbrains_app_search_roots(home: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            roots.push(PathBuf::from(program_files).join("JetBrains"));
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles(x86)") {
            roots.push(PathBuf::from(program_files).join("JetBrains"));
        }
        if let Some(local) = dirs::data_local_dir() {
            roots.push(local.join("Programs"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        roots.push(PathBuf::from("/opt"));
        roots.push(home.join(".local/share"));
    }
    #[cfg(target_os = "macos")]
    {
        roots.push(PathBuf::from("/Applications"));
        roots.push(home.join("Applications"));
    }
    let _ = home;
    roots
}

fn toolbox_apps_relative() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        PathBuf::from("AppData/Local/JetBrains/Toolbox/apps")
    }
    #[cfg(target_os = "linux")]
    {
        PathBuf::from(".local/share/JetBrains/Toolbox/apps")
    }
    #[cfg(target_os = "macos")]
    {
        PathBuf::from("Library/Application Support/JetBrains/Toolbox/apps")
    }
}

fn jetbrains_apps_in(search_root: &Path) -> Vec<PathBuf> {
    read_child_paths(search_root)
        .into_iter()
        .filter(|path| find_jetbrains_product_info(path).is_some())
        .collect()
}

fn toolbox_ide_roots(toolbox_apps: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for product in read_child_paths(toolbox_apps) {
        for channel in read_child_paths(&product) {
            for build in read_child_paths(&channel) {
                if find_jetbrains_product_info(&build).is_some() {
                    roots.push(build);
                    continue;
                }
                roots.extend(jetbrains_apps_in(&build));
            }
        }
    }
    roots
}

fn read_child_paths(parent: &Path) -> Vec<PathBuf> {
    fs::read_dir(parent)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect()
}

fn jetbrains_config_roots(home: &Path) -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let _ = home;
        dirs::config_dir()
            .map(|config| vec![config.join("JetBrains")])
            .unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    {
        vec![
            home.join(".config/JetBrains"),
            home.join(".local/share/JetBrains"),
        ]
    }
    #[cfg(target_os = "macos")]
    {
        vec![home.join("Library/Application Support/JetBrains")]
    }
}

fn first_dir_with_prefix(parent: &Path, prefix: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(parent).ok()?;
    let prefix = prefix.to_ascii_lowercase();
    entries.flatten().map(|entry| entry.path()).find(|path| {
        path.is_dir()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.to_ascii_lowercase().starts_with(&prefix))
    })
}

/// A program that isn't there, or, on Windows, one this agent may not start,
/// such as a copy inside another app's MSIX package: not installed for us.
fn is_missing_program_error(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("no such file")
        || error.contains("not found")
        || error.contains("cannot find the file")
        || error.contains("cannot find the path")
        || error.contains("the system cannot find")
        || (cfg!(windows) && error.contains("(os error 5)"))
}

/// Runs `<program> --version`. The program's own folder goes first on PATH:
/// an npm command is a script that needs the `node` installed beside it.
fn detect_program(program: &Path, target: TargetId) -> Detection {
    let mut command = process::command(program);
    command.arg("--version");
    if let Some(folder) = program.parent() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        if let Ok(path) = std::env::join_paths(
            std::iter::once(folder.to_path_buf()).chain(std::env::split_paths(&path)),
        ) {
            command.env("PATH", path);
        }
    }
    match process::run(
        command,
        &format!("{} detection", target.display_name()),
        DETECTION_TIMEOUT,
    ) {
        Ok(output) if output.status.success() => found(
            first_nonempty_line(&output.stdout).or_else(|| first_nonempty_line(&output.stderr)),
        ),
        Ok(_) => NOT_DETECTED,
        Err(error) if is_missing_program_error(&error) => NOT_DETECTED,
        // The program is there: under antivirus its first start can outlast
        // the probe, which must not make the app vanish until the next one.
        Err(error) if error.contains("timed out") => found(None),
        Err(error) => Detection {
            detected: false,
            version: None,
            message: Some(error),
            inconclusive: true,
        },
    }
}

/// The saved profiles, or the previous copy when the current file is missing
/// or unusable. Profiles only record what detection found, so when neither
/// copy is usable the app starts empty and detection rebuilds them. The flag
/// is true when the current file needs rewriting.
fn read_configured(paths: &SystemPaths) -> (BTreeMap<TargetId, AgentProfile>, bool) {
    match crate::state::kv_get::<serde_json::Value>(paths, KV_NAME) {
        Ok(Some(value)) => match parse_profiles(value) {
            Ok(profiles) => (profiles, false),
            Err(error) => {
                eprintln!("Agent Plugins ignored its unusable agent profiles: {error}");
                (BTreeMap::new(), true)
            }
        },
        Ok(None) => (BTreeMap::new(), true),
        Err(error) => {
            eprintln!("Agent Plugins could not read its agent profiles: {error}");
            (BTreeMap::new(), true)
        }
    }
}

fn parse_profiles(value: serde_json::Value) -> Result<BTreeMap<TargetId, AgentProfile>, String> {
    let file = serde_json::from_value::<StoredProfilesFile>(value)
        .map_err(|error| format!("Could not parse the agent profiles: {error}."))?;
    if file.version != PROFILES_VERSION {
        return Err("The agent profiles use an unsupported version.".to_string());
    }
    let mut profiles = BTreeMap::new();
    for profile in file.profiles {
        let Ok(profile) = serde_json::from_value::<AgentProfile>(profile) else {
            continue;
        };
        if profile.scopes == ["user"] && !profile.dialect_id.is_empty() {
            profiles.entry(profile.target_id).or_insert(profile);
        }
    }
    Ok(profiles)
}

fn materialize(configured: &BTreeMap<TargetId, AgentProfile>) -> Vec<AgentProfile> {
    TargetId::ALL
        .into_iter()
        .map(|target| {
            configured
                .get(&target)
                .cloned()
                .unwrap_or_else(|| AgentProfile::disabled(target))
        })
        .collect()
}

fn merge_detected_defaults(
    mut configured: BTreeMap<TargetId, AgentProfile>,
    detected: &[TargetId],
    inconclusive: &[TargetId],
) -> (BTreeMap<TargetId, AgentProfile>, bool) {
    let mut changed = false;
    for target in TargetId::ALL {
        let should_enable = detected.contains(&target);
        match configured.entry(target) {
            std::collections::btree_map::Entry::Vacant(entry) if should_enable => {
                entry.insert(AgentProfile {
                    target_id: target,
                    enabled: true,
                    scopes: vec!["user".to_string()],
                    dialect_id: target.current_dialect(),
                });
                changed = true;
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let profile = entry.get_mut();
                // The adapters block a dialect they do not recognize, and a
                // stored one only ever lags behind this build.
                if profile.dialect_id != target.current_dialect() {
                    profile.dialect_id = target.current_dialect();
                    changed = true;
                }
                if profile.enabled != should_enable && !inconclusive.contains(&target) {
                    profile.enabled = should_enable;
                    changed = true;
                }
            }
            _ => {}
        }
    }
    (configured, changed)
}

fn first_nonempty_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

pub(crate) fn write(paths: &SystemPaths, profiles: &[AgentProfile]) -> Result<(), String> {
    let file = ProfilesFile {
        version: PROFILES_VERSION,
        profiles: profiles.to_vec(),
    };
    crate::state::kv_set(paths, KV_NAME, &file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;

    fn paths(root: &Path) -> SystemPaths {
        SystemPaths {
            home: root.join("home"),
            config: root.join("config"),
            data: root.join("data"),
            local_data: root.join("local-data"),
            cache: root.join("cache"),
        }
    }

    #[test]
    fn profiles_default_disabled_and_persist_explicit_selection() {
        let root = tempfile::tempdir().expect("root");
        let paths = paths(root.path());
        let initial = read(&paths);
        assert_eq!(initial.len(), TargetId::ALL.len());
        assert!(initial.iter().all(|profile| !profile.enabled));
        set_enabled(&paths, TargetId::Codex, true).expect("enable");
        let reloaded = read(&paths);
        assert!(reloaded
            .iter()
            .any(|profile| profile.target_id == TargetId::Codex && profile.enabled));
        assert!(reloaded
            .iter()
            .filter(|profile| profile.target_id != TargetId::Codex)
            .all(|profile| !profile.enabled));
    }

    #[test]
    fn detected_agents_are_configured_and_undetected_agents_are_not() {
        let configured = BTreeMap::from([(
            TargetId::Codex,
            AgentProfile {
                target_id: TargetId::Codex,
                enabled: false,
                scopes: vec!["user".to_string()],
                dialect_id: TargetId::Codex.current_dialect(),
            },
        )]);
        let (next, changed) =
            merge_detected_defaults(configured, &[TargetId::Cursor, TargetId::Codex], &[]);
        assert!(changed);
        assert!(next[&TargetId::Cursor].enabled);
        assert!(next[&TargetId::Codex].enabled);
        let (after_loss, lost) = merge_detected_defaults(next, &[TargetId::Cursor], &[]);
        assert!(lost);
        assert!(after_loss[&TargetId::Cursor].enabled);
        assert!(!after_loss[&TargetId::Codex].enabled);
    }

    fn profile(target_id: TargetId, enabled: bool, dialect_id: &str) -> AgentProfile {
        AgentProfile {
            target_id,
            enabled,
            scopes: vec!["user".to_string()],
            dialect_id: dialect_id.to_string(),
        }
    }

    #[test]
    fn a_failed_probe_keeps_the_agent_as_it_was() {
        let configured = BTreeMap::from([(
            TargetId::Codex,
            profile(TargetId::Codex, true, &TargetId::Codex.current_dialect()),
        )]);
        let (kept, changed) = merge_detected_defaults(configured, &[], &[TargetId::Codex]);
        assert!(!changed);
        assert!(kept[&TargetId::Codex].enabled);
        let (lost, changed) = merge_detected_defaults(kept, &[], &[]);
        assert!(changed);
        assert!(!lost[&TargetId::Codex].enabled);
    }

    #[test]
    fn merging_refreshes_a_stale_dialect() {
        let configured = BTreeMap::from([(
            TargetId::ClaudeDesktop,
            profile(TargetId::ClaudeDesktop, true, "claude-desktop-2026-08"),
        )]);
        let (next, changed) = merge_detected_defaults(configured, &[TargetId::ClaudeDesktop], &[]);
        assert!(changed);
        assert_eq!(
            next[&TargetId::ClaudeDesktop].dialect_id,
            TargetId::ClaudeDesktop.current_dialect()
        );
    }

    #[test]
    fn damaged_profiles_fall_back_to_detection() {
        let root = tempfile::tempdir().expect("root");
        let paths = paths(root.path());
        set_enabled(&paths, TargetId::Codex, true).expect("write");
        crate::state::kv_set(&paths, KV_NAME, "not profiles").expect("damage");
        assert!(read(&paths).iter().all(|profile| !profile.enabled));
        apply_detections(&paths, &BTreeMap::new());
        assert!(crate::state::kv_get::<serde_json::Value>(&paths, KV_NAME)
            .expect("read")
            .is_some_and(|value| value.get("profiles").is_some()));
    }

    fn write_vscode_like_product_json(root: &Path, version: &str) {
        let path = root.join("resources/app/product.json");
        fs::create_dir_all(path.parent().expect("parent")).expect("product dir");
        fs::write(&path, format!(r#"{{"version":"{version}"}}"#)).expect("product");
    }

    fn write_jetbrains_product_info(root: &Path, data_directory: &str) {
        let path = root.join("Contents/Resources/product-info.json");
        fs::create_dir_all(path.parent().expect("parent")).expect("product info dir");
        fs::write(
            &path,
            format!(r#"{{"dataDirectoryName":"{data_directory}","version":"2026.1"}}"#),
        )
        .expect("product info");
    }

    #[test]
    fn cursor_detection_requires_product_json() {
        let root = tempfile::tempdir().expect("root");
        let empty = root.path().join("cursor");
        fs::create_dir_all(&empty).expect("empty app");
        let program = empty.join("Cursor.exe");
        assert!(detect_cursor(&program).is_none());
        write_vscode_like_product_json(&empty, "3.15.6");
        let detection = detect_cursor(&program).expect("detected");
        assert!(detection.detected);
        assert_eq!(detection.version.as_deref(), Some("3.15.6"));
    }

    #[test]
    fn vscode_copilot_ignores_leftover_extensions_without_the_editor() {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let extensions = home.join(".vscode/extensions/github.copilot-1.372.0");
        fs::create_dir_all(&extensions).expect("extension");
        fs::write(extensions.join("package.json"), r#"{"version":"1.372.0"}"#).expect("manifest");
        let missing_app = root.path().join("code");
        let code = missing_app.join("bin/code");
        let extensions = home.join(".vscode/extensions");
        assert!(detect_vscode_copilot_at(&code, &extensions).is_none());
        write_vscode_like_product_json(&missing_app, "1.128.0");
        let detection = detect_vscode_copilot_at(&code, &extensions).expect("detected");
        assert!(detection.detected);
        assert_eq!(detection.version.as_deref(), Some("1.372.0"));
    }

    #[test]
    fn vscode_copilot_built_in_to_a_versioned_windows_install_is_detected() {
        // The layout VS Code 1.1xx installs on Windows: <root>\<commit>\resources\app, Copilot Chat built in.
        let root = tempfile::tempdir().expect("root");
        let app = root
            .path()
            .join("Microsoft VS Code/04c0d99f4f/resources/app");
        fs::create_dir_all(app.join("extensions/copilot")).expect("built-in extension");
        fs::write(app.join("product.json"), r#"{"version":"1.130.0"}"#).expect("product");
        fs::write(
            app.join("extensions/copilot/package.json"),
            r#"{"name":"copilot-chat","publisher":"GitHub","version":"0.67.0"}"#,
        )
        .expect("manifest");
        let detection = detect_vscode_copilot_at(
            &root.path().join("Microsoft VS Code/Code.exe"),
            &root.path().join("home/.vscode/extensions"),
        )
        .expect("detected");
        assert_eq!(detection.version.as_deref(), Some("0.67.0"));
    }

    #[test]
    fn jetbrains_copilot_ignores_plugins_from_older_ide_versions() {
        let root = tempfile::tempdir().expect("root");
        let app = root.path().join("CLion.app");
        write_jetbrains_product_info(&app, "CLion2026.1");
        let config = root.path().join("JetBrains");
        fs::create_dir_all(config.join("CLion2024.3/plugins/github-copilot-intellij"))
            .expect("leftover plugin");
        fs::create_dir_all(config.join("CLion2026.1/plugins/idea-vim")).expect("current plugins");
        assert!(detect_jetbrains_copilot_from(
            std::slice::from_ref(&app),
            std::slice::from_ref(&config)
        )
        .is_none());
        fs::create_dir_all(config.join("CLion2026.1/plugins/github-copilot-intellij"))
            .expect("current plugin");
        let detection = detect_jetbrains_copilot_from(
            std::slice::from_ref(&app),
            std::slice::from_ref(&config),
        )
        .expect("detected current plugin");
        assert!(detection.detected);
    }

    #[test]
    fn first_dir_with_prefix_matches_vscode_style_extension_folders() {
        let root = tempfile::tempdir().expect("root");
        fs::create_dir_all(root.path().join("github.copilot-1.372.0")).expect("extension");
        fs::create_dir_all(root.path().join("other.ext-1.0.0")).expect("other");
        assert_eq!(
            first_dir_with_prefix(root.path(), "github.copilot")
                .expect("found")
                .file_name()
                .and_then(|name| name.to_str()),
            Some("github.copilot-1.372.0")
        );
        assert_eq!(first_dir_with_prefix(root.path(), "missing"), None);
    }

    #[test]
    fn product_json_version_is_read_from_the_version_field() {
        let root = tempfile::tempdir().expect("root");
        let path = root.path().join("product.json");
        fs::write(&path, r#"{"nameShort":"Cursor","version":"3.15.6"}"#).expect("product");
        assert_eq!(
            read_json_string_field(&path, "version").as_deref(),
            Some("3.15.6")
        );
        fs::write(&path, r#"{"nameShort":"Cursor"}"#).expect("product");
        assert_eq!(read_json_string_field(&path, "version"), None);
    }

    #[test]
    fn version_output_uses_the_first_nonempty_line() {
        assert_eq!(
            first_nonempty_line(b"\n  3.15.6\na1f686\narm64\n").as_deref(),
            Some("3.15.6")
        );
        assert_eq!(first_nonempty_line(b"\n\n"), None);
    }

    #[test]
    fn target_ids_serialize_to_the_stable_wire_contract() {
        let serialized = TargetId::ALL
            .into_iter()
            .map(|target| serde_json::to_value(target).expect("serialize target"))
            .collect::<Vec<_>>();
        assert_eq!(
            serialized,
            [
                "claude-desktop",
                "cursor",
                "grok-build",
                "github-copilot",
                "claude-code",
                "opencode",
                "pi",
                "codex",
                "chatgpt"
            ]
            .into_iter()
            .map(serde_json::Value::from)
            .collect::<Vec<_>>()
        );
    }

    #[test]
    fn windows_missing_program_errors_are_not_surfaced_as_detection_failures() {
        assert!(is_missing_program_error(
            "codex detection: could not start the process: The system cannot find the file specified. (os error 2)"
        ));
        assert!(is_missing_program_error("No such file or directory"));
        assert!(!is_missing_program_error("timed out after 3 seconds"));
        // A program inside another app's MSIX package.
        assert_eq!(
            is_missing_program_error(
                "Codex detection: could not start the process: Access is denied. (os error 5)"
            ),
            cfg!(windows)
        );
    }

    #[test]
    fn squirrel_claude_reports_its_newest_version() {
        let root = tempfile::tempdir().expect("root");
        for version in ["app-1.9.0", "app-1.10.2", "app-1.10.10"] {
            fs::create_dir_all(root.path().join(version)).expect("app dir");
        }
        fs::write(root.path().join("app-9.9.9.log"), b"").expect("file");
        assert_eq!(
            newest_squirrel_version(root.path()).as_deref(),
            Some("1.10.10")
        );
    }

    #[test]
    fn pi_needs_both_its_agent_folder_and_its_command() {
        let root = tempfile::tempdir().expect("root");
        // Its `--version` fails, which only costs the version.
        let pi = root.path().join("pi");
        assert!(!detect_pi(None, Some(&pi)).detected);
        assert!(!detect_pi(Some(root.path()), Some(&pi)).detected);
        fs::create_dir_all(root.path().join(".pi/agent")).expect("pi folder");
        assert!(!detect_pi(Some(root.path()), None).detected);
        let detection = detect_pi(Some(root.path()), Some(&pi));
        assert!(detection.detected && !detection.inconclusive);
    }

    #[test]
    fn only_github_copilot_cli_counts_as_copilot() {
        assert!(github_copilot_cli(found(Some("GitHub Copilot CLI 1.0.88.".into()))).detected);
        assert!(!github_copilot_cli(found(Some("copilot version: v1.34.0".into()))).detected);
        // Found, but too slow to say its version.
        assert!(github_copilot_cli(found(None)).detected);
        let failed = Detection {
            detected: false,
            version: None,
            message: Some("access denied".into()),
            inconclusive: true,
        };
        assert!(github_copilot_cli(failed).inconclusive);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_too_slow_to_say_its_version_still_counts() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("root");
        let program = root.path().join("opencode");
        fs::write(&program, "#!/bin/sh\nsleep 10\n").expect("script");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("mode");
        let detection = detect_program(&program, TargetId::OpenCode);
        assert!(detection.detected && !detection.inconclusive);
        assert_eq!(detection.version, None);
    }

    #[test]
    fn a_target_takes_its_first_detected_app_then_an_inconclusive_one() {
        let unsure = |message: &str| Detection {
            detected: false,
            version: None,
            message: Some(message.into()),
            inconclusive: true,
        };
        let detection =
            first_detected([NOT_DETECTED, unsure("first"), found(Some("1.0".into()))].into_iter());
        assert_eq!(detection.version.as_deref(), Some("1.0"));
        let detection =
            first_detected([NOT_DETECTED, unsure("first"), unsure("second")].into_iter());
        assert!(!detection.detected && detection.inconclusive);
        assert_eq!(detection.message.as_deref(), Some("first"));
        assert!(!first_detected(std::iter::empty()).detected);
    }

    #[test]
    fn a_retired_app_in_the_profiles_is_dropped_not_fatal() {
        let profiles = parse_profiles(serde_json::json!({"version":1,"profiles":[
            {"targetId":"m365-copilot","enabled":true,"scopes":["user"],"dialectId":"m365-copilot-2026-09"},
            {"targetId":"cursor","enabled":true,"scopes":["user"],"dialectId":"cursor-2026-08"}]}))
        .expect("read");
        assert_eq!(
            profiles.keys().copied().collect::<Vec<_>>(),
            [TargetId::Cursor]
        );
    }

    #[test]
    fn mcp_capable_targets_pin_the_december_bridge_dialect() {
        assert_eq!(TargetId::Chatgpt.current_dialect(), "chatgpt-2026-12");
        assert_eq!(
            TargetId::ClaudeDesktop.current_dialect(),
            "claude-desktop-2026-12"
        );
        assert_eq!(TargetId::Cursor.current_dialect(), "cursor-2026-12");
        assert_eq!(TargetId::GrokBuild.current_dialect(), "grok-build-2026-12");
        assert_eq!(
            TargetId::GithubCopilot.current_dialect(),
            "github-copilot-2026-12"
        );
        assert_eq!(
            TargetId::ClaudeCode.current_dialect(),
            "claude-code-2026-12"
        );
        assert_eq!(TargetId::OpenCode.current_dialect(), "opencode-2026-12");
        assert_eq!(TargetId::Codex.current_dialect(), "codex-2026-12");
        assert_eq!(TargetId::Pi.current_dialect(), "pi-2026-09");
    }
}
