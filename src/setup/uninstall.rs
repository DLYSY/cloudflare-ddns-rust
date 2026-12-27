use anyhow::{Context, anyhow};
use std::process::Command;
#[cfg(unix)]
use {
    super::linux_env::{Initer, Scheduler},
    std::io::ErrorKind,
    std::env::current_exe,
    anyhow::bail,
};

#[cfg(windows)]
pub fn service() -> anyhow::Result<()> {
    Command::new("sc.exe")
        .args(["delete", "CloudflareDDNS"])
        .status()
        .context("Unable to delete service with sc.exe")?
        .success()
        .ok_or(anyhow!("sc.exe failed"))
}

#[cfg(unix)]
pub fn service() -> anyhow::Result<()> {
    let service_file_path = match Initer::detect() {
        Some(Initer::Systemd) => "/etc/systemd/system/cloudflareddns.service",
        Some(Initer::OpenRc) => "/etc/init.d/cloudflareddns",
        None => bail!(concat!(
            "\nSeems neither Systemd nor OpenRC, you can try to unstall manmanually\n",
            "For systemd timer delete /etc/systemd/system/cloudflareddns.timer and /etc/systemd/system/cloudflareddns.service\n",
            "For crontab run 'crontab -e' and remove the ddns line"
        )),
    };
    match std::fs::remove_file(service_file_path) {
        Ok(_) => println!("Uninstalled"),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            bail!("File {} not found", service_file_path)
        }
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            bail!("Unable to remove {}, are you root?", service_file_path)
        }
        Err(e) => bail!(e),
    };
    Ok(())
}

#[cfg(windows)]
pub fn schedule() -> anyhow::Result<()> {
    Command::new("schtasks.exe")
        .args(["/delete", "/tn", "CloudflareDDNS", "/f"])
        .status()
        .context("Unable to run schtasks.exe")?
        .success()
        .ok_or(anyhow!("schtasks.exe failed"))
}

#[cfg(unix)]
pub fn schedule() -> anyhow::Result<()> {
    match Scheduler::detect() {
        Some(Scheduler::Systemd) => {
            match std::fs::remove_file("/etc/systemd/system/cloudflareddns.service").and(
                std::fs::remove_file("/etc/systemd/system/cloudflareddns.timer"),
            ) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    bail!("Timer file(s) not found")
                }
                Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                    bail!("Permission denied, are you root?")
                }
                Err(e) => bail!(e),
            };
        }
        Some(Scheduler::Cron) => {
            let uninstall_cmd = format!(
                "crontab -l 2>/dev/null | grep -v \"{} run --datadir\" | crontab -",
                current_exe()?.display()
            );
            Command::new("sh")
                .arg("-c")
                .arg(uninstall_cmd)
                .status()
                .context("Unable to remove crontab")?;
        }
        None => bail!(concat!(
            "Neither systemd nor crontab, you can try to unstall manmanually\n",
            "For systemd timer delete /etc/systemd/system/cloudflareddns.timer and /etc/systemd/system/cloudflareddns.service\n",
            "For crontab run 'crontab -e' and remove the ddns line"
        )),
    };
    Ok(())
}
