//! What went wrong, sorted by what the app can do next. Internals report
//! plain `String`s; this classifies them with the markers the modules that
//! write them export, for the window and for the command line's exit status.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FailureKind {
    /// A server could not be reached at all.
    Offline,
    /// Another app holds a file Agent Plugins needs.
    Locked,
    /// Trying again later can work without anyone doing anything.
    Retryable,
    /// A person has to decide or fix something first.
    NeedsUser,
    /// Agent Plugins itself failed.
    Bug,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Failure {
    pub(crate) kind: FailureKind,
    /// The first sentence of the error.
    pub(crate) message: String,
    /// Everything after the first sentence, when there is more.
    pub(crate) detail: Option<String>,
}

impl From<String> for Failure {
    fn from(text: String) -> Self {
        let kind = classify(&text);
        let (message, detail) = split_first_sentence(&text);
        Self {
            kind,
            message,
            detail,
        }
    }
}

fn classify(text: &str) -> FailureKind {
    use crate::executor::{LOCAL_CHANGES, UNDO_PENDING, UNDO_RUNNING};
    // A refusal to touch a person's edits, or a ledger only a newer version
    // may change, stays the person's call whatever caused it underneath.
    if text.contains(LOCAL_CHANGES) || text.contains(crate::ledger::NEWER_LEDGER_MESSAGE) {
        FailureKind::NeedsUser
    } else if text.contains(crate::application::WORKER_FAILED) && text.contains("panicked") {
        FailureKind::Bug
    } else if crate::fs_retry::is_locked(text) {
        FailureKind::Locked
    } else if crate::artifact::is_connect_failure(text) {
        FailureKind::Offline
    } else if crate::artifact::is_transient(text)
        || text.contains(UNDO_PENDING)
        || text.contains(UNDO_RUNNING)
    {
        FailureKind::Retryable
    } else {
        FailureKind::NeedsUser
    }
}

/// Splits at the first full stop followed by white space.
fn split_first_sentence(text: &str) -> (String, Option<String>) {
    let text = text.trim();
    let end = text
        .char_indices()
        .zip(text.chars().skip(1))
        .find(|((_, current), next)| *current == '.' && next.is_whitespace())
        .map(|((index, _), _)| index + 1);
    match end {
        Some(end) if !text[end..].trim().is_empty() => (
            text[..end].to_string(),
            Some(text[end..].trim().to_string()),
        ),
        _ => (text.to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(text: &str) -> FailureKind {
        Failure::from(text.to_string()).kind
    }

    #[test]
    fn classifies_by_the_owning_modules_markers() {
        let cases = [
            (
                "Could not connect to https://repo.example.com/a.zip: dns error",
                FailureKind::Offline,
            ),
            ("https://repo.example.com/a.zip timed out.", FailureKind::Retryable),
            (
                "Could not download the source (HTTP 503): Service Unavailable",
                FailureKind::Retryable,
            ),
            (
                "Could not replace C:\\skills\\publish: another app is using it. Close that app, then try again.",
                FailureKind::Locked,
            ),
            (
                "The process cannot access the file because it is being used by another process. (os error 32)",
                FailureKind::Locked,
            ),
            (
                "review/publish contains local changes and cannot be replaced.",
                FailureKind::NeedsUser,
            ),
            (
                "review/publish could not be checked, so it cannot be removed. Claude Code uses a settings file that Agent Plugins could not read: C:\\x.json. Fix or remove that file, then try again.",
                FailureKind::NeedsUser,
            ),
            (crate::ledger::NEWER_LEDGER_MESSAGE, FailureKind::NeedsUser),
            (
                "An earlier change could not be undone yet: rename failed Close any app that is using these files. Agent Plugins tries again the next time it checks for updates.",
                FailureKind::Retryable,
            ),
            (
                "An earlier change is still being undone. Close any app that is using its files, then try again.",
                FailureKind::Retryable,
            ),
            (
                "Install worker failed: task 12 panicked with message \"oops\"",
                FailureKind::Bug,
            ),
            ("Unknown catalog item: review/nope", FailureKind::NeedsUser),
        ];
        for (text, expected) in cases {
            assert_eq!(kind(text), expected, "{text}");
        }
    }

    #[test]
    fn splits_the_first_sentence_from_the_rest() {
        let error = Failure::from(
            "An earlier change is still being undone. Close any app, then try again.".to_string(),
        );
        assert_eq!(error.message, "An earlier change is still being undone.");
        assert_eq!(
            error.detail.as_deref(),
            Some("Close any app, then try again.")
        );

        let single = Failure::from("C:\\Users\\sam\\.claude contains local changes.".to_string());
        assert_eq!(
            single.message,
            "C:\\Users\\sam\\.claude contains local changes."
        );
        assert_eq!(single.detail, None);
    }
}
