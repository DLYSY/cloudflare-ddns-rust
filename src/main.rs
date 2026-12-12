mod initialize;
mod obj;
mod run;
mod setup;

use initialize::{load_conf, parse_args};
use setup::{install, uninstall};

fn main() -> Result<(), String> {
    match &*obj::ARGS {
        parse_args::Commands::Run {
            loops,
            datadir,
            stdout_only,
        } => {
            load_conf::Config::init(datadir)?;
            let _logger = obj::init_log(
                datadir,
                &load_conf::CONFIG.get().ok_or("CONFIG 未初始化")?.log_level,
                *stdout_only,
            )?;

            #[cfg(windows)]
            if *loops {
                match run::run_service_windows() {
                    Ok(_) => return Ok(()),
                    Err(e) => {
                        if e != "Use service control manager to start service" {
                            return Err(e.to_string());
                        }
                    }
                }
            }
            run::run(*loops)?;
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
