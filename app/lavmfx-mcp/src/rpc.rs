//! JSON-RPC 2.0 messages of the MCP stdio transport: `initialize`, `ping`,
//! `tools/list`, `tools/call`. Notifications get no answer.

use serde_json::{Value as J, json};

use crate::tools::{self, Api};

/// Protocol versions this server speaks, newest first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Controls a running LAVMFX (live VJ / projection-mapping app). Call get_overview \
    first. Things are addressed with control addresses such as /composition/layers/2/video/opacity; layers, \
    columns, clips and effects count from 1. Every change is undoable (undo tool, or Ctrl+Z in the app). \
    The show may be live in front of an audience: change only what the user asked for.";

/// Answer one incoming line; `None` for notifications.
pub fn handle(api: &dyn Api, line: &str) -> Option<String> {
    let msg: J = match serde_json::from_str(line) {
        Ok(m) => m,
        Err(e) => return Some(error(J::Null, -32700, &format!("parse error: {e}")).to_string()),
    };
    let reply = match msg {
        // Batches (protocol 2025-03-26 and earlier).
        J::Array(list) => {
            let replies: Vec<J> = list.iter().filter_map(|m| message(api, m)).collect();
            (!replies.is_empty()).then(|| J::Array(replies))
        }
        m => message(api, &m),
    };
    reply.map(|r| r.to_string())
}

fn message(api: &dyn Api, m: &J) -> Option<J> {
    let id = m.get("id").cloned();
    let Some(method) = m.get("method").and_then(J::as_str) else {
        // A response to us (we send no requests) or junk.
        return id.map(|id| error(id, -32600, "invalid request"));
    };
    let id = id?; // notification: no answer
    let params = m.get("params").cloned().unwrap_or(J::Null);
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(J::as_str).unwrap_or("");
            let version = VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]);
            ok(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "lavmfx", "title": "LAVMFX", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, tools::list()),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(J::as_str) else {
                return Some(error(id, -32602, "tools/call needs a tool name"));
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            ok(id, tools::call(api, name, &args))
        }
        _ => error(id, -32601, &format!("method not found: {method}")),
    })
}

fn ok(id: J, result: J) -> J {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: J, code: i64, message: &str) -> J {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Down;

    impl Api for Down {
        fn call(&self, _: &str, _: &str, _: Option<&J>) -> Result<(u16, String), String> {
            Err("can't reach LAVMFX".into())
        }
    }

    fn ask(line: &str) -> Option<J> {
        handle(&Down, line).map(|s| serde_json::from_str(&s).unwrap())
    }

    #[test]
    fn handshake() {
        let r = ask(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#).unwrap();
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        let r =
            ask(r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2099-01-01"}}"#).unwrap();
        assert_eq!(r["result"]["protocolVersion"], VERSIONS[0]);
        assert!(ask(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
        assert_eq!(
            ask(r#"{"jsonrpc":"2.0","id":"p","method":"ping"}"#).unwrap()["result"],
            json!({})
        );
    }

    #[test]
    fn tools_and_errors() {
        let r = ask(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#).unwrap();
        assert!(r["result"]["tools"].as_array().unwrap().len() > 10);
        // App not running: a tool error the model can read, not a protocol error.
        let r =
            ask(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_overview","arguments":{}}}"#)
                .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(
            r["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("can't reach")
        );
        assert_eq!(
            ask(r#"{"jsonrpc":"2.0","id":5,"method":"nope"}"#).unwrap()["error"]["code"],
            -32601
        );
        assert_eq!(ask("{not json").unwrap()["error"]["code"], -32700);
        let b =
            ask(r#"[{"jsonrpc":"2.0","id":6,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/x"}]"#).unwrap();
        assert_eq!(b.as_array().unwrap().len(), 1);
    }
}
