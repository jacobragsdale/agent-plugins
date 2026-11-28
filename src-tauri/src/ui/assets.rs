//! The handful of icons the window draws, compiled into the executable.

use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

pub(crate) const CHECK: &str = "icons/check.svg";
pub(crate) const CHEVRON_DOWN: &str = "icons/chevron-down.svg";
pub(crate) const CHEVRON_RIGHT: &str = "icons/chevron-right.svg";
pub(crate) const CLOSE: &str = "icons/close.svg";
pub(crate) const SEARCH: &str = "icons/search.svg";
pub(crate) const SPINNER: &str = "icons/spinner.svg";

const ICONS: [(&str, &[u8]); 6] = [
    (CHECK, include_bytes!("../../assets/icons/check.svg")),
    (
        CHEVRON_DOWN,
        include_bytes!("../../assets/icons/chevron-down.svg"),
    ),
    (
        CHEVRON_RIGHT,
        include_bytes!("../../assets/icons/chevron-right.svg"),
    ),
    (CLOSE, include_bytes!("../../assets/icons/close.svg")),
    (SEARCH, include_bytes!("../../assets/icons/search.svg")),
    (SPINNER, include_bytes!("../../assets/icons/spinner.svg")),
];

pub(crate) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::new_static(name))
            .collect())
    }
}
