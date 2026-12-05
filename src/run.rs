use log::debug;
#[cfg(windows)]
use log::error;
use std::sync::LazyLock;
use tokio::sync::watch::{self, Receiver, Sender};
use tokio::time::{Duration, sleep};

#[cfg(windows)]
use windows_services::{Command, Service};

use crate::initialize::load_conf;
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

pub fn run(loops_run: bool) -> Result<(), String> {
    let conf = load_conf::CONFIG.get().ok_or("CONFIG 未初始化")?;
    if conf.records.is_empty() {
        return Err("未配置任何 dns_records".into());
    }
    if conf.mutli_thread {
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
        let mut rx = LOOP_SIGNAL.1.clone();
        #[cfg(windows)]
        let mut rx_pause = LOOP_SIGNAL.1.clone();
        ctrlc::set_handler(system_signal_handler)
            .map_err(|e| format!("无法创建系统信号处理器: {e}"))?;
        loop {
            tokio::select! {
                biased;
                _ = rx.wait_for(|signal| signal == &SignalType::Stop) => return Ok(()),
                _ = updater.tick() => (),
            }
            tokio::select! {
                _ = rx.wait_for(|signal| signal == &SignalType::Stop) => return Ok(()),
                _ = sleep(Duration::from_secs(conf.delay)) => (),
            }
            #[cfg(windows)]
            tokio::select! {
                _ = rx.wait_for(|signal| signal == &SignalType::Stop) => return Ok(()),
                _ = rx_pause.wait_for(|signal| signal != &SignalType::Pause) => (),
            }
        }
    })
}

#[cfg(windows)]
fn send_service_signal(signal: SignalType) {
    LOOP_SIGNAL
        .0
        .send(signal)
        .map_err(|e| {
            let e = format!("LOOP_SIGNAL 已关闭 | {e}");
            error!("{e}");
            e
        })
        .expect("LOOP_SIGNAL 已关闭");
}

#[cfg(windows)]
pub fn run_service_windows() -> Result<(), &'static str> {
    let mut task: Option<std::thread::JoinHandle<()>> = None;

    Service::new()
        .can_stop()
        .can_pause()
        .run(|_, command| match command {
            Command::Start => {
                task = Some(std::thread::spawn(|| {
                    if let Err(e) = run(true) {
                        error!("服务退出: {e}");
                        std::process::exit(1)
                    }
                }));
            }
            Command::Stop => {
                debug!("服务退出中...");
                send_service_signal(SignalType::Stop);
                task.take().unwrap().join().unwrap();
            }
            Command::Pause => {
                debug!("收到暂停信号");
                send_service_signal(SignalType::Pause);
            }
            Command::Resume => {
                debug!("取消暂停，恢复运行...");
                send_service_signal(SignalType::Run);
            }
            Command::Extended(_) => unreachable!("程序内部错误：不接受扩展命令"),
        })?;
    Ok(())
}
