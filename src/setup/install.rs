use std::env::current_exe;
#[cfg(unix)]
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

pub fn service(datadir: &PathBuf) -> Result<(), String> {
    if cfg!(windows) {
        let service_command = format!(
            "\"{}\" run --loops --datadir \"{}\"",
            std::env::current_exe().unwrap().display(),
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
    } else if cfg!(unix) {
        let service_file = format!(
            "[Unit]
Description=CloudflareDDNS Service
After=network.target\n
[Service]
Type=simple
ExecStart={} run --loops --data_dir {}
Restart=on-failure
KillSignal=SIGINT
TimeoutStopSec=20\n
[Install]
WantedBy=multi-user.target",
            current_exe().unwrap().display(),
            datadir.display()
        );

        std::fs::write("/etc/systemd/system/cloudflareddns.service", service_file)
            .map_err(|e| format!("创建服务失败，请检查是否有管理员权限，回溯错误：{e}"))?;
    }
    Ok(())
}

#[cfg(windows)]
pub fn schedule(datadir: &PathBuf) -> Result<(), String> {
    let schedule_command = format!(
        "\"{}\" run --loops --datadir \"{}\"",
        std::env::current_exe().unwrap().display(),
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
pub fn schedule(datadir: &PathBuf) -> Result<(), String> {
    match Command::new("systemctl").arg("--version").status() {
        Ok(s) if s.success() => {
            let service_file = format!(
                "[Unit]
Description=CloudflareDDNS Once Service\n
[Service]
Type=oneshot
ExecStart={} run --datadir {}",
                current_exe().unwrap().display(),
                datadir.display()
            );

            let timer_file = concat!(
                "[Unit]\n",
                "Description=Runs CloudflareDDNS Once Service every 2 minutes\n",
                "After=network.target\n\n",
                "[Timer]\n",
                "OnBootSec=2min\n",
                "OnUnitActiveSec=2min\n\n",
                "[Install]\n",
                "WantedBy=timers.target"
            );
            std::fs::write("/etc/systemd/system/cloudflareddns.service", service_file)
                .and(std::fs::write(
                    "/etc/systemd/system/cloudflareddns.timer",
                    timer_file,
                ))
                .map_err(|e| {
                    format!("创建systemd timer失败，请检查是否有管理员权限，回溯错误：{e}")
                })?;
            return Ok(());
        }
        Ok(s) => return Err(format!("systemctl 命令存在但运行错误\n回溯错误：{}", s)),

        Err(e) if e.kind() == ErrorKind::NotFound => {
            println!("找不到 systemctl，尝试使用 crontab");
        }

        Err(e) => return Err(format!("尝试使用systemctl时发生错误：\n{}", e)),
    };

    //2>/dev/null：丢弃错误信息
    match Command::new("crontab").status() {
        Ok(_) => {
            let cron_job = format!(
                "*/2 * * * * {} run --datadir {} > /dev/null 2>&1\n",
                std::env::current_exe().unwrap().display(),
                datadir.display()
            );
            Command::new("sh")
                .arg("-c")
                .arg(format!(
                    "(crontab -l 2>/dev/null; echo \"{}\") | crontab -",
                    cron_job
                ))
                .status()
                .map_err(|e| format!("创建计划任务失败，回溯错误：{e}"))?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err("找不到crontab命令".to_string());
        }
        Err(e) => return Err(format!("尝试使用crontab时发生错误：\n{}", e)),
    };
    Ok(())
}
