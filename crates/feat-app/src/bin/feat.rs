#[path = "../cli.rs"]
mod cli;
#[path = "../platform.rs"]
mod platform;

use clap::Parser;

fn main() {
    let cli = cli::Cli::parse();
    let json = cli.json;
    let result = cli.run();
    if let Err(error) = result {
        if json {
            let payload = serde_json::json!({
                "ok": false,
                "error": { "code": error.code(), "message": error.to_string() }
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&payload).unwrap_or_default()
            );
        } else {
            eprintln!("[feat] {error}");
        }
        std::process::exit(error.exit_code());
    }
}
