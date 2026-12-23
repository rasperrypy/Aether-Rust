//! Aether Server binary.

use std::path::PathBuf;

use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut config_path = PathBuf::from("aether.toml");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("Aether Server - Minecraft Java Edition 26.3 server (Rust vs Java)");
                println!("Usage: aether-server [--config <path>]");
                println!("  --config, -c <path>  configuration file (default: aether.toml, created if missing)");
                return;
            }
            "--config" | "-c" => {
                if i + 1 >= args.len() {
                    eprintln!("aether-server: --config requires a path");
                    std::process::exit(2);
                }
                config_path = PathBuf::from(&args[i + 1]);
                i += 1;
            }
            other => {
                config_path = PathBuf::from(other);
            }
        }
        i += 1;
    }

    if let Err(e) = aether_server::run(config_path).await {
        eprintln!("aether-server: fatal error: {}", e);
        std::process::exit(1);
    }
}
