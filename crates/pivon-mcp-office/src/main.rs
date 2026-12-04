mod parsers;
mod tools;

#[cfg(test)]
mod tests;

use anyhow::Result;
use clap::Parser;
use mcp_kit::path_policy::PathPolicy;
use mcp_kit::protocol::ServerInfo;
use mcp_kit::server::run_stdio_server;
use std::path::PathBuf;
use tools::OfficeHandler;

#[derive(Debug, Parser)]
#[command(
    name = "pivon-mcp-office",
    version,
    about = "Offline Pivon MCP server for inspecting, reading, and searching office documents and PDFs"
)]
struct Cli {
    /// Allowed root directory for document reads (defaults to current working directory).
    #[arg(long)]
    root: Option<PathBuf>,

    /// Confine all document reads to --root (blocks traversal and escaping symlinks).
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
    confine: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let root = match cli.root {
        Some(r) => r,
        None => std::env::current_dir()?,
    };

    let policy = PathPolicy::new(root, cli.confine);
    let handler = OfficeHandler::new(policy);
    let server_info = ServerInfo {
        name: "pivon-mcp-office".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    };

    run_stdio_server(server_info, &handler)
}
