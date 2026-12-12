use std::env::current_exe;
use std::path::PathBuf;
use std::process::Command;

// #[cfg(windows)]
// pub fn service(datadir: &PathBuf) -> Result<(), String> {
//     let service_command = format!(
//         "\"{}\" run --loops --datadir \"{}\"",
//         current_exe().unwrap().display(),
//         datadir.to_string_lossy()
//     );

//     Command::new("sc")
//         .args([
//             "create",
//             "CloudflareDDNS",
//             "start=delayed-auto",
//             "binPath=",
//             &service_command,
//         ])
//         .status()
//         .map_err(|e| format!("创建服务失败，回溯错误：{e}"))?
//         .success()
//         .then(|| ())
//         .ok_or("创建服务失败，请检查是否有管理员权限")?;
//     Ok(())
// }
// #[cfg(unix)]
pub fn service(datadir: &PathBuf) -> Result<(), String> {
    use std::io::ErrorKind;
    use tera::{Context, Tera};

    match Command::new("systemctl").arg("--version").status() {
        Ok(_) => {
            let mut tera = Tera::new();
            tera.add_raw_template("cloudflareddns.service", include_str!("systemd.service"))
                .unwrap();

            let mut context = Context::new();
            context.insert("current_exe", &current_exe().unwrap());
            context.insert("datadir", datadir);

            std::fs::write(
                "/etc/systemd/system/cloudflareddns.service",
                tera.render("cloudflareddns.service", &context).unwrap(),
            )
            .map_err(|e| format!("创建服务失败，请检查是否有管理员权限，回溯错误：{e}"))?;
            return Ok(());
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            println!("找不到 systemctl，尝试使用 openrc");
        }
        Err(e) => {}
    }

    match Command::new("rc-status").status() {
        Ok(_) => {
            let mut tera = Tera::new();
            tera.add_raw_template("cloudflareddns", include_str!("openrc.sh"))
                .unwrap();

            let mut context = Context::new();
            context.insert("current_exe", &current_exe().unwrap());
            context.insert("datadir", datadir);

            std::fs::write(
                "/etc/init.d/cloudflareddns",
                tera.render("cloudflareddns", &context).unwrap(),
            )
            .map_err(|e| format!("创建服务失败，请检查是否有管理员权限，回溯错误：{e}"))?;
            return Ok(());
        }
        Err(_) => todo!(),
    }

    Ok(())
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
pub fn schedule(datadir: &PathBuf) -> Result<(), String> {
    use std::io::ErrorKind;
    use tera::{Context, Tera};

    match Command::new("systemctl").arg("--version").status() {
        Ok(s) if s.success() => {
            let mut tera = Tera::new();
            tera.add_raw_template("cloudflareddns.service", include_str!("timer.service"))
                .unwrap();

            let mut context = Context::new();
            context.insert("current_exe", &current_exe().unwrap());
            context.insert("datadir", datadir);

            std::fs::write(
                "/etc/systemd/system/cloudflareddns.service",
                tera.render("cloudflareddns.service", &context).unwrap(),
            )
            .and(std::fs::write(
                "/etc/systemd/system/cloudflareddns.timer",
                include_str!("timer.timer"),
            ))
            .map_err(|e| format!("创建systemd timer失败，请检查是否有管理员权限，回溯错误：{e}"))?;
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
                .map_err(|e| format!("创建计划任务失败，回溯错误：{e}"))?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err("找不到crontab命令".to_string());
        }
        Err(e) => return Err(format!("尝试使用crontab时发生错误：\n{}", e)),
    };
    Ok(())
}
