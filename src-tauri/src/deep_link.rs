//! `agent-plugins://` links, which the marketplace portal's Install buttons
//! open. A link names a catalog item and nothing else: the app always asks in
//! its own window before it changes anything, because any web page can open
//! one.

pub(crate) const SCHEME: &str = "agent-plugins";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeepLinkKind {
    /// Install a package or bundle, or one component of a package.
    Install,
    /// Bring the window forward, scrolled to the item.
    Open,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DeepLink {
    pub(crate) kind: DeepLinkKind,
    pub(crate) namespace: String,
    pub(crate) id: String,
    pub(crate) component: Option<String>,
}

/// Reads `agent-plugins://install/<ns>/<id>[/<component>]` or
/// `agent-plugins://open/<ns>/<id>`. Anything else, including percent-encoding,
/// a query, or a fragment, is refused rather than guessed at.
pub(crate) fn parse(url: &str) -> Option<DeepLink> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case(SCHEME)
        || rest
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || "%?#@:\\".contains(ch))
    {
        return None;
    }
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let segments = rest.split('/').collect::<Vec<_>>();
    let (kind, namespace, id, component) = match segments.as_slice() {
        [verb, namespace, id] => (*verb, *namespace, *id, None),
        [verb, namespace, id, component] if verb.eq_ignore_ascii_case("install") => {
            (*verb, *namespace, *id, Some(*component))
        }
        _ => return None,
    };
    let kind = if kind.eq_ignore_ascii_case("install") {
        DeepLinkKind::Install
    } else if kind.eq_ignore_ascii_case("open") {
        DeepLinkKind::Open
    } else {
        return None;
    };
    crate::manifest::validate_source_id(namespace).ok()?;
    crate::manifest::validate_package_id(id, "package").ok()?;
    if let Some(component) = component {
        crate::manifest::validate_package_id(component, "component").ok()?;
    }
    Some(DeepLink {
        kind,
        namespace: namespace.to_string(),
        id: id.to_string(),
        component: component.map(str::to_string),
    })
}

/// True when `arg` is meant as a link, valid or not, so the command line hands
/// it to the window instead of calling it an unknown command.
pub(crate) fn looks_like_link(arg: &str) -> bool {
    arg.get(..SCHEME.len() + 1)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&format!("{SCHEME}:")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(kind: DeepLinkKind, namespace: &str, id: &str, component: Option<&str>) -> DeepLink {
        DeepLink {
            kind,
            namespace: namespace.to_string(),
            id: id.to_string(),
            component: component.map(str::to_string),
        }
    }

    #[test]
    fn reads_install_and_open_links() {
        use DeepLinkKind::{Install, Open};
        assert_eq!(
            parse("agent-plugins://install/data-team/review"),
            Some(link(Install, "data-team", "review", None))
        );
        assert_eq!(
            parse("agent-plugins://install/jacob/tools/sql-style/"),
            Some(link(Install, "jacob", "tools", Some("sql-style")))
        );
        assert_eq!(
            parse("Agent-Plugins://OPEN/jacob/review"),
            Some(link(Open, "jacob", "review", None))
        );
    }

    #[test]
    fn refuses_anything_else() {
        for url in [
            "https://install/jacob/review",
            "agent-plugins:install/jacob/review",
            "agent-plugins://install/jacob",
            "agent-plugins://open/jacob/review/extra",
            "agent-plugins://install/jacob/review/a/b",
            "agent-plugins://remove/jacob/review",
            "agent-plugins://install/Jacob/review",
            "agent-plugins://install/j/review",
            "agent-plugins://install/jacob/re--view",
            "agent-plugins://install/jacob/%72eview",
            "agent-plugins://install/jacob/review?approve=1",
            "agent-plugins://install/jacob/review#x",
            "agent-plugins://user@install/jacob/review",
            "agent-plugins://install:80/jacob/review",
            "agent-plugins://install/jacob\\review",
            "agent-plugins://install/jacob/review ",
            "agent-plugins://install//review",
            "agent-plugins://install/jacob/review//",
        ] {
            assert_eq!(parse(url), None, "{url}");
        }
        assert!(looks_like_link("AGENT-PLUGINS://nonsense"));
        assert!(!looks_like_link("--background"));
        assert!(!looks_like_link("agent"));
    }
}
