use crate::cli::ThemeCommand;
use crate::config::RemoteConfig;
use crate::diagnostics::{self, Diagnostic};
use crate::renderer::artifact;
use crate::theme;

pub(crate) fn run(
    command: ThemeCommand,
    _config: Option<RemoteConfig>,
    json: bool,
) -> Result<(), Diagnostic> {
    match command {
        ThemeCommand::Validate { path, previous } => {
            let report = theme::validate(&path, previous.as_deref())?;
            diagnostics::success("validation", report, json)
        }
        ThemeCommand::Dev(options) => theme::dev::run(options, json),
        ThemeCommand::Schema => diagnostics::write_stdout(artifact::verified_schema()?.trim_end()),
        _ => Err(Diagnostic::not_implemented()),
    }
}
