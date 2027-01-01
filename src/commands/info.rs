use std::fmt;

use serde::Serialize;

use crate::diagnostics::{self, Diagnostic};
use crate::renderer::artifact;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    version: &'static str,
    theme_api_version: u8,
    liquid_contract_version: u8,
    content_api_version: u8,
    manifest_version: u8,
    renderer_version: u8,
    conformance_digest: &'static str,
}

impl fmt::Display for Info {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "webflare-studio {}", self.version)?;
        writeln!(f, "Theme API v{}", self.theme_api_version)?;
        writeln!(f, "Liquid contract v{}", self.liquid_contract_version)?;
        writeln!(f, "Content API v{}", self.content_api_version)?;
        writeln!(f, "Manifest v{}", self.manifest_version)?;
        writeln!(f, "Renderer v{}", self.renderer_version)?;
        write!(f, "Conformance digest {}", self.conformance_digest)
    }
}

pub(crate) fn run(json: bool) -> Result<(), Diagnostic> {
    // Authenticate the embedded payload before advertising its pin, without starting a VM.
    artifact::verified_artifact()?;
    let info = Info {
        version: env!("CARGO_PKG_VERSION"),
        theme_api_version: artifact::THEME_API_VERSION,
        liquid_contract_version: artifact::LIQUID_CONTRACT_VERSION,
        content_api_version: artifact::CONTENT_API_VERSION,
        manifest_version: artifact::MANIFEST_VERSION,
        renderer_version: artifact::RENDERER_VERSION,
        conformance_digest: artifact::CONFORMANCE_DIGEST,
    };
    diagnostics::success("data", info, json)
}
