//! Channel `"schedules"` untuk agen ACP eksternal: proposal/list/cancel jadwal
//! lewat server MCP stdio `oopbot --mode mcp-schedules` yang diiklankan bridge
//! di `mcpServers` `session/new`/`session/load` (keputusan Ahmad 2026-12-23:
//! ACP boleh propose/list/cancel seperti RPC).
//!
//! Agen eksternal tidak memegang tool OOPBoT; permukaan tool standar ACP
//! untuk itu adalah MCP. Server MCP itu proses anak agen, jadi ia meneruskan
//! tiap panggilan ke bridge lewat socket Unix lokal bertoken, dan bridge
//! meneruskannya ke aplikasi Android lewat `oopbot_channel` topik
//! `"schedules"` yang sama dengan RPC native. Kepemilikan dan persetujuan
//! tetap 100% app-side: kartu persetujuan untuk proposal, kepemilikan
//! diverifikasi dari file sesi aktif proses ini untuk list/cancel — payload
//! tidak pernah membawa id sesi, jadi jadwal chat lain tidak terjangkau.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot};

/// Env yang dibaca server MCP schedules untuk menemukan bridge pemiliknya.
pub const SCHEDULE_SOCKET_ENV: &str = "OOPBOT_SCHEDULE_SOCKET";
pub const SCHEDULE_TOKEN_ENV: &str = "OOPBOT_SCHEDULE_TOKEN";
pub const SCHEDULE_CWD_ENV: &str = "OOPBOT_SCHEDULE_CWD";

static SCHEDULE_CHANNEL_SEQ: AtomicU64 = AtomicU64::new(1);

/// Satu permintaan dari server MCP yang menunggu diteruskan ke aplikasi.
pub struct ScheduleSocketRequest {
    /// Payload channel apa adanya (`kind` propose/list/cancel_schedule).
    pub payload: Value,
    /// Balasan data channel dari aplikasi, atau error mengajar.
    pub reply: oneshot::Sender<Value>,
}

/// Kejadian channel schedules yang diproses loop bridge.
pub enum ScheduleChannelEvent {
    Request(ScheduleSocketRequest),
    /// Batas tunggu jawaban aplikasi habis: batalkan kartu, jawab waiter.
    Timeout(String),
}

/// Sisi bridge channel schedules: socket Unix + pending jawaban aplikasi.
pub struct AcpScheduleChannel {
    socket_path: PathBuf,
    token: String,
    cwd: PathBuf,
    pending: HashMap<String, oneshot::Sender<Value>>,
    counter: u64,
    events_tx: mpsc::UnboundedSender<ScheduleChannelEvent>,
}

fn random_token() -> String {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if f.read_exact(&mut bytes).is_ok() {
            return bytes.iter().map(|b| format!("{b:02x}")).collect();
        }
    }
    // Fallback: pid + jam + urutan — socket-nya sendiri 0600 di direktori
    // config aplikasi, token hanya lapisan kedua.
    format!(
        "{:x}{:x}{:x}",
        std::process::id(),
        crate::common::time::epoch_ms(),
        SCHEDULE_CHANNEL_SEQ.load(Ordering::Relaxed)
    )
}

