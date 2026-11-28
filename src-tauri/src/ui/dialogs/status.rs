use super::{Closed, Dialog};
use crate::agent_profiles::AgentProfileState;
use crate::app_state::{AppState, MarketplaceIdentity};
use crate::preflight::{CheckStatus, PreflightCheck, PreflightReport, Remediation};
use crate::ui::connectivity::format_epoch;
use crate::ui::status::{detection_unsure, plural};
use crate::ui::store::{serious_problems, Store};
use crate::ui::theme::{self, Tone};
use crate::ui::widgets::{dialog_actions, Button, DialogFrame, Disclosure};
use crate::ui::workspace::Workspace;
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, ScrollHandle, SharedString, WeakEntity, Window,
};

const GROUP_ORDER: [&str; 5] = ["auth", "server", "host", "agents", "dependencies"];

/// Ordered so the first check that ran supplies the summary line when
/// nothing failed.
const AUTH_CHECKS: [&str; 3] = ["auth.identity", "auth.ticket", "host.domain"];
const SERVER_CHECKS: [&str; 7] = [
    "server.health",
    "host.serverUrl",
    "host.dns",
    "host.tls",
    "server.clientVersion",
    "host.clock",
    "host.proxy",
];

fn group_title(group: &str) -> &str {
    match group {
        "host" => "Windows host",
        "auth" => "Authentication",
        "server" => "Marketplace server",
        "agents" => "Agents",
        "dependencies" => "Dependencies",
        other => other,
    }
}

fn check_tone(status: CheckStatus) -> Tone {
    match status {
        CheckStatus::Ok => Tone::Green,
        CheckStatus::Warn => Tone::Amber,
        CheckStatus::Fail => Tone::Red,
        CheckStatus::Skipped => Tone::Gray,
    }
}

fn check_label(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Ok => "OK",
        CheckStatus::Warn => "Warning",
        CheckStatus::Fail => "Failed",
        CheckStatus::Skipped => "Skipped",
    }
}

fn action_label(action: &str) -> String {
    match action {
        "update" => "Update Agent Plugins".to_string(),
        "sync" => "Refresh".to_string(),
        "showDrift" => "Show modified packages".to_string(),
        "installPublishSkill" => "Install the publish skill".to_string(),
        other => other.to_string(),
    }
}

/// The failure to show for one summary row, and the line to show when
/// nothing failed.
fn summarize<'a>(
    report: Option<&'a PreflightReport>,
    ids: &[&str],
    fallback: String,
) -> (Option<&'a PreflightCheck>, String) {
    let checks = ids
        .iter()
        .filter_map(|id| report?.checks.iter().find(|check| check.id == *id))
        .collect::<Vec<_>>();
    if let Some(problem) = checks
        .iter()
        .find(|check| check.status == CheckStatus::Fail)
    {
        return (Some(problem), problem.detail.clone());
    }
    match checks.first() {
        Some(primary) if !primary.detail.is_empty() => (None, primary.detail.clone()),
        _ => (None, fallback),
    }
}

fn agent_summary(profile: &AgentProfileState) -> String {
    match &profile.detected_version {
        Some(version) => format!("{} {version}", profile.display_name),
        None => profile.display_name.clone(),
    }
}

fn headline(report: Option<&PreflightReport>) -> String {
    let Some(report) = report else {
        return "Diagnostics have not run on this machine yet.".to_string();
    };
    let failed = serious_problems(Some(report)).len();
    if failed == 0 {
        return "Windows sign-in, the marketplace server, and the agents on this machine are working.".to_string();
    }
    let blocked = if report.blocked {
        " Agent Plugins can't install or update packages until this is fixed."
    } else {
        ""
    };
    format!("{failed} check{} failed.{blocked}", plural(failed))
}

fn checks_summary(report: Option<&PreflightReport>) -> String {
    let checks = report.map_or(&[][..], |report| report.checks.as_slice());
    let warnings = checks
        .iter()
        .filter(|check| check.status == CheckStatus::Warn)
        .count();
    if warnings == 0 {
        format!("All checks ({})", checks.len())
    } else {
        format!(
            "All checks ({}, {warnings} warning{})",
            checks.len(),
            plural(warnings)
        )
    }
}

