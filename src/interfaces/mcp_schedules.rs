//! Server MCP stdio `oopbot --mode mcp-schedules`: permukaan tool jadwal
//! (`propose_schedule`/`list_schedules`/`cancel_schedule`) untuk agen ACP
//! eksternal, diiklankan bridge ACP lewat `mcpServers` sesi.
//!
//! Tool-nya persis tool `SchedulePlugin` yang sama dengan RPC native —
//! skema, deskripsi, dan validasi awal tidak diduplikasi. Bedanya hanya
//! callback-nya: di sini callback meneruskan permintaan lewat socket Unix
//! bertoken ke bridge ACP pemilik sesi, yang meneruskannya ke aplikasi
//! Android lewat channel `"schedules"` yang sama. Persetujuan proposal dan
//! verifikasi kepemilikan list/cancel tetap app-side dari file sesi aktif;
//! server ini tidak pernah mengirim id sesi.

use crate::common::BoxError;
use crate::interfaces::acp::schedules::{
    SCHEDULE_CWD_ENV, SCHEDULE_SOCKET_ENV, SCHEDULE_TOKEN_ENV,
};
use crate::plugins::{
    ScheduleManageRequest, ScheduleManageResult, SchedulePlugin, ScheduleProposal,
    ScheduleProposalResult,
};
use crate::tools::ToolRegistry;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Tujuan penerusan satu panggilan tool ke bridge pemilik sesi.
#[derive(Clone)]
struct ScheduleBridgeTarget {
    socket_path: PathBuf,
    token: String,
}

impl ScheduleBridgeTarget {
    fn from_env() -> Result<Self, String> {
        let socket_path = std::env::var(SCHEDULE_SOCKET_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "Server MCP schedules hanya berjalan di bawah bridge ACP OOPBoT ({SCHEDULE_SOCKET_ENV} tidak terpasang)"
                )
            })?;
        let token = std::env::var(SCHEDULE_TOKEN_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "Server MCP schedules hanya berjalan di bawah bridge ACP OOPBoT ({SCHEDULE_TOKEN_ENV} tidak terpasang)"
                )
            })?;
        Ok(Self {
            socket_path: PathBuf::from(socket_path),
            token,
        })
    }

    /// Kirim satu payload channel ke bridge, tunggu data jawaban aplikasi.
    async fn forward(&self, payload: Value, timeout: Duration) -> Result<Value, String> {
        let stream = tokio::net::UnixStream::connect(&self.socket_path)
            .await
            .map_err(|e| {
                format!(
                    "Channel jadwal tidak terjangkau ({}): {}",
                    self.socket_path.display(),
                    e
                )
            })?;
        let (read_half, mut write_half) = stream.into_split();
        let mut line = serde_json::to_string(&json!({
            "token": self.token,
            "payload": payload,
        }))
        .map_err(|e| e.to_string())?;
        line.push('\n');
        write_half
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("Gagal mengirim permintaan jadwal: {e}"))?;
        write_half
            .flush()
            .await
            .map_err(|e| format!("Gagal mengirim permintaan jadwal: {e}"))?;
        let mut reader = BufReader::new(read_half);
        let mut reply = String::new();
        match tokio::time::timeout(timeout, reader.read_line(&mut reply)).await {
            Ok(Ok(0)) => Err("Bridge ACP menutup channel jadwal tanpa jawaban".to_string()),
            Ok(Ok(_)) => serde_json::from_str(reply.trim())
                .map_err(|e| format!("Jawaban channel jadwal tidak terbaca: {e}")),
            Ok(Err(e)) => Err(format!("Gagal membaca jawaban jadwal: {e}")),
            Err(_) => {
                Err("Timed out waiting for the app to answer the schedule request".to_string())
            }
        }
    }
}