impl AcpScheduleChannel {
    /// Buka socket di `<config_dir>/system/` dan mulai menerima koneksi server MCP.
    /// Gagal membuka socket bukan gagal sesi: kembalikan `None`, bridge
    /// berjalan tanpa tool jadwal (agen tetap bisa dibangunkan jadwal).
    pub fn start(
        config_dir: &std::path::Path,
        cwd: PathBuf,
    ) -> Option<(Self, mpsc::UnboundedReceiver<ScheduleChannelEvent>)> {
        let seq = SCHEDULE_CHANNEL_SEQ.fetch_add(1, Ordering::Relaxed);
        // Born inside system/: the folder boundary guards it, no
        // name-list entry needed. The comment on the token fallback
        // below still holds — socket 0600 inside the machine folder.
        // Effective dir, not raw system/: a `system` symlink/file
        // falls back to the root so the socket never binds outside.
        let socket_dir = crate::common::system_dir::effective_machine_dir(config_dir);
        let socket_path =
            socket_dir.join(format!("acp-schedules-{}-{}.sock", std::process::id(), seq));
        let _ = std::fs::create_dir_all(&socket_dir);
        let _ = std::fs::remove_file(&socket_path);
        let listener = match UnixListener::bind(&socket_path) {
            Ok(l) => l,
            Err(e) => {
                eprintln!(
                    "[oopbot-acp] socket schedules gagal dibuka ({}): {}",
                    socket_path.display(),
                    e
                );
                return None;
            }
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
        }
        let token = random_token();
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let accept_tx = events_tx.clone();
        let accept_token = token.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let tx = accept_tx.clone();
                let token = accept_token.clone();
                tokio::spawn(handle_socket_conn(stream, token, tx));
            }
        });
        Some((
            Self {
                socket_path,
                token,
                cwd,
                pending: HashMap::new(),
                counter: 1,
                events_tx,
            },
            events_rx,
        ))
    }

    /// Entri `mcpServers` stdio untuk `session/new`/`session/load`, atau
    /// `None` bila executable sendiri tidak terdeteksi (jangan iklankan
    /// server yang tidak bisa diluncurkan agen).
    pub fn mcp_server_entry(&self) -> Option<Value> {
        let exe = std::env::current_exe().ok()?;
        Some(json!({
            "name": "oopbot-schedules",
            "command": exe.to_string_lossy(),
            "args": ["--mode", "mcp-schedules"],
            "env": [
                { "name": SCHEDULE_SOCKET_ENV, "value": self.socket_path.to_string_lossy() },
                { "name": SCHEDULE_TOKEN_ENV, "value": self.token },
                { "name": SCHEDULE_CWD_ENV, "value": self.cwd.to_string_lossy() },
            ],
        }))
    }

    /// Teruskan satu permintaan socket ke aplikasi: kembalikan payload
    /// channel yang harus dipancarkan bridge, atau `None` bila payload
    /// tidak dikenal (waiter sudah dijawab error di sini).
    pub fn forward(&mut self, request: ScheduleSocketRequest) -> Option<Value> {
        let kind = request.payload["kind"].as_str().unwrap_or_default();
        let timeout = match kind {
            // Persetujuan kartu: batas yang sama dengan RPC native.
            "propose" => Duration::from_millis(300_000),
            "list" | "cancel_schedule" => Duration::from_secs(30),
            _ => {
                let _ = request.reply.send(json!({
                    "kind": "response",
                    "status": "invalid",
                    "error": format!("Unknown schedule request kind: '{kind}'"),
                }));
                return None;
            }
        };
        let request_id = format!("sched-acp-{}", self.counter);
        self.counter += 1;
        let mut data = json!({
            "kind": kind,
            "requestId": request_id,
        });
        if kind == "propose" {
            data["timeout"] = json!(timeout.as_millis() as u64);
            data["proposal"] = request.payload["proposal"].clone();
        }
        if kind == "cancel_schedule" {
            data["jobId"] = request.payload["jobId"].clone();
        }
        self.pending.insert(request_id.clone(), request.reply);
        // Timer batas tunggu: loop bridge yang membatalkan kartu di app dan
        // menjawab waiter, supaya tidak ada kartu zombie.
        let events_tx = self.events_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            let _ = events_tx.send(ScheduleChannelEvent::Timeout(request_id));
        });
        Some(data)
    }

    /// Jawaban aplikasi tiba: selesaikan waiter-nya. `false` bila requestId
    /// tidak dikenal (sudah timeout/dibatalkan) — jawaban basi dibuang.
    pub fn resolve(&mut self, data: &Value) -> bool {
        if data["kind"].as_str() != Some("response") {
            return false;
        }
        let request_id = data["requestId"].as_str().unwrap_or_default();
        match self.pending.remove(request_id) {
            Some(reply) => {
                let _ = reply.send(data.clone());
                true
            }
            None => false,
        }
    }

    /// Batas tunggu habis: jawab waiter dengan penolakan timeout dan
    /// kembalikan payload `cancel` untuk aplikasi (kartu ikut pergi),
    /// atau `None` bila jawaban aplikasi sudah lebih dulu tiba.
    pub fn expire(&mut self, request_id: &str) -> Option<Value> {
        let reply = self.pending.remove(request_id)?;
        let _ = reply.send(json!({
            "kind": "response",
            "requestId": request_id,
            "status": "rejected",
            "error": "Timed out waiting for user approval",
        }));
        Some(json!({
            "kind": "cancel",
            "requestId": request_id,
        }))
    }
}

impl Drop for AcpScheduleChannel {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

/// Satu koneksi server MCP = satu panggilan tool: satu baris permintaan,
/// satu baris balasan. Token salah ditolak tanpa menyentuh aplikasi.
async fn handle_socket_conn(
    stream: UnixStream,
    token: String,
    events_tx: mpsc::UnboundedSender<ScheduleChannelEvent>,
) {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let reply = match reader.read_line(&mut line).await {
        Ok(0) | Err(_) => return,
        Ok(_) => match serde_json::from_str::<Value>(line.trim()) {
            Ok(req) if req["token"].as_str() == Some(token.as_str()) => {
                let (reply_tx, reply_rx) = oneshot::channel();
                let payload = req.get("payload").cloned().unwrap_or(Value::Null);
                if events_tx
                    .send(ScheduleChannelEvent::Request(ScheduleSocketRequest {
                        payload,
                        reply: reply_tx,
                    }))
                    .is_err()
                {
                    json!({
                        "kind": "response",
                        "status": "invalid",
                        "error": "Schedule channel is unavailable: the ACP bridge stopped",
                    })
                } else {
                    // Batas keras di sisi socket sedikit di atas batas bridge,
                    // supaya waiter tidak pernah menggantung selamanya.
                    match tokio::time::timeout(Duration::from_secs(330), reply_rx).await {
                        Ok(Ok(data)) => data,
                        _ => json!({
                            "kind": "response",
                            "status": "invalid",
                            "error": "Timed out waiting for the app to answer the schedule request",
                        }),
                    }
                }
            }
            _ => json!({
                "kind": "response",
                "status": "invalid",
                "error": "Schedule channel rejected the request token",
            }),
        },
    };
    if let Ok(mut out) = serde_json::to_string(&reply) {
        out.push('\n');
        let _ = write_half.write_all(out.as_bytes()).await;
        let _ = write_half.flush().await;
    }
}
