use std::env::{current_dir, current_exe};

use clap::{Parser, Subcommand};

fn get_default_data_dir() -> std::path::PathBuf {
    if cfg!(debug_assertions) {
        current_dir().expect("无法读取当前工作目录")
    } else {
        current_exe()
            .expect("无法读取二进制文件路径")
            .parent()
            .expect("无法读取二进制文件所在目录")
            .to_path_buf()
    }
    .join("data")
}

#[derive(Parser)]
#[command(name = "Cloudflare DDNS", about = "A simple DDNS tool for Cloudflare", long_about = None, author)]
pub struct CliArgs {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Run the application
    Run {
        /// Run in loops(Default is run once)
        #[arg(long)]
        loops: bool,

        /// data path, default is <current execute>/data
        #[arg(long, default_value_os_t=get_default_data_dir())]
        datadir: std::path::PathBuf,

        /// Write logs to stdout only, without a file writer or rotation.
        #[arg(long)]
        stdout_only: bool,
    },
    /// Install components
    Install {
        #[command(subcommand)]
        component: InstallComponents,

        #[arg(long, default_value_os_t=get_default_data_dir())]
        datadir: std::path::PathBuf,
    },
    /// Uninstall components
    Uninstall {
        #[command(subcommand)]
        component: UninstallComponents,
    },
}

#[derive(Subcommand)]
pub enum InstallComponents {
    /// install as a system service
    /// use sc.exe on Windows
    /// use systemd service on unix-like system
    Service,
    /// install as a schedule task
    /// use task scheduler on Windows
    ///
    /// use systemd timer on unix-like system
    /// if no systemd, it will try use crontab instead
    Schedule,
}

#[derive(Subcommand)]
pub enum UninstallComponents {
    /// Uninstall the system service
    Service,
    /// Uninstall the schedule task
    Schedule,
}
