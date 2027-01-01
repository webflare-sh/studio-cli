use crate::cli::ThemeCommand;
use crate::config::RemoteConfig;
use crate::diagnostics::{self, Diagnostic};
use crate::renderer::artifact;
use crate::theme;

pub(crate) fn run(
    command: ThemeCommand,
    config: Option<impl FnOnce() -> Result<RemoteConfig, Diagnostic>>,
    json: bool,
) -> Result<(), Diagnostic> {
    match command {
        ThemeCommand::Init {
            dir,
            name,
            template,
            no_input,
            force,
        } => {
            let report = theme::init(dir, name, template, no_input || json, force)?;
            diagnostics::success("init", report, json)
        }
        ThemeCommand::Validate { path, previous } => {
            let report = theme::validate(&path, previous.as_deref())?;
            diagnostics::success("validation", report, json)
        }
        ThemeCommand::Dev(options) => theme::dev::run(options, json),
        ThemeCommand::Types { path, out } => theme::types::run(&path, out.as_deref(), json),
        ThemeCommand::Push(args) => theme::push::run(args, config, json),
        ThemeCommand::Schema => diagnostics::write_stdout(artifact::verified_schema()?.trim_end()),
        _ => {
            if let Some(resolve) = config {
                resolve()?;
            }
            Err(Diagnostic::not_implemented())
        }
    }
}
