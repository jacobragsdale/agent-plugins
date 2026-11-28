//! A failure as the window shows it: one plain sentence, with the raw text a
//! click away for whoever has to fix it.

use crate::failure::{Failure, FailureKind};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Problem {
    /// `None` for a failure the window words itself, such as a batch that
    /// partly failed.
    pub(crate) kind: Option<FailureKind>,
    pub(crate) summary: String,
    pub(crate) detail: Option<String>,
}

const SOMETHING_WENT_WRONG: &str = "Something went wrong.";

impl Problem {
    /// Reads an error from the application layer. `context` names what failed
    /// in plain words ("Couldn't install Python standards."), and comes first.
    pub(crate) fn new(error: String, context: Option<&str>) -> Self {
        let Failure {
            kind,
            message,
            detail,
        } = Failure::from(error);
        let joined = |message: &str| match context {
            Some(context) => format!("{context} {message}"),
            None => message.to_string(),
        };
        if kind == FailureKind::Bug {
            return Self {
                kind: Some(kind),
                summary: joined(SOMETHING_WENT_WRONG),
                detail: Some(match detail {
                    Some(detail) => format!("{message}\n{detail}"),
                    None => message,
                }),
            };
        }
        Self {
            kind: Some(kind),
            summary: joined(&message),
            detail,
        }
    }

    pub(crate) fn because(context: &str, error: String) -> Self {
        Self::new(error, Some(context))
    }

    pub(crate) fn response(&self) -> Response {
        response(self.kind)
    }

    /// After the retry also failed: the message plus what the person can do,
    /// such as closing the app that holds the file.
    pub(crate) fn explained_after_retry(mut self, app_names: &[String]) -> Self {
        if self.response() != Response::Retry {
            return self;
        }
        let names = |text: &str| {
            app_names
                .iter()
                .find(|name| text.contains(name.as_str()))
                .cloned()
        };
        let app = names(&self.summary).or_else(|| self.detail.as_deref().and_then(names));
        let advice = match app {
            Some(app) => format!("Close {app} and try again."),
            None if self.kind == Some(FailureKind::Locked) => {
                "Another program is using these files. Close it, then try again.".to_string()
            }
            None => "Try again in a moment.".to_string(),
        };
        self.summary = format!("{} {advice}", self.summary);
        self
    }
}

/// What the window does with a failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Response {
    /// Feeds the offline banner instead of a red error.
    Offline,
    /// Tries a person's action once more on its own.
    Retry,
    /// Puts the message on screen.
    Show,
}

pub(crate) fn response(kind: Option<FailureKind>) -> Response {
    match kind {
        Some(FailureKind::Offline) => Response::Offline,
        Some(FailureKind::Locked | FailureKind::Retryable) => Response::Retry,
        Some(FailureKind::NeedsUser | FailureKind::Bug) | None => Response::Show,
    }
}

/// Whether trying the same thing again in a moment can work on its own.
pub(crate) fn worth_retrying(error: &str) -> bool {
    response(Some(Failure::from(error.to_string()).kind)) == Response::Retry
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCKED: &str = "Could not replace C:\\skills\\publish: another app is using it. Close that app, then try again.";

    #[test]
    fn puts_what_failed_first_and_the_rest_behind_details() {
        let offline = Problem::because(
            "Couldn't check your sources for updates.",
            "Could not connect to https://repo.example.com/a.zip: dns error. Check the network."
                .to_string(),
        );
        assert_eq!(offline.kind, Some(FailureKind::Offline));
        assert_eq!(
            offline.summary,
            "Couldn't check your sources for updates. Could not connect to https://repo.example.com/a.zip: dns error."
        );
        assert_eq!(offline.detail.as_deref(), Some("Check the network."));

        let plain = Problem::new("Unknown catalog item: review/nope".to_string(), None);
        assert_eq!(plain.summary, "Unknown catalog item: review/nope");
        assert_eq!(plain.detail, None);
    }

    #[test]
    fn shows_a_bug_as_something_went_wrong_with_the_text_behind_details() {
        let bug = Problem::because(
            "Couldn't install Publish.",
            "Install worker failed: task 12 panicked with message \"oops\". At planner.rs."
                .to_string(),
        );
        assert_eq!(bug.kind, Some(FailureKind::Bug));
        assert_eq!(
            bug.summary,
            "Couldn't install Publish. Something went wrong."
        );
        assert_eq!(
            bug.detail.as_deref(),
            Some("Install worker failed: task 12 panicked with message \"oops\".\nAt planner.rs.")
        );
    }

    #[test]
    fn maps_each_kind_to_what_the_window_does() {
        assert_eq!(response(Some(FailureKind::Offline)), Response::Offline);
        assert_eq!(response(Some(FailureKind::Locked)), Response::Retry);
        assert_eq!(response(Some(FailureKind::Retryable)), Response::Retry);
        assert_eq!(response(Some(FailureKind::NeedsUser)), Response::Show);
        assert_eq!(response(Some(FailureKind::Bug)), Response::Show);
        assert_eq!(response(None), Response::Show);
        assert!(worth_retrying(LOCKED));
        assert!(worth_retrying("https://repo.example.com/a.zip timed out."));
        assert!(!worth_retrying("Unknown catalog item: review/nope"));
        assert!(!worth_retrying(
            "Could not connect to https://repo.example.com/a.zip: dns error"
        ));
    }

    #[test]
    fn tells_the_person_which_app_to_close_when_the_message_names_one() {
        let apps = ["Claude Desktop".to_string(), "ChatGPT".to_string()];
        let named = Problem::because(
            "Couldn't install Publish.",
            "Claude Desktop holds its settings file: another app is using it.".to_string(),
        )
        .explained_after_retry(&apps);
        assert_eq!(
            named.summary,
            "Couldn't install Publish. Claude Desktop holds its settings file: another app is using it. Close Claude Desktop and try again."
        );

        let unnamed = Problem::new(LOCKED.to_string(), None).explained_after_retry(&[]);
        assert!(unnamed
            .summary
            .ends_with("Another program is using these files. Close it, then try again."));

        let slow = Problem::new(
            "https://repo.example.com/a.zip timed out.".to_string(),
            None,
        )
        .explained_after_retry(&[]);
        assert_eq!(
            slow.summary,
            "https://repo.example.com/a.zip timed out. Try again in a moment."
        );

        let needs_user = Problem::new("Sign in first.".to_string(), None);
        assert_eq!(needs_user.clone().explained_after_retry(&apps), needs_user);
    }
}
