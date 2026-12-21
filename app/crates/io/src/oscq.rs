//! OSC Query client: reads another app's address tree over HTTP, on a
//! thread of its own (what's read is parsed by lavmfx-core `oscremote`).

use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use lavmfx_core::oscremote::{RemoteHost, RemoteTree, parse_host_info, parse_tree};
use serde_json::Value as J;

const TIMEOUT: Duration = Duration::from_secs(5);
/// Longest answer read.
const MAX_BYTES: u64 = 32 << 20;

pub type Answer = Result<(RemoteHost, RemoteTree), String>;

/// Ask the app whose OSC Query server is at `ip:port`; the answer (or why
/// there is none) arrives within a few seconds.
pub fn fetch(ip: Ipv4Addr, port: u16) -> crate::Result<Receiver<Answer>> {
    let (tx, rx) = channel();
    std::thread::Builder::new().name("osc-query".into()).spawn(move || {
        let _ = tx.send(read(ip, port));
    })?;
    Ok(rx)
}

fn read(ip: Ipv4Addr, port: u16) -> Answer {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .user_agent("lavmfx")
        .timeout_global(Some(TIMEOUT))
        // Apps on the local network: never through a proxy, never sent elsewhere.
        .proxy(None)
        .max_redirects(0)
        .build()
        .into();
    let get = |path: &str| -> Result<J, String> {
        let mut r = agent
            .get(format!("http://{ip}:{port}{path}"))
            .call()
            .map_err(|e| format!("No answer from {ip}:{port}: {e}"))?;
        let text = r
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_string()
            .map_err(|e| format!("{ip}:{port}: {e}"))?;
        serde_json::from_str(&text).map_err(|_| format!("{ip}:{port} isn't an OSC Query server"))
    };
    let tree = parse_tree(&get("/")?)?;
    // Simple servers have no HOST_INFO: OSC then goes to the same port.
    let info = get("/?HOST_INFO").unwrap_or(J::Null);
    Ok((parse_host_info(&info, ip, port)?, tree))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that answers `n` requests from `f`.
    fn serve(n: usize, f: fn(&str) -> (u16, &'static str)) -> u16 {
        let s = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = s.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for r in s.incoming_requests().take(n) {
                let (status, body) = f(r.url());
                let _ = r.respond(tiny_http::Response::from_string(body).with_status_code(status));
            }
        });
        port
    }

    fn ask(port: u16) -> Answer {
        let rx = fetch(Ipv4Addr::LOCALHOST, port).unwrap();
        rx.recv_timeout(Duration::from_secs(8)).unwrap()
    }

    const TREE: &str = r#"{"FULL_PATH":"/","CONTENTS":{"cutoff":{"FULL_PATH":"/cutoff","TYPE":"f","VALUE":[0.5]}}}"#;

    #[test]
    fn reads_a_tree_and_where_osc_goes() {
        let port = serve(2, |url| match url {
            "/?HOST_INFO" => (200, r#"{"NAME":"Synth","OSC_PORT":9123}"#),
            _ => (200, TREE),
        });
        let (host, tree) = ask(port).unwrap();
        assert_eq!((host.name.as_str(), host.osc.as_str()), ("Synth", "127.0.0.1:9123"));
        assert_eq!(tree.params[0].address, "/cutoff");
        let port = serve(2, |url| if url == "/" { (200, TREE) } else { (404, "") });
        assert_eq!(ask(port).unwrap().0.osc, format!("127.0.0.1:{port}"), "no HOST_INFO");
    }

    #[test]
    fn says_what_went_wrong() {
        let port = serve(1, |_| (200, "<html>"));
        assert!(ask(port).unwrap_err().contains("isn't an OSC Query server"));
        let port = serve(1, |_| (500, ""));
        assert!(ask(port).unwrap_err().contains("No answer"));
    }
}