/// Petakan data jawaban aplikasi ke hasil proposal (status yang sama
/// dengan yang diparse runtime RPC native).
fn proposal_result(data: &Value) -> ScheduleProposalResult {
    match data["status"].as_str().unwrap_or_default() {
        "approved" => ScheduleProposalResult::Approved {
            job_id: data["jobId"].as_str().unwrap_or_default().to_string(),
            next_run_at: data["nextRunAt"].as_i64(),
        },
        "rejected" => ScheduleProposalResult::Rejected {
            reason: data["error"]
                .as_str()
                .or_else(|| data["reason"].as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("User rejected the schedule proposal")
                .to_string(),
        },
        _ => ScheduleProposalResult::Invalid {
            error: data["error"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Invalid schedule proposal")
                .to_string(),
        },
    }
}

/// Petakan data jawaban aplikasi ke hasil list/cancel.
fn manage_result(data: &Value) -> ScheduleManageResult {
    match data["status"].as_str().unwrap_or_default() {
        "listed" => ScheduleManageResult::Listed {
            jobs: data["jobs"].as_array().cloned().unwrap_or_default(),
        },
        "cancelled" => ScheduleManageResult::Cancelled {
            job_id: data["jobId"].as_str().unwrap_or_default().to_string(),
            name: data["name"].as_str().unwrap_or_default().to_string(),
        },
        _ => ScheduleManageResult::Invalid {
            error: data["error"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Invalid schedule request")
                .to_string(),
        },
    }
}

/// Registry tool schedules dengan callback penerus ke bridge.
fn schedule_tool_registry(target: ScheduleBridgeTarget) -> ToolRegistry {
    let plugin = SchedulePlugin::new();
    if let Some(cwd) = std::env::var(SCHEDULE_CWD_ENV)
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        plugin.set_runtime_cwd(PathBuf::from(cwd));
    }
    let propose_target = target.clone();
    plugin.set_propose_handler(Arc::new(move |proposal: ScheduleProposal| {
        let target = propose_target.clone();
        Box::pin(async move {
            let data = target
                .forward(
                    json!({
                        "kind": "propose",
                        "proposal": proposal.to_wire_json(),
                    }),
                    // Kartu persetujuan app: 300 dtk + margin socket bridge.
                    Duration::from_secs(330),
                )
                .await?;
            Ok(proposal_result(&data))
        })
    }));
    plugin.set_manage_handler(Arc::new(move |request: ScheduleManageRequest| {
        let target = target.clone();
        Box::pin(async move {
            let payload = match &request {
                ScheduleManageRequest::List => json!({ "kind": "list" }),
                ScheduleManageRequest::Cancel { job_id } => json!({
                    "kind": "cancel_schedule",
                    "jobId": job_id,
                }),
            };
            let data = target.forward(payload, Duration::from_secs(40)).await?;
            Ok(manage_result(&data))
        })
    }));
    let mut registry = ToolRegistry::new();
    crate::plugins::Plugin::register_tools(&plugin, &mut registry);
    registry
}

/// Tangani satu baris JSON-RPC MCP; `None` untuk notifikasi (tanpa balasan).
async fn handle_mcp_line(registry: &ToolRegistry, line: &str) -> Option<Value> {
    let msg: Value = serde_json::from_str(line).ok()?;
    let method = msg["method"].as_str().unwrap_or_default();
    let id = msg.get("id").cloned()?;
    let result = match method {
        "initialize" => json!({
            "protocolVersion": msg["params"]["protocolVersion"]
                .as_str()
                .unwrap_or("2024-11-05"),
            "capabilities": { "tools": {} },
            "serverInfo": {
                "name": "oopbot-schedules",
                "version": env!("CARGO_PKG_VERSION"),
            },
        }),
        "ping" => json!({}),
        "tools/list" => {
            let tools: Vec<Value> = registry
                .names()
                .iter()
                .filter_map(|name| registry.get(name))
                .map(|tool| {
                    json!({
                        "name": tool.name(),
                        "description": tool.description(),
                        "inputSchema": tool.parameters(),
                    })
                })
                .collect();
            json!({ "tools": tools })
        }
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or_default();
            let args = msg["params"]
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match registry.get(name) {
                Some(tool) => match tool.execute(&args).await {
                    Ok(value) => json!({
                        "content": [{ "type": "text", "text": value.to_string() }],
                        "isError": false,
                    }),
                    Err(error) => json!({
                        "content": [{ "type": "text", "text": error }],
                        "isError": true,
                    }),
                },
                None => json!({
                    "content": [{
                        "type": "text",
                        "text": format!(
                            "Tool tidak dikenal: '{name}'. Tool jadwal yang tersedia: propose_schedule, list_schedules, cancel_schedule."
                        ),
                    }],
                    "isError": true,
                }),
            }
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method tidak dikenal: {method}") },
            }));
        }
    };
    Some(json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    }))
}

