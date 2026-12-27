//! A Model Context Protocol server over stdio or Streamable HTTP.
//!
//! Every tool goes through [`Backend`], so the server works on the on-device store or on a
//! running Ferrisflow server, the same way the apps do.

mod http;
mod tools;

pub use http::{Gateway, Scopes};
pub use tools::{Access, Scope, Tool, tools};

use ferrisflow_client::Backend;
use serde_json::{Value, json};
use std::rc::Rc;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
    task::{JoinSet, LocalSet},
};

/// Protocol revisions this server answers in. The last one is offered to unknown clients.
const PROTOCOLS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

const INSTRUCTIONS: &str = "Ferrisflow stores and runs Open Workflow Specification workflows. \
Read a record before changing it. Secret values are write-only: they are never returned. \
Content types and their records are read with read_data and written with call_api.";

/// What the caller may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    read: bool,
    write: bool,
    admin: bool,
}

impl Grant {
    /// Whoever runs the process over their own store or with their own sign-in. A server
    /// still applies its rules to each call.
    const ALL: Self = Self { read: true, write: true, admin: true };

    fn allows(self, scope: Scope) -> bool {
        match scope {
            Scope::Read => self.read,
            Scope::Write => self.write,
            Scope::Admin => self.admin,
        }
    }
}

#[derive(Clone)]
pub struct Server {
    backend: Rc<dyn Backend>,
    read_only: bool,
    grant: Grant,
}

impl Server {
    pub fn new(backend: Rc<dyn Backend>, read_only: bool) -> Self {
        Self { backend, read_only, grant: Grant::ALL }
    }

    /// The tools this caller is offered: those their access covers, and on a read-only server
    /// only those that change nothing.
    fn offered(&self) -> impl Iterator<Item = Tool> {
        let (read_only, grant) = (self.read_only, self.grant);
        tools()
            .into_iter()
            .filter(move |tool| grant.allows(tool.scope) && (!read_only || tool.access == Access::Read))
    }

    /// Answer one message. `None` for notifications, which take no reply.
    pub async fn handle(&self, message: Value) -> Option<Value> {
        let id = message.get("id").cloned();
        let Some(method) = message["method"].as_str() else {
            // A reply to a request of ours would have no method; we send none.
            return id.filter(|_| message.get("result").is_none() && message.get("error").is_none())
                .map(|id| failure(id, -32600, "Not a JSON-RPC request."));
        };
        let id = id?;
        let params = &message["params"];
        let result = match method {
            "initialize" => {
                let asked = params["protocolVersion"].as_str().unwrap_or_default();
                let version = PROTOCOLS.iter().find(|version| **version == asked).unwrap_or(&PROTOCOLS[2]);
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "ferrisflow", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({ "tools": self.offered().map(|tool| tool.describe()).collect::<Vec<_>>() }),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                let Some(tool) = self.offered().find(|tool| tool.name == name) else {
                    let why = if tools().iter().any(|tool| tool.name == name) {
                        "You don’t have access to"
                    } else {
                        "Unknown tool"
                    };
                    return Some(failure(id, -32602, &format!("{why} `{name}`.")));
                };
                let arguments = match &params["arguments"] {
                    Value::Null => json!({}),
                    other => other.clone(),
                };
                // A failed call is a result the model can read and correct, not a protocol error.
                let reply = match tool.check(&arguments) {
                    Ok(()) => tools::call(self.backend.as_ref(), name, arguments).await,
                    Err(message) => Err(message),
                };
                match reply {
                    Ok(value) => content(&value, false),
                    Err(message) => content(&Value::String(message), true),
                }
            }
            _ => return Some(failure(id, -32601, &format!("Unknown method `{method}`."))),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    /// Serve until the input closes. Calls run side by side, so a long workflow run does not
    /// hold up a ping.
    pub async fn serve(
        self, input: impl AsyncBufRead + Unpin + 'static, mut output: impl AsyncWrite + Unpin + 'static,
    ) -> std::io::Result<()> {
        LocalSet::new()
            .run_until(async move {
                let (replies, mut queue) = mpsc::unbounded_channel::<Value>();
                let writer = tokio::task::spawn_local(async move {
                    while let Some(reply) = queue.recv().await {
                        output.write_all(format!("{reply}\n").as_bytes()).await?;
                        output.flush().await?;
                    }
                    Ok::<_, std::io::Error>(())
                });
                let mut calls = JoinSet::new();
                let mut lines = input.lines();
                while let Some(line) = lines.next_line().await? {
                    if line.trim().is_empty() {
                        continue;
                    }
                    match serde_json::from_str::<Value>(&line) {
                        Ok(message) => {
                            let (server, replies) = (self.clone(), replies.clone());
                            calls.spawn_local(async move {
                                if let Some(reply) = server.handle(message).await {
                                    let _ = replies.send(reply);
                                }
                            });
                        }
                        Err(error) => {
                            let _ = replies.send(failure(Value::Null, -32700, &format!("Parse error: {error}")));
                        }
                    }
                }
                while calls.join_next().await.is_some() {}
                drop(replies);
                writer.await.map_err(std::io::Error::other)?
            })
            .await
    }
}

fn content(value: &Value, is_error: bool) -> Value {
    let text = match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

fn failure(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
