//! Composite GPUI `AssetSource` serving both the real Termivex logo and all Lucide SVG icons.

use gpui_kit::assets::AllAssets;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

const LOGO_PNG_64: &[u8] = include_bytes!("../../../assets/icons/64x64.png");

#[derive(Clone, Copy, Default)]
pub struct TermivexAssets;

impl AssetSource for TermivexAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "termivex/logo.png" {
            return Ok(Some(Cow::Borrowed(LOGO_PNG_64)));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}
