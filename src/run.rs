use log::debug;
#[cfg(windows)]
use log::error;
use std::sync::LazyLock;
use tokio::sync::watch::{self, Receiver, Sender};
use tokio::time::{Duration, sleep};

#[cfg(windows)]
use windows_services::{Command, Service};

use crate::initialize::load_conf::Config;
use crate::run::update_ip::Updater;
mod update_ip;

#[derive(PartialEq)]
enum SignalType {
    Run,
    Stop,
    #[cfg(windows)]
    Pause,
}

static LOOP_SIGNAL: LazyLock<(Sender<SignalType>, Receiver<SignalType>)> =
    LazyLock::new(|| watch::channel(SignalType::Run));

fn system_signal_handler() {
    debug!("退出中...");
    let _ = LOOP_SIGNAL.0.send(SignalType::Stop);
}

pub fn run(conf: &Config, loops_run: bool) -> Result<(), String> {
    if conf.multi_thread {
        tokio::runtime::Builder::new_multi_thread()
    } else {
        tokio::runtime::Builder::new_current_thread()
    }
    .enable_all()
    .build()
    .map_err(|e| format!("无法创建 Tokio runtime: {e}"))?
    .block_on(async {
        let mut updater = Updater::new(conf).map_err(|e| format!("无法创建 HTTP 客户端: {e}"))?;
        if !loops_run {
            return updater.tick().await.map_err(str::to_owned);
        }
        ctrlc::set_handler(system_signal_handler)
            .map_err(|e| format!("无法创建系统信号处理器: {e}"))?;
        let mut stop = LOOP_SIGNAL.1.clone();
        #[cfg(windows)]
        let mut pause = stop.clone();
        // 停止信号统一打断请求、定时等待和服务暂停，不必每个阶段重新订阅。
        tokio::select! {
            biased;
            _ = stop.wait_for(|s| *s == SignalType::Stop) => Ok(()),
            _ = async {
                loop {
                    #[cfg(windows)]
                    let _ = pause.wait_for(|s| *s == SignalType::Run).await;
                    let _ = updater.tick().await;
                    sleep(Duration::from_secs(conf.delay)).await;
                }
            } => Ok(()),
        }
    })
}

#[cfg(windows)]
pub fn run_service_windows(config: &std::sync::Arc<Config>) -> Result<(), &'static str> {
    let mut task: Option<std::thread::JoinHandle<()>> = None;

    Service::new()
        .can_stop()
        .can_pause()
        .run(|_, command| match command {
            Command::Start => {
                let config = config.clone();
                task = Some(std::thread::spawn(move || {
                    if let Err(e) = run(&config, true) {
                        error!("服务退出: {e}");
                        std::process::exit(1)
                    }
                }));
            }
            Command::Stop => {
                debug!("服务退出中...");
                LOOP_SIGNAL.0.send_replace(SignalType::Stop);
                if let Some(handle) = task.take() {
                    let _ = handle.join();
                }
            }
            Command::Pause => {
                LOOP_SIGNAL.0.send_replace(SignalType::Pause);
            }
            Command::Resume => {
                LOOP_SIGNAL.0.send_replace(SignalType::Run);
            }
            Command::Extended(_) => unreachable!("程序内部错误：不接受扩展命令"),
        })?;
    Ok(())
}
