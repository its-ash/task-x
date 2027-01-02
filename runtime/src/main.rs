mod agent;
mod agy_cli;
mod chrome;
mod claude_cli;
mod cli;
mod cli_common;
mod codex_cli;
mod context;
mod daemon;
mod docs;
mod errors;
mod grok_cli;
mod mcp;
mod mcp_import;
mod mcp_server;
mod oauth;
mod par;
mod ports;
mod procs;
mod provider;
mod rpc;
mod server;
mod tools;

use futures_util::StreamExt;
use server::{Flow, Server};
use std::process::ExitCode;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio_util::codec::{FramedRead, LinesCodec};

const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// Logs go to stderr because stdout carries the JSON-RPC stream. `CORTEX_LOG` sets the level
/// (error, warn, info, debug, trace); the default is warn, so a normal run logs only problems.
fn init_logging() {
    let level = std::env::var("CORTEX_LOG").ok().and_then(|v| v.parse().ok()).unwrap_or(tracing::Level::WARN);
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_max_level(level).with_ansi(false).init();
}

#[tokio::main]
async fn main() -> ExitCode {
    init_logging();
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("cortex-runtime {} (protocol {})", env!("CARGO_PKG_VERSION"), rpc::PROTOCOL_VERSION);
        return ExitCode::SUCCESS;
    }
    // The terminal front end: `exec` (one task, for scripts and CI) and `chat` (interactive).
    let first = std::env::args().nth(1);
    if first.as_deref() == Some("daemon") {
        let Some(path) = std::env::args_os().nth(2) else { return ExitCode::FAILURE };
        return if daemon::serve(path.into()).await.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    // Chrome starts the binary as the cortex extension's native messaging host.
    if chrome::is_host_launch(first.as_deref()) {
        return chrome::host_main().await;
    }
    if first.as_deref() == Some("chrome-install") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        return chrome::install(&args);
    }
    if matches!(first.as_deref(), Some("exec" | "chat")) {
        let args: Vec<String> = std::env::args().skip(1).collect();
        return cli::main(&args).await;
    }
    if matches!(first.as_deref(), Some("--help" | "-h" | "help")) {
        println!("{}\n\nWith no command, cortex-runtime serves the JSON-RPC protocol on stdio (for the VS Code extension).", cli::USAGE);
        return ExitCode::SUCCESS;
    }
    // `--hook-shell-edit [--no-block] [--ask]`: Claude Code PreToolUse hook for Bash. It blocks file
    // writes, searches, and `sleep` from the shell (unless `--no-block`) and starts long commands
    // in the background.
    if std::env::args().nth(1).as_deref() == Some("--hook-shell-edit") {
        let flags: Vec<String> = std::env::args().skip(2).collect();
        let mut input = String::new();
        if std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).is_err() {
            eprintln!("Blocked: the shell-edit hook could not read its input.");
            return ExitCode::from(2);
        }
        return match claude_cli::bash_hook(&input, !flags.iter().any(|f| f == "--no-block"), flags.iter().any(|f| f == "--ask")) {
            Ok(out) => {
                if let Some(out) = out {
                    println!("{out}");
                }
                ExitCode::SUCCESS
            }
            Err(reason) => {
                eprintln!("{reason}");
                ExitCode::from(2)
            }
        };
    }
    // `--mcp-server [--root DIR]`: serve the tools to another agent (Claude Code, Antigravity) over MCP.
    let argv: Vec<String> = std::env::args().collect();
    if argv.iter().any(|a| a == "--mcp-server") {
        if argv.iter().any(|a| a == "--no-sandbox") || std::env::var("CORTEX_SANDBOX").ok().as_deref() == Some("0") {
            tools::exec::SANDBOX.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        let root = argv.iter().position(|a| a == "--root").and_then(|i| argv.get(i + 1)).map(std::path::PathBuf::from);
        let root = match root.map_or_else(std::env::current_dir, Ok) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("[cortex-runtime] mcp server: {e}");
                return ExitCode::FAILURE;
            }
        };
        let tools_enabled = !argv.iter().any(|a| a == "--no-tools") && std::env::var("CORTEX_TOOLS").ok().as_deref() != Some("0");
        let approval =
            std::env::var(claude_cli::APPROVAL_ENV).ok().and_then(|v| v.split_once(' ').map(|(a, t)| (a.to_owned(), t.to_owned())));
        return mcp_server::serve(root, tools_enabled, approval).await;
    }

    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(mut line) = rx.recv().await {
            line.push('\n');
            if stdout.write_all(line.as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });

    let server = match Server::new(tx) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[cortex-runtime] startup failed: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut lines = FramedRead::new(tokio::io::stdin(), LinesCodec::new_with_max_length(MAX_MESSAGE_BYTES));
    while let Some(line) = lines.next().await {
        match line {
            Ok(l) if server.handle_line(&l) == Flow::Exit => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("[cortex-runtime] input error: {e}");
                break;
            }
        }
    }

    let _ = tokio::time::timeout(DRAIN_TIMEOUT, server.drain()).await;
    drop(server);
    let _ = tokio::time::timeout(DRAIN_TIMEOUT, writer).await;
    ExitCode::SUCCESS
}
