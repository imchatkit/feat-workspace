use std::path::Path;
use std::process::Command;

use feat_core::error::{FeatError, Result};

pub fn open_workspace(path: &Path) -> Result<()> {
    if try_code(path) {
        return Ok(());
    }
    open_path(path)
}

pub fn open_path(path: &Path) -> Result<()> {
    let path_text = path.to_string_lossy().to_string();
    let status = if cfg!(windows) {
        no_window(Command::new("cmd").args(["/C", "start", "", &path_text])).status()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(&path_text).status()
    } else {
        Command::new("xdg-open").arg(&path_text).status()
    };
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(FeatError::Io(std::io::Error::other(format!(
            "打开失败（退出码 {status}）：{}",
            path.display()
        )))),
        Err(error) => Err(FeatError::Io(error)),
    }
}

pub fn open_terminal(path: &Path) -> Result<()> {
    let path_text = path.to_string_lossy().to_string();
    if cfg!(windows) {
        if no_window(Command::new("wt.exe").args(["-d", &path_text]))
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
        {
            return Ok(());
        }
        let status = no_window(Command::new("cmd").args([
            "/C",
            "start",
            "cmd",
            "/K",
            &format!("cd /d {path_text}"),
        ]))
        .status()?;
        if status.success() {
            return Ok(());
        }
        return Err(FeatError::Io(std::io::Error::other("无法打开终端")));
    }
    if cfg!(target_os = "macos") {
        let status = Command::new("open")
            .args(["-a", "Terminal", &path_text])
            .status()?;
        if status.success() {
            return Ok(());
        }
    }
    Err(FeatError::Io(std::io::Error::other("无法打开终端")))
}

fn try_code(path: &Path) -> bool {
    let path_text = path.to_string_lossy().to_string();
    if cfg!(windows) {
        no_window(Command::new("cmd").args(["/C", "code", &path_text]))
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    } else {
        Command::new("code")
            .arg(&path_text)
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

#[cfg(windows)]
fn no_window(command: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000);
    command
}

#[cfg(not(windows))]
fn no_window(command: &mut Command) -> &mut Command {
    command
}
