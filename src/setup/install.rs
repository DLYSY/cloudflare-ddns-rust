use anyhow::anyhow;
use std::env::current_exe;
use std::path::PathBuf;
use std::process::Command;

#[cfg(windows)]
pub fn service(datadir: &PathBuf) -> Result<(), String> {
    let service_command = format!(
        "\"{}\" run --loops --datadir \"{}\"",
        current_exe().unwrap().display(),
        datadir.to_string_lossy()
    );

    Command::new("sc")
        .args([
            "create",
            "CloudflareDDNS",
            "start=delayed-auto",
            "binPath=",
            &service_command,
        ])
        .status()
        .map_err(|e| format!("创建服务失败，回溯错误：{e}"))?
        .success()
        .then(|| ())
        .ok_or("创建服务失败，请检查是否有管理员权限")?;
    Ok(())
}
#[cfg(unix)]
pub fn service(datadir: &PathBuf) -> anyhow::Result<()> {
    use super::linux_env::Initer;
    use tera::{Context, Tera};

    match Initer::detect() {
        Some(Initer::Systemd) => {
            let mut context = Context::new();
            context.insert("current_exe", &current_exe().unwrap());
            context.insert("datadir", datadir);

            std::fs::write(
                "/etc/systemd/system/cloudflareddns.service",
                Tera::one_off(include_str!("systemd.service"), &context, true)?,
            )
            .map_err(|e| anyhow!("{e}\nPlease run as root!"))?;
            
            println!("\nSuccessfully installed as OpenRC service.\n");
            println!("next step:");
            println!("run 'rc-service cloudflareddns start' to start service");
            println!("run 'rc-update add cloudflareddns' to start service on boot");
            return Ok(());
        }
        Some(Initer::OpenRc) => {
            let mut context = Context::new();
            context.insert("current_exe", &current_exe().unwrap());
            context.insert("datadir", datadir);

            std::fs::write(
                "/etc/init.d/cloudflareddns",
                Tera::one_off(include_str!("openrc.sh"), &context, true)?,
            )
            .map_err(|e| anyhow!("{e}\nPlease run as root!"))?;
            
            println!("\nSuccessfully installed as OpenRC service.\n");
            println!("next step:");
            println!("run 'rc-service cloudflareddns start' to start service");
            println!("run 'rc-update add cloudflareddns' to start service on boot");
            return Ok(());
        }
        None => {
            return Err(anyhow!(
                "Seems neither Systemd nor OpenRC, please use schedule mode instead."
            ));
        }
    }
}

#[cfg(windows)]
pub fn schedule(datadir: &PathBuf) -> Result<(), String> {
    let schedule_command = format!(
        "\"{}\" run --datadir \"{}\"",
        current_exe().unwrap().display(),
        datadir.display()
    );

    Command::new("schtasks")
        .args([
            "/create",
            "/tn",
            "CloudflareDDNS",
            "/sc",
            "MINUTE",
            "/mo",
            "2",
            "/tr",
            &schedule_command,
            "/ru",
            "System",
        ])
        .status()
        .map_err(|e| format!("创建计划任务失败，回溯错误：{e}"))?
        .success()
        .then(|| ())
        .ok_or("创建计划任务失败，请检查是否有管理员权限")?;
    Ok(())
}

#[cfg(unix)]
pub fn schedule(datadir: &PathBuf) -> anyhow::Result<()> {
    use super::linux_env::Scheduler;
    use tera::{Context, Tera};

    match Scheduler::detect() {
        Some(Scheduler::Systemd) => {
            let mut context = Context::new();
            context.insert("current_exe", &current_exe().unwrap());
            context.insert("datadir", datadir);

            std::fs::write(
                "/etc/systemd/system/cloudflareddns.service",
                Tera::one_off(include_str!("timer.service"), &context, true)?,
            )
            .and(std::fs::write(
                "/etc/systemd/system/cloudflareddns.timer",
                include_str!("timer.timer"),
            ))
            .map_err(|e| anyhow!("创建systemd timer失败，请检查是否有管理员权限，回溯错误：{e}"))?;
            return Ok(());
        }
        Some(Scheduler::Cron) => {
            let cron_job = format!(
                "*/2 * * * * {} run --datadir {} > /dev/null 2>&1\n",
                current_exe().unwrap().display(),
                datadir.display()
            );
            Command::new("sh")
                .arg("-c")
                .arg(format!(
                    "(crontab -l 2>/dev/null; echo \"{}\") | crontab -",
                    cron_job
                ))
                .status()
                .map_err(|e| anyhow!("创建计划任务失败，回溯错误：{e}"))?;
        }
        None => {}
    }
    Ok(())
}
