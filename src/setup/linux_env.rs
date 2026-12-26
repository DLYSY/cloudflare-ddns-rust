use std::{path::Path, process::Command};

pub(super) enum Initer {
    Systemd,
    OpenRc,
}
impl Initer {
    pub(super) fn detect() -> Option<Self> {
        if Path::new("/run/systemd/system").is_dir() {
            Some(Self::Systemd)
        } else if Path::new("/run/openrc/softlevel").is_file() {
            Some(Self::OpenRc)
        } else {
            None
        }
    }
}

pub(super) enum Scheduler {
    Systemd,
    Cron,
}
impl Scheduler {
    pub(super) fn detect() -> Option<Self> {
        if Path::new("/run/systemd/system").is_dir() {
            Some(Self::Systemd)
        } else if Command::new("crontab").status().is_ok() {
            Some(Self::Cron)
        } else {
            None
        }
    }
}
