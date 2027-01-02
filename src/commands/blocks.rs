use crate::{
    api::{Action, blocks::Blocks},
    blocks::{self, Package},
    cli::BlockCommand,
    config::RemoteConfig,
    diagnostics::Diagnostic,
    theme::{dev, lifecycle::report},
};

pub(crate) fn run(
    command: BlockCommand,
    config: Option<impl FnOnce() -> Result<RemoteConfig, Diagnostic>>,
    json: bool,
) -> Result<(), Diagnostic> {
    let remote = || config.expect("remote command requires configuration")();
    match command {
        BlockCommand::Init {
            positional_key,
            key,
            name,
            dir,
            no_input,
        } => blocks::init(positional_key.or(key), name, dir, no_input || json, json),
        BlockCommand::Validate(files) => Package::build(files, None)?.show(json),
        BlockCommand::Dev {
            dir,
            port,
            locale,
            slot,
        } => dev::start(
            dev::DevOptions {
                path: dir,
                port,
                locale: Some(locale),
                ..Default::default()
            },
            Some(slot),
            json,
        ),
        BlockCommand::Push {
            tenant,
            files,
            promote,
            ..
        } => {
            let package = Package::build(files, Some(tenant))?;
            let config = remote()?;
            report(
                &config,
                Blocks::new(&config, tenant).push(package, promote)?,
                json,
            )
        }
        BlockCommand::List(page) => {
            let config = remote()?;
            report(
                &config,
                Blocks::new(&config, page.tenant).list(page, None)?,
                json,
            )
        }
        BlockCommand::Versions { page, key } => {
            let config = remote()?;
            report(
                &config,
                Blocks::new(&config, page.tenant).list(page, Some(&key))?,
                json,
            )
        }
        BlockCommand::Preview { target, host } => {
            let config = remote()?;
            report(
                &config,
                Blocks::new(&config, target.tenant).preview(target.release, &host)?,
                json,
            )
        }
        BlockCommand::Promote(target)
        | BlockCommand::Rollback(target)
        | BlockCommand::Deprecate(target) => {
            let action = match command {
                BlockCommand::Promote(_) => Action::Promote,
                BlockCommand::Rollback(_) => Action::Rollback,
                _ => Action::Deprecate,
            };
            let config = remote()?;
            report(
                &config,
                Blocks::new(&config, target.tenant).transition(target.release, action)?,
                json,
            )
        }
    }
}
