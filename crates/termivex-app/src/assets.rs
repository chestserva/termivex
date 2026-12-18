//! Composite GPUI `AssetSource` serving the Termivex logo, official AI harness brand
//! icons (full-color RGBA PNGs), and all Lucide SVG icons.

use gpui_kit::assets::AllAssets;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

const LOGO_PNG_128: &[u8] = include_bytes!("../../../assets/icons/128x128.png");

const AGENT_CLAUDE_PNG: &[u8] = include_bytes!("../../../assets/agents/claude-code.png");
const AGENT_CODEX_PNG: &[u8] = include_bytes!("../../../assets/agents/codex.png");
const AGENT_OPENCODE_PNG: &[u8] = include_bytes!("../../../assets/agents/opencode.png");
const AGENT_PI_PNG: &[u8] = include_bytes!("../../../assets/agents/pi.png");
const AGENT_OMP_PNG: &[u8] = include_bytes!("../../../assets/agents/omp.png");
const AGENT_ANTIGRAVITY_PNG: &[u8] = include_bytes!("../../../assets/agents/antigravity-cli.png");

#[derive(Clone, Copy, Default)]
pub struct TermivexAssets;

impl AssetSource for TermivexAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let embedded = match path {
            "termivex/logo.png" => Some(LOGO_PNG_128),
            "agents/claude-code.png" => Some(AGENT_CLAUDE_PNG),
            "agents/codex.png" => Some(AGENT_CODEX_PNG),
            "agents/opencode.png" => Some(AGENT_OPENCODE_PNG),
            "agents/pi.png" => Some(AGENT_PI_PNG),
            "agents/omp.png" => Some(AGENT_OMP_PNG),
            "agents/antigravity-cli.png" => Some(AGENT_ANTIGRAVITY_PNG),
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
