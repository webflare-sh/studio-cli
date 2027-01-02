use crate::api::Action;
use crate::cli::ThemeCommand;
use crate::config::RemoteConfig;
use crate::diagnostics::{self, Diagnostic};
use crate::renderer::artifact;
use crate::theme::{self, lifecycle};

pub(crate) fn run(
    command: ThemeCommand,
    config: Option<impl FnOnce() -> Result<RemoteConfig, Diagnostic>>,
    json: bool,
) -> Result<(), Diagnostic> {
    let remote = || config.expect("remote command requires configuration")();
    match command {
        ThemeCommand::Init {
            positional_name,
            dir,
            name,
            template,
            no_input,
            force,
        } => {
            let name = positional_name.or(name);
            let report = theme::init(dir, name, template, no_input || json, force)?;
            diagnostics::success("init", report, json)
        }
        ThemeCommand::Validate { path, previous } => {
            let report = theme::validate(&path, previous.as_deref())?;
            diagnostics::success("validation", report, json)
        }
        ThemeCommand::Dev(options) => theme::dev::run(options, json),
        ThemeCommand::Types { path, out } => theme::types::run(&path, out.as_deref(), json),
        ThemeCommand::Push(args) => theme::push::run(args, remote, json),
        ThemeCommand::Schema => diagnostics::write_stdout(artifact::verified_schema()?.trim_end()),
        ThemeCommand::Versions(args) => lifecycle::versions(args, remote()?, json),
        ThemeCommand::Preview(args) => lifecycle::preview(args, remote()?, json),
        ThemeCommand::Promote(args) => {
            lifecycle::transition(args, Action::Promote, remote()?, json)
        }
        ThemeCommand::Rollback(args) => {
            lifecycle::transition(args, Action::Rollback, remote()?, json)
        }
        ThemeCommand::Deprecate(args) => {
            lifecycle::transition(args, Action::Deprecate, remote()?, json)
        }
    }
}
