//! `lavmfx-mcp`: a Model Context Protocol server on stdin / stdout that lets
//! an AI assistant (Claude Code, Claude Desktop, any MCP client) see and
//! control a running LAVMFX through the app's REST webserver.
//!
//! In LAVMFX: Preferences › Webserver › enabled. Then register this program
//! with the client, e.g. `claude mcp add lavmfx -- /path/to/lavmfx-mcp`.
//!
//! Options: `--url http://host:port` (default `http://127.0.0.1:8080`, or
//! the `LAVMFX_URL` environment variable). See docs/mcp.md.

mod http;
mod rpc;
mod tools;

use std::io::{BufRead, Write};

use serde_json::Value as J;

struct Rest(http::Endpoint);

impl tools::Api for Rest {
    fn call(&self, method: &str, path: &str, body: Option<&J>) -> Result<(u16, String), String> {
        let body = body.map(J::to_string);
        http::request(&self.0, method, path, body.as_deref())
            .map(|r| (r.status, r.body))
            .map_err(|e| {
                format!(
                    "can't reach LAVMFX at {} ({e}). Is the app running with Preferences › Webserver enabled \
                     on that port?",
                    self.0.url()
                )
            })
    }
}

fn usage() -> ! {
    eprintln!(
        "lavmfx-mcp {}: MCP server (stdio) for LAVMFX\n\n\
         usage: lavmfx-mcp [--url http://HOST:PORT]\n\n\
         Talks to LAVMFX's REST webserver (Preferences › Webserver).\n\
         Default URL: $LAVMFX_URL, else http://127.0.0.1:8080",
        env!("CARGO_PKG_VERSION")
    );
    std::process::exit(2)
}

fn main() {
    let mut url = std::env::var("LAVMFX_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".into());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--url" => url = args.next().unwrap_or_else(|| usage()),
            "-V" | "--version" => {
                println!("lavmfx-mcp {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            _ => usage(),
        }
    }
    let ep = match http::Endpoint::parse(&url) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("lavmfx-mcp: {e}");
            std::process::exit(2)
        }
    };
    eprintln!("lavmfx-mcp: talking to LAVMFX at {}", ep.url());
    let api = Rest(ep);
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = rpc::handle(&api, &line) {
            // One message per line (MCP stdio transport).
            if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
}
