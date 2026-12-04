//! `ergodis-serve`: serve the Ergodis browser workspace on one port.

use clap::Parser;
use ergodis_serve::{site::Section, Config, Server, DEFAULT_PORT};
use std::path::PathBuf;

/// Serve the public browser pages, a navigation shell, a read-only view of
/// native runs and any site extensions on one local port.
#[derive(Parser)]
#[command(name = "ergodis-serve", version)]
struct Cli {
    /// Port to listen on; 0 picks a free port.
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,
    /// Address to bind. Anything other than loopback exposes the workspace
    /// to the network.
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// Site extension directory holding a `site.json`; repeatable.
    #[arg(long = "site")]
    sites: Vec<PathBuf>,
    /// Run directory, or a directory of run directories; repeatable.
    /// Defaults to `$ERGODIS_RUN_ROOT` when set.
    #[arg(long = "runs")]
    runs: Vec<PathBuf>,
    /// Public browser package directory served at `/core/`.
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../wasm/www"))]
    www: PathBuf,
    /// Append one JSON line per request path to this file.
    #[arg(long)]
    request_log: Option<PathBuf>,
    /// Navigation section to leave out of the sidebar (campaigns, demos,
    /// docs, examples or library); its pages are still served. Repeatable.
    #[arg(long = "hide-section", value_parser = parse_section)]
    hidden_sections: Vec<Section>,
}

fn parse_section(name: &str) -> Result<Section, String> {
    serde_json::from_value(serde_json::Value::String(name.to_owned())).map_err(|_| {
        format!("unknown section {name:?}; expected campaigns, demos, docs, examples or library")
    })
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mut runs = cli.runs;
    if runs.is_empty() {
        if let Some(root) = std::env::var_os("ERGODIS_RUN_ROOT") {
            runs.push(PathBuf::from(root));
        }
    }
    let server = Server::bind(Config {
        host: cli.host,
        port: cli.port,
        www: cli.www,
        sites: cli.sites,
        runs,
        request_log: cli.request_log,
        hidden_sections: cli.hidden_sections,
    })?;
    for warning in server.warnings() {
        eprintln!("warning: {warning}");
    }
    // Readiness line: harnesses wait for it and read the address from it.
    println!("ergodis-serve listening on http://{}/", server.local_addr());
    server.run();
    Ok(())
}