/// Jalankan server MCP schedules di stdio sampai stdin ditutup agen.
pub async fn run_mcp_schedules_mode() -> Result<(), BoxError> {
    let target = ScheduleBridgeTarget::from_env().map_err(|e| -> BoxError { e.into() })?;
    let registry = schedule_tool_registry(target);
    // stdio blocking di thread terpisah (tokio tanpa fitur io-std);
    // panggilan tool tetap async lewat handle runtime yang sama.
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        use std::io::{BufRead, Write};
        let stdin = std::io::stdin();
        let mut stdout = std::io::stdout().lock();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(reply) = handle.block_on(handle_mcp_line(&registry, trimmed)) {
                if writeln!(stdout, "{reply}").is_err() {
                    break;
                }
                let _ = stdout.flush();
            }
        }
    })
    .await
    .map_err(|e| -> BoxError { e.to_string().into() })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Server socket palsu berperan sebagai bridge+app: menjawab tiap
    /// payload dari antrean status, mencatat payload yang diterima.
    async fn fake_bridge(
        dir: &std::path::Path,
        replies: Vec<Value>,
    ) -> (ScheduleBridgeTarget, Arc<std::sync::Mutex<Vec<Value>>>) {
        let socket_path = dir.join("fake-bridge.sock");
        let listener = tokio::net::UnixListener::bind(&socket_path).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_task = Arc::clone(&seen);
        tokio::spawn(async move {
            for reply in replies {
                let (stream, _) = listener.accept().await.unwrap();
                let (read_half, mut write_half) = stream.into_split();
                let mut reader = BufReader::new(read_half);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                seen_task
                    .lock()
                    .unwrap()
                    .push(serde_json::from_str::<Value>(line.trim()).unwrap());
                let mut out = reply.to_string();
                out.push('\n');
                write_half.write_all(out.as_bytes()).await.unwrap();
                write_half.flush().await.unwrap();
            }
        });
        (
            ScheduleBridgeTarget {
                socket_path,
                token: "token-uji".to_string(),
            },
            seen,
        )
    }

    #[tokio::test]
    async fn mcp_tools_list_and_call_forward_propose_list_cancel() {
        let dir = std::env::temp_dir().join(format!(
            "oopbot_mcp_sched_{}_{}",
            std::process::id(),
            crate::common::time::epoch_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (target, seen) = fake_bridge(
            &dir,
            vec![
                json!({ "kind": "response", "status": "approved", "jobId": "job-1", "nextRunAt": 123 }),
                json!({ "kind": "response", "status": "listed", "jobs": [{ "jobId": "job-1", "name": "Mine" }] }),
                json!({ "kind": "response", "status": "cancelled", "jobId": "job-1", "name": "Mine" }),
                // Jadwal sesi lain: app menolak, penolakan diteruskan apa adanya.
                json!({ "kind": "response", "status": "invalid", "error": "No schedule with that id belongs to this chat" }),
            ],
        )
        .await;
        let registry = schedule_tool_registry(target);

        let listed_tools = handle_mcp_line(
            &registry,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string(),
        )
        .await
        .unwrap();
        let names: Vec<&str> = listed_tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec!["propose_schedule", "list_schedules", "cancel_schedule"]
        );

        let call = |id: u64, name: &str, args: Value| {
            json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": name, "arguments": args },
            })
            .to_string()
        };
        let proposed = handle_mcp_line(
            &registry,
            &call(
                2,
                "propose_schedule",
                json!({
                    "name": "Cek pagi", "prompt": "cek", "kind": "cron",
                    "expression": "0 8 * * *", "targetChat": "current",
                }),
            ),
        )
        .await
        .unwrap();
        assert_eq!(proposed["result"]["isError"], false);
        assert!(proposed["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"jobId\":\"job-1\""));

        let listed = handle_mcp_line(&registry, &call(3, "list_schedules", json!({})))
            .await
            .unwrap();
        assert_eq!(listed["result"]["isError"], false);
        assert!(listed["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("job-1"));

        let cancelled = handle_mcp_line(
            &registry,
            &call(4, "cancel_schedule", json!({ "jobId": "job-1" })),
        )
        .await
        .unwrap();
        assert_eq!(cancelled["result"]["isError"], false);

        let foreign = handle_mcp_line(
            &registry,
            &call(5, "cancel_schedule", json!({ "jobId": "job-other" })),
        )
        .await
        .unwrap();
        assert_eq!(foreign["result"]["isError"], true);
        assert!(foreign["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("belongs to this chat"));

        // Payload yang diteruskan membawa token + kind channel yang sama
        // dengan RPC native, tanpa id sesi apa pun.
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 4);
        assert!(seen.iter().all(|r| r["token"] == "token-uji"));
        assert_eq!(seen[0]["payload"]["kind"], "propose");
        assert_eq!(seen[0]["payload"]["proposal"]["targetChat"], "current");
        assert_eq!(seen[1]["payload"]["kind"], "list");
        assert_eq!(seen[2]["payload"]["kind"], "cancel_schedule");
        assert!(seen.iter().all(|r| r["payload"].get("sessionId").is_none()
            && r["payload"].get("sessionPath").is_none()));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
