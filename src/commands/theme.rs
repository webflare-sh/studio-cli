use crate::cli::ThemeCommand;
use crate::config::RemoteConfig;
use crate::diagnostics::Diagnostic;

pub(crate) fn run(_command: ThemeCommand, _config: Option<RemoteConfig>) -> Result<(), Diagnostic> {
    Err(Diagnostic::not_implemented())
}
