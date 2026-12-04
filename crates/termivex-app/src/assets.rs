//! Composite GPUI `AssetSource` serving the Termivex logo, AI harness SVG logos,
//! and all Lucide SVG icons.

use gpui_kit::assets::AllAssets;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

const LOGO_PNG_64: &[u8] = include_bytes!("../../../assets/icons/64x64.png");

const AGENT_CLAUDE_SVG: &[u8] = include_bytes!("../../../assets/agents/claude-code.svg");
const AGENT_CODEX_SVG: &[u8] = include_bytes!("../../../assets/agents/codex.svg");
const AGENT_OPENCODE_SVG: &[u8] = include_bytes!("../../../assets/agents/opencode.svg");
const AGENT_PI_SVG: &[u8] = include_bytes!("../../../assets/agents/pi.svg");
const AGENT_OMP_SVG: &[u8] = include_bytes!("../../../assets/agents/omp.svg");
const AGENT_ANTIGRAVITY_SVG: &[u8] = include_bytes!("../../../assets/agents/antigravity-cli.svg");

#[derive(Clone, Copy, Default)]
pub struct TermivexAssets;

impl AssetSource for TermivexAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let embedded = match path {
            "termivex/logo.png" => Some(LOGO_PNG_64),
            "agents/claude-code.svg" => Some(AGENT_CLAUDE_SVG),
            "agents/codex.svg" => Some(AGENT_CODEX_SVG),
            "agents/opencode.svg" => Some(AGENT_OPENCODE_SVG),
            "agents/pi.svg" => Some(AGENT_PI_SVG),
            "agents/omp.svg" => Some(AGENT_OMP_SVG),
            "agents/antigravity-cli.svg" => Some(AGENT_ANTIGRAVITY_SVG),
            _ => None,
        };
        if let Some(bytes) = embedded {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}
