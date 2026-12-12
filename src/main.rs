mod initialize;
mod obj;
mod run;
mod setup;

use clap::Parser;
use initialize::{load_conf, parse_args};
use setup::{install, uninstall};

fn main() -> Result<(), String> {
    match &parse_args::CliArgs::parse().command {
        parse_args::Commands::Run {
            loops,
            datadir,
            stdout_only,
        } => {
            let config = load_conf::Config::load(datadir)?;
            let _logger = obj::init_log(datadir, &config.log_level, *stdout_only)?;
            #[cfg(windows)]
            let config = std::sync::Arc::new(config);
            #[cfg(windows)]
            if *loops {
                match run::run_service_windows(&config) {
                    Ok(()) => return Ok(()),
                    Err("Use service control manager to start service") => (),
                    Err(e) => return Err(e.into()),
                }
            }
            run::run(&config, *loops)?;
        }
        parse_args::Commands::Install { component, datadir } => match component {
            parse_args::InstallComponents::Service => install::service(datadir)?,
            parse_args::InstallComponents::Schedule => install::schedule(datadir)?,
        },
        parse_args::Commands::Uninstall { component } => match component {
            parse_args::UninstallComponents::Service => uninstall::service()?,
            parse_args::UninstallComponents::Schedule => uninstall::schedule()?,
        },
    }
    Ok(())
}
