#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../ui.rs"]
mod ui;

use std::path::PathBuf;

#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

fn main() -> impl std::process::Termination {
    let config = config_from_args();
    ui::set_config_path(config);
    if let Some(view) = view_from_args() {
        ui::set_initial_view(&view);
    }
    if std::env::args().any(|arg| arg == "--demo") {
        ui::set_demo();
    }
    if let Some(feature) = feature_from_args() {
        ui::set_initial_feature(&feature);
    }
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<ui::App>()),
        platform::AppOptions {
            title: "Feat 工作区".to_string(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "com.imchatkit.feat".to_string(),
            size: (1280, 820),
            ..Default::default()
        },
    )
}

fn view_from_args() -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let mut index = 1;
    while index < args.len() {
        if args[index] == "--view" {
            return args.get(index + 1).cloned();
        }
        if let Some(value) = args[index].strip_prefix("--view=") {
            return Some(value.to_string());
        }
        index += 1;
    }
    None
}

fn feature_from_args() -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let mut index = 1;
    while index < args.len() {
        if args[index] == "--feature" {
            return args.get(index + 1).cloned();
        }
        if let Some(value) = args[index].strip_prefix("--feature=") {
            return Some(value.to_string());
        }
        index += 1;
    }
    None
}

fn config_from_args() -> PathBuf {
    let args: Vec<String> = std::env::args().collect();
    let mut index = 1;
    while index < args.len() {
        if args[index] == "--config" {
            if let Some(value) = args.get(index + 1) {
                return PathBuf::from(value);
            }
        }
        if let Some(value) = args[index].strip_prefix("--config=") {
            return PathBuf::from(value);
        }
        index += 1;
    }
    feat_core::config::default_config_path()
}
