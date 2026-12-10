//! Bundled fonts and icons, compiled into the binary.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};

use super::ShellError;

pub(super) mod embedded {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/embedded.rs"));
}

/// Serves the bundled fonts and icons (compiled into the binary).
#[derive(Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(embedded::FILES
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        Ok(embedded::FILES
            .iter()
            .filter(|(p, _)| p.starts_with(&prefix))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

pub(super) fn register_fonts(cx: &mut App) -> Result<(), ShellError> {
    let fonts: Vec<Cow<'static, [u8]>> = embedded::FILES
        .iter()
        .filter(|(p, _)| p.starts_with("fonts/"))
        .map(|(_, b)| Cow::Borrowed(*b))
        .collect();
    cx.text_system()
        .add_fonts(fonts)
        .map_err(|e| ShellError::Fonts(e.to_string()))
}