fn agents_line(profiles: &[AgentProfileState]) -> String {
    let detected = profiles
        .iter()
        .filter(|profile| profile.detected)
        .collect::<Vec<_>>();
    let unsure = profiles
        .iter()
        .filter(|profile| detection_unsure(profile))
        .collect::<Vec<_>>();
    if !detected.is_empty() {
        detected
            .iter()
            .map(|profile| agent_summary(profile))
            .collect::<Vec<_>>()
            .join(", ")
    } else if !unsure.is_empty() {
        format!(
            "Couldn't check {} just now. Agent Plugins will check again.",
            unsure
                .iter()
                .map(|profile| profile.display_name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else {
        "No supported AI app was found. Install GitHub Copilot, Cursor, or Claude (Claude Code or Claude Desktop), or another supported app such as OpenCode, pi, Codex, ChatGPT, or Grok Build, then refresh.".to_string()
    }
}

/// Where skills go, for the apps that take a folder. An app that takes none
/// (Claude Desktop) explains itself in Agent details, not in this list.
fn skill_folders(profiles: &[AgentProfileState]) -> Option<String> {
    let mut folders: Vec<&str> = Vec::new();
    for profile in profiles.iter().filter(|profile| profile.detected) {
        let folder = profile.skill_directory.as_str();
        if !folder.starts_with("None:") && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    (!folders.is_empty()).then(|| format!("Skills go to {}.", folders.join(" and ")))
}

/// The preflight summary, agent details, and full check list.
pub(crate) struct StatusDialog {
    store: Entity<Store>,
    workspace: WeakEntity<Workspace>,
    agents_open: bool,
    checks_open: bool,
    advanced_open: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl StatusDialog {
    pub(crate) fn new(
        store: Entity<Store>,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        // What the last run said belongs to that visit of the dialog.
        cx.on_release(|this, cx| {
            this.store
                .update(cx, |store, cx| store.clear_diagnostics(cx))
        })
        .detach();
        Self {
            store,
            workspace,
            agents_open: false,
            checks_open: false,
            advanced_open: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn remedy(
        &self,
        key: SharedString,
        check: &PreflightCheck,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let note = |text: String| {
            div()
                .text_size(theme::TEXT_XS)
                .text_color(theme::muted())
                .child(text)
                .into_any_element()
        };
        match &check.remediation {
            None => Vec::new(),
            Some(Remediation::AutoFixed) => vec![note("Fixed automatically.".to_string())],
            Some(Remediation::Manual { text }) => vec![note(text.clone())],
            Some(Remediation::Action { action }) => {
                let action = action.clone();
                vec![
                    Button::new(gpui::ElementId::Name(key), action_label(&action))
                        .small()
                        .soft()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let action = action.clone();
                            this.workspace
                                .update(cx, |workspace, cx| {
                                    workspace.handle_status_action(&action, window, cx)
                                })
                                .ok();
                        }))
                        .into_any_element(),
                ]
            }
        }
    }

    fn summary_row(
        &self,
        label: String,
        detail: String,
        problem: Option<&PreflightCheck>,
        extra: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let key: SharedString = format!("remedy-{label}").into();
        div()
            .flex()
            .items_start()
            .gap_3()
            .child(
                div()
                    .flex_none()
                    .w(px(152.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(3.))
                    .child(
                        div()
                            .when(problem.is_some(), |this| this.text_color(Tone::Red.text()))
                            .child(detail),
                    )
                    .children(
                        problem
                            .map(|check| self.remedy(key, check, cx))
                            .unwrap_or_default(),
                    )
                    .children(extra.map(|text| {
                        div()
                            .text_size(theme::TEXT_XS)
                            .text_color(theme::muted())
                            .child(text)
                    })),
            )
    }

    fn summary(&self, state: Option<&AppState>, cx: &mut Context<Self>) -> impl IntoElement {
        let report = state.and_then(|state| state.preflight.as_ref());
        let identity: Option<&MarketplaceIdentity> =
            state.and_then(|state| state.identity.as_ref());
        let profiles = state.map_or(&[][..], |state| state.agent_profiles.as_slice());
        let (auth_problem, auth_detail) = summarize(
            report,
            &AUTH_CHECKS,
            identity.map_or_else(
                || "Not signed in.".to_string(),
                |identity| format!("{} (namespace {})", identity.account, identity.namespace),
            ),
        );
        let (server_problem, server_detail) = summarize(
            report,
            &SERVER_CHECKS,
            state
                .and_then(|state| state.marketplace_url.clone())
                .unwrap_or_else(|| "No marketplace is configured.".to_string()),
        );
        let elsewhere = serious_problems(report)
            .into_iter()
            .filter(|check| {
                !AUTH_CHECKS.contains(&check.id.as_str())
                    && !SERVER_CHECKS.contains(&check.id.as_str())
            })
            .collect::<Vec<_>>();
        let auth_mode = report
            .filter(|_| auth_problem.is_none())
            .map(|report| report.auth_mode.clone());
        div()
            .mt_4()
            .mb_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.summary_row(
                "Windows sign-in".to_string(),
                auth_detail,
                auth_problem,
                auth_mode,
                cx,
            ))
            .child(self.summary_row(
                "Marketplace server".to_string(),
                server_detail,
                server_problem,
                None,
                cx,
            ))
            .child(self.summary_row(
                "Agents".to_string(),
                agents_line(profiles),
                None,
                skill_folders(profiles),
                cx,
            ))
            .children(elsewhere.iter().map(|check| {
                self.summary_row(
                    check.title.clone(),
                    check.detail.clone(),
                    Some(check),
                    None,
                    cx,
                )
            }))
    }

    fn agent_details(profiles: &[AgentProfileState]) -> impl IntoElement {
        div()
            .pt_2()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(profiles.iter().map(|profile| {
                let missing = if profile.detected {
                    ""
                } else if detection_unsure(profile) {
                    " — couldn't check just now"
                } else {
                    " — not installed"
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(format!("{}{missing}", agent_summary(profile)))
                    .when(profile.detected, |this| {
                        this.child(
                            div()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::muted())
                                .child(format!(
                                    "Skills {} {}. Verify: {} Reload: {}",
                                    if profile.skill_directory_shared {
                                        "shared at"
                                    } else {
                                        "at"
                                    },
                                    profile.skill_directory,
                                    profile.verification_guidance,
                                    profile.reload_guidance
                                )),
                        )
                    })
                    .children(profile.detection_message.as_ref().map(|message| {
                        div()
                            .text_size(theme::TEXT_XS)
                            .text_color(Tone::Amber.text())
                            .child(message.clone())
                    }))
            }))
    }

    fn check_list(
        &self,
        report: Option<&PreflightReport>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let checks = report.map_or(&[][..], |report| report.checks.as_slice());
        let mut groups: Vec<&str> = Vec::new();
        for check in checks {
            if !groups.contains(&check.group.as_str()) {
                groups.push(&check.group);
            }
        }
        groups.sort_by_key(|group| {
            GROUP_ORDER
                .iter()
                .position(|known| known == group)
                .map_or(-1, |index| index as i32)
        });
        div()
            .pt_2()
            .flex()
            .flex_col()
            .gap_3()
            .children(groups.into_iter().map(|group| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(group_title(group).to_string()),
                    )
                    .children(
                        checks
                            .iter()
                            .filter(|check| check.group == group)
                            .map(|check| {
                                let key: SharedString = format!("check-{}", check.id).into();
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(64.))
                                            .text_size(theme::TEXT_XS)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(check_tone(check.status).text())
                                            .child(check_label(check.status)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .items_start()
                                            .gap(px(2.))
                                            .child(format!(
                                                "{}{}",
                                                check.title,
                                                if check.blocking { " · blocking" } else { "" }
                                            ))
                                            .when(!check.detail.is_empty(), |this| {
                                                this.child(
                                                    div()
                                                        .text_size(theme::TEXT_XS)
                                                        .text_color(theme::muted())
                                                        .child(check.detail.clone()),
                                                )
                                            })
                                            .children(self.remedy(key, check, cx)),
                                    )
                            }),
                    )
            }))
    }
}

/// A section that opens under a line, set off from the one above.
fn section(disclosure: Disclosure, content: Option<AnyElement>) -> impl IntoElement {
    div()
        .py(px(10.))
        .border_t_1()
        .border_color(theme::border())
        .child(disclosure)
        .children(content)
}

impl EventEmitter<Closed> for StatusDialog {}

impl Focusable for StatusDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for StatusDialog {}

impl Render for StatusDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let state = store.state().cloned();
        let state = state.as_deref();
        let running = store.preflight_running();
        let resetting = store.resetting();
        let diagnostics = store.diagnostics().cloned();
        let report = state.and_then(|state| state.preflight.as_ref());
        let profiles = state.map_or(&[][..], |state| state.agent_profiles.as_slice());
        let log_path = state.and_then(|state| state.log_path.clone());
        let ran = report.map_or_else(
            || "not run yet".to_string(),
            |report| format_epoch(report.started_at_epoch_seconds),
        );
        let agents = Disclosure::new("agents", self.agents_open, "Agent details").on_toggle(
            cx.listener(|this, open: &bool, _, cx| {
                this.agents_open = *open;
                cx.notify();
            }),
        );
        let checks = Disclosure::new("checks", self.checks_open, checks_summary(report)).on_toggle(
            cx.listener(|this, open: &bool, _, cx| {
                this.checks_open = *open;
                cx.notify();
            }),
        );
        let advanced = Disclosure::new("advanced", self.advanced_open, "Advanced").on_toggle(
            cx.listener(|this, open: &bool, _, cx| {
                this.advanced_open = *open;
                cx.notify();
            }),
        );
        let advanced_body = self.advanced_open.then(|| {
            div()
                .pt_2()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(theme::TEXT_XS)
                        .text_color(theme::muted())
                        .child("Sources are where skills come from; the marketplace adds its own. Reset uninstalls everything Agent Plugins installed and clears its data."),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Button::new("sources", "Manage sources…").small().soft().on_click(cx.listener(
                            |this, _, window, cx| {
                                this.workspace
                                    .update(cx, |workspace, cx| workspace.open_sources(window, cx))
                                    .ok();
                            },
                        )))
                        .children(log_path.map(|path| {
                            Button::new("log", "Open log").small().soft().on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let path = path.clone();
                                    this.workspace
                                        .update(cx, |workspace, cx| workspace.reveal_path(&path, cx))
                                        .ok();
                                },
                            ))
                        }))
                        .child(
                            Button::new("reset", "Reset…")
                                .small()
                                .soft()
                                .tone(Tone::Red)
                                .loading(resetting)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.emit(Closed);
                                    this.workspace
                                        .update(cx, |workspace, cx| workspace.reset_app(window, cx))
                                        .ok();
                                })),
                        ),
                )
                .into_any_element()
        });

        div().track_focus(&self.focus).child(
            DialogFrame::new("System status", &self.scroll)
                .width(px(640.))
                .description(headline(report))
                .child(self.summary(state, cx))
                .child(section(
                    agents,
                    self.agents_open
                        .then(|| Self::agent_details(profiles).into_any_element()),
                ))
                .child(section(
                    checks,
                    self.checks_open
                        .then(|| self.check_list(report, cx).into_any_element()),
                ))
                .child(section(advanced, advanced_body))
                .footer(
                    dialog_actions()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .min_w_0()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::muted())
                                .child(format!("Last checked {ran}"))
                                .when(running, |this| this.child("Running checks…"))
                                .children(diagnostics.filter(|_| !running).map(|diagnostics| {
                                    div()
                                        .text_color(diagnostics.tone.text())
                                        .child(diagnostics.message)
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .gap_2()
                                .child(
                                    Button::new("rerun", "Run diagnostics")
                                        .soft()
                                        .loading(running)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.store
                                                .update(cx, |store, cx| store.rerun_preflight(cx));
                                        })),
                                )
                                .child(
                                    Button::new("close", "Close")
                                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                                ),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::sample;

    #[test]
    fn the_summary_leads_with_what_failed() {
        let state = sample::state();
        let report = state.preflight.as_ref();
        assert_eq!(headline(report), "1 check failed.");
        assert_eq!(
            headline(None),
            "Diagnostics have not run on this machine yet."
        );
        let (problem, detail) = summarize(report, &SERVER_CHECKS, "fallback".to_string());
        assert_eq!(
            problem.map(|check| check.id.as_str()),
            Some("server.health")
        );
        assert_eq!(detail, "Could not reach marketplace.ragsdale.dev.");
        // No sign-in check ran, so the row says who is signed in.
        let (problem, detail) = summarize(
            report,
            &AUTH_CHECKS,
            "CORP\\sam (namespace sam)".to_string(),
        );
        assert!(problem.is_none());
        assert_eq!(detail, "CORP\\sam (namespace sam)");
        assert_eq!(checks_summary(report), "All checks (2)");
    }

    #[test]
    fn says_which_apps_are_here_and_where_their_skills_go() {
        let state = sample::state();
        assert_eq!(agents_line(&state.agent_profiles), "Claude Desktop 1.2.3");
        assert_eq!(
            skill_folders(&state.agent_profiles).as_deref(),
            Some("Skills go to C:\\Users\\sam\\.claude\\skills.")
        );
        let mut none = state.agent_profiles.clone();
        for profile in &mut none {
            profile.detected = false;
        }
        assert!(agents_line(&none).starts_with("No supported AI app was found."));
        assert_eq!(skill_folders(&none), None);
        none[0].detection_message = Some("Timed out.".to_string());
        assert_eq!(
            agents_line(&none),
            "Couldn't check Claude Desktop just now. Agent Plugins will check again."
        );
    }
}
