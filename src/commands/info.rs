use std::fmt;

use serde::Serialize;

use crate::diagnostics::{self, Diagnostic};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    version: &'static str,
    theme_api_version: u8,
    liquid_contract_version: u8,
    content_api_version: u8,
    manifest_version: u8,
}

impl fmt::Display for Info {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "webflare-studio {}", self.version)?;
        writeln!(f, "Theme API v{}", self.theme_api_version)?;
        writeln!(f, "Liquid contract v{}", self.liquid_contract_version)?;
        writeln!(f, "Content API v{}", self.content_api_version)?;
        write!(f, "Manifest v{}", self.manifest_version)
    }
}

pub(crate) fn run(json: bool) -> Result<(), Diagnostic> {
    let info = Info {
        version: env!("CARGO_PKG_VERSION"),
        theme_api_version: 1,
        liquid_contract_version: 1,
        content_api_version: 4,
        manifest_version: 1,
    };
    diagnostics::success(info, json)
}
