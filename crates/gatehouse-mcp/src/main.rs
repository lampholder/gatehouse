//! `gatehouse-mcp --stdio`: launched by Claude Desktop. See the library docs.
//!
//! Writes nothing to stdout except MCP messages; diagnostics go to stderr,
//! which Claude Desktop keeps in its MCP log.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("gatehouse-mcp {}", gatehouse_shared::SERVER_VERSION);
        return ExitCode::SUCCESS;
    }
    if args != ["--stdio"] {
        eprintln!(
            "usage: gatehouse-mcp --stdio\n\nRun by Claude Desktop. Pipes MCP over stdio to the Gatehouse app."
        );
        return ExitCode::from(2);
    }
    let Some(socket) = gatehouse_shared::paths::socket_path() else {
        eprintln!("gatehouse-mcp: no home directory, so no socket path");
        return ExitCode::FAILURE;
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("gatehouse-mcp: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(gatehouse_mcp::run(
        socket,
        tokio::io::stdin(),
        tokio::io::stdout(),
    )) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gatehouse-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
