use std::env::current_exe;
use std::io::ErrorKind;
use std::process::{self, Command};

#[cfg(windows)]
pub fn service() -> Result<(), String> {
    Command::new("sc")
        .args(["delete", "CloudflareDDNS"])
        .status()
        .map_err(|e| format!("删除服务失败，回溯错误：{e}"))?
        .success()
        .then(|| ())
        .ok_or("删除服务失败，请检查是否有管理员权限")?;
    Ok(())
}
#[cfg(unix)]
pub fn service() -> Result<(), String> {
    std::fs::remove_file("/etc/systemd/system/cloudflareddns.service")
        .map_err(|e| format!("删除服务文件失败，请检查是否有管理员权限，回溯错误：{e}"))?;

    Ok(())
}

pub fn schedule() -> Result<(), String> {
    if cfg!(windows) {
        Command::new("schtasks")
            .args(["/delete", "/tn", "CloudflareDDNS", "/f"])
            .status()
            .map_err(|e| format!("删除计划任务失败，回溯错误：{e}"))?
            .success()
            .then_some(())
            .ok_or("删除计划任务失败，请检查是否有管理员权限".to_string())?;
    } else if cfg!(unix) {
        match Command::new("systemctl").arg("--version").status() {
            Ok(_) => {
                std::fs::remove_file("/etc/systemd/system/cloudflareddns.service")
                    .and(std::fs::remove_file(
                        "/etc/systemd/system/cloudflareddns.timer",
                    ))
                    .map_err(|e| {
                        format!("删除systemd timer失败，请检查是否有管理员权限，回溯错误：{e}")
                    })?;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                println!("找不到 systemctl，尝试使用 crontab");
                let uninstall_cmd = format!(
                    "crontab -l 2>/dev/null | grep -v \"{} run --datadir\" | crontab -",
                    current_exe().unwrap().display()
                );
                Command::new("sh")
                    .arg("-c")
                    .arg(uninstall_cmd)
                    .status()
                    .map_err(|e| format!("使用 crontab 删除计划任务失败，回溯错误：{e}"))?;
            }
            Err(e) => return Err(format!("尝试使用systemctl时发生错误：\n{}", e)),
        }
    }
    Ok(())
}

#[cfg(unix)]
pub fn cron() -> Result<(), String> {
    process::Command::new("sh")
        .arg("-c")
        .arg("crontab -l 2>/dev/null | grep -v \"run --once\" | crontab -")
        .status()
        .map_err(|e| format!("删除计划任务失败，回溯错误：{e}"))?;
    Ok(())
}
