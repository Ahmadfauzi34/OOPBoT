pub mod engines;
pub mod ssrf;
pub mod html;

#[cfg(test)]
mod tests;

use self::engines::{execute_search, WebSearchConfig, WebSearchEndpoints};
use self::html::strip_html_tags;
use crate::plugins::Plugin;
use crate::tools::{truncate_tool_result_text, Tool, ToolRegistry};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

// ===========================================================================
// WebAccessPlugin (Multi-Engine Search & HTML/Text Page Fetcher)
// ===========================================================================

pub struct WebAccessPlugin {
    client: reqwest::Client,
}

impl Default for WebAccessPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl WebAccessPlugin {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("OOPBoT-WebAccess/0.5 (Android Termux; Linux)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client }
    }
}

#[async_trait]
impl Plugin for WebAccessPlugin {
    fn id(&self) -> &str {
        "oopbot-web-access"
    }

    fn aliases(&self) -> Vec<&'static str> {
        vec!["web-access", "web_access", "web_search", "browser"]
    }

    fn name(&self) -> &str {
        "Web Access & Search"
    }

    fn description(&self) -> &str {
        "Kemampuan pencarian internet multi-provider (otomatis Google Search saat Gemini terhubung, fallback API publik / Tavily / Brave / Serper / SearXNG / DDG) dan pembacaan halaman web."
    }

    fn register_tools(&self, registry: &mut ToolRegistry) {
        registry.register(Box::new(WebSearchTool::new(self.client.clone())));
        registry.register(Box::new(FetchPageTool::new(self.client.clone())));
    }

    fn system_prompt_append(&self) -> Option<String> {
        Some(
            "## Web Access Guidelines\n\
            - Use `web_search` for up-to-date online information or documentation, and `fetch_page` to read the full text of a URL."
                .to_string(),
        )
    }
}

pub struct WebSearchTool {
    client: reqwest::Client,
    config_override: Option<WebSearchConfig>,
    endpoints_override: Option<WebSearchEndpoints>,
}

impl WebSearchTool {
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            config_override: None,
            endpoints_override: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_config_and_endpoints(
        client: reqwest::Client,
        config: WebSearchConfig,
        endpoints: WebSearchEndpoints,
    ) -> Self {
        Self {
            client,
            config_override: Some(config),
            endpoints_override: Some(endpoints),
        }
    }
}

#[async_trait]
impl Tool for WebSearchTool {
    fn name(&self) -> &'static str {
        "web_search"
    }

    fn description(&self) -> &'static str {
        "Search the web with automatic multi-engine fallback (Google Search via Gemini when connected, Tavily, Brave, Serper, SearXNG, DuckDuckGo, and public APIs including Wikipedia, GitHub, Hacker News, and DDG Instant)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query string."
                },
                "engine": {
                    "type": "string",
                    "description": "Optional search engine: `auto` (default), `google_search`, `tavily`, `brave`, `serper`, `searxng`, `wikipedia`, `github`, `hn`, `ddg_instant`, `ddg`."
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of results to return (1-15, default 8)."
                }
            },
            "required": ["query"]
        })
    }

    fn preview(&self, args: &Value) -> String {
        let q = args["query"].as_str().unwrap_or("");
        match args["engine"].as_str().filter(|s| !s.trim().is_empty()) {
            Some(eng) => format!("web_search [{}]: \"{}\"", eng, q),
            None => format!("web_search: \"{}\"", q),
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let query = args["query"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "argumen 'query' (string) wajib diisi".to_string())?;

        let requested_engine = args["engine"].as_str();
        let limit = args["limit"].as_u64().unwrap_or(8) as usize;

        let runtime_cfg;
        let cfg = match &self.config_override {
            Some(c) => c,
            None => {
                runtime_cfg = WebSearchConfig::load_runtime();
                &runtime_cfg
            }
        };
        let default_ep;
        let ep = match &self.endpoints_override {
            Some(e) => e,
            None => {
                default_ep = WebSearchEndpoints::default();
                &default_ep
            }
        };

        execute_search(&self.client, query, requested_engine, limit, cfg, ep).await
    }
}

pub struct FetchPageTool {
    client: reqwest::Client,
    /// Hanya tes lokal (mock 127.0.0.1): lewati penilaian SSRF. Produksi
    /// selalu `false` — tidak ada argumen tool yang bisa menyalakannya.
    allow_private_for_tests: bool,
}

impl FetchPageTool {
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            allow_private_for_tests: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_allowing_private_for_tests(client: reqwest::Client) -> Self {
        Self {
            client,
            allow_private_for_tests: true,
        }
    }
}

/// Origin = skema + host + port efektif. Persetujuan POST diberikan
/// untuk satu origin; beda salah satunya berarti penerima lain.
fn effective_port(url: &reqwest::Url) -> Option<u16> {
    url.port().or(match url.scheme() {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    })
}

fn same_origin(a: &reqwest::Url, b: &reqwest::Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str().unwrap_or("").eq_ignore_ascii_case(b.host_str().unwrap_or(""))
        && effective_port(a) == effective_port(b)
}

fn origin_label(url: &reqwest::Url) -> String {
    match effective_port(url) {
        Some(port) => format!("{}://{}:{}", url.scheme(), url.host_str().unwrap_or("-"), port),
        None => format!("{}://{}", url.scheme(), url.host_str().unwrap_or("-")),
    }
}

fn deny_ssrf(host: &str, sebab: &str) -> String {
    let line = crate::common::guard_receipt::record(crate::common::guard_receipt::ssrf_line(
        "fetch_page",
        host,
        sebab,
    ));
    format!("URL ditolak sebelum connect ({sebab}).\n{line}")
}

#[async_trait]
impl Tool for FetchPageTool {
    fn name(&self) -> &'static str {
        "fetch_page"
    }

    fn description(&self) -> &'static str {
        "Fetch and read the text content of a public web page URL. HTML tags, scripts, and styles are stripped into plain text. Private/loopback/local addresses are refused before connecting. Optional POST (method=\"POST\" with body) asks the user for approval first, like other outward actions."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "Full public web page URL (e.g., https://example.com)."
                },
                "method": {
                    "type": "string",
                    "description": "GET (default) or POST. POST requires user approval."
                },
                "body": {
                    "type": "string",
                    "description": "Request body for POST."
                },
                "content_type": {
                    "type": "string",
                    "description": "Content-Type for POST body (default text/plain; charset=utf-8)."
                },
                "max_chars": {
                    "type": "integer",
                    "description": "Maximum number of characters to return (default 25000, max 100000)."
                }
            },
            "required": ["url"]
        })
    }

    fn requires_confirmation_for_args(&self, args: &Value) -> bool {
        // POST keluar memakai kartu persetujuan yang sudah ada; GET baca
        // tetap longgar seperti sebelumnya.
        args["method"]
            .as_str()
            .is_some_and(|m| m.eq_ignore_ascii_case("POST"))
    }

    fn preview(&self, args: &Value) -> String {
        let url = args["url"].as_str().unwrap_or("");
        if self.requires_confirmation_for_args(args) {
            // Kartu adalah satu-satunya gerbang POST: isi yang akan
            // dikirim harus terlihat, bukan hanya URL-nya.
            let content_type = args["content_type"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("text/plain; charset=utf-8");
            let body = args["body"].as_str().unwrap_or("");
            let shown = if body.is_empty() {
                "(kosong)".to_string()
            } else {
                truncate_tool_result_text(body, 2_000)
            };
            format!(
                "fetch_page POST: {url}\nContent-Type: {content_type}\nBody ({} byte):\n{shown}",
                body.len()
            )
        } else {
            format!("fetch_page: {}", url)
        }
    }

    async fn execute(&self, args: &Value) -> Result<Value, String> {
        let url_raw = args["url"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "argumen 'url' wajib diisi".to_string())?;
        let method_post = match args["method"].as_str() {
            None => false,
            Some(m) if m.eq_ignore_ascii_case("GET") => false,
            Some(m) if m.eq_ignore_ascii_case("POST") => true,
            Some(m) => return Err(format!("method '{m}' tidak didukung (GET atau POST)")),
        };
        let mut body: Option<String> = if method_post {
            Some(args["body"].as_str().unwrap_or("").to_string())
        } else {
            None
        };
        let content_type = args["content_type"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("text/plain; charset=utf-8")
            .to_string();
        let max_bytes = args["max_chars"]
            .as_u64()
            .unwrap_or(25_000)
            .clamp(500, 100_000) as usize;

        let mut current = reqwest::Url::parse(url_raw)
            .map_err(|e| format!("URL tidak valid: {e}"))?;
        let mut raw_host = ssrf::raw_host_spelling(url_raw).map(str::to_string);
        let mut hops: Vec<String> = Vec::new();
        let mut post = method_post;

        // Redirect manual ≤5, dinilai ulang per hop sebelum connect.
        let res = loop {
            let client = if self.allow_private_for_tests {
                // Klien tes pun tidak boleh mengikuti redirect sendiri:
                // loop manual di bawah yang menilai tiap hop.
                reqwest::Client::builder()
                    .timeout(Duration::from_secs(15))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(|e| format!("Gagal membangun klien HTTP: {e}"))?
            } else {
                let pin = ssrf::resolve_and_pin(&current, raw_host.as_deref())
                    .await
                    .map_err(|sebab| {
                        deny_ssrf(current.host_str().unwrap_or("-"), sebab)
                    })?;
                let mut builder = reqwest::Client::builder()
                    .timeout(Duration::from_secs(15))
                    .redirect(reqwest::redirect::Policy::none())
                    .user_agent("OOPBoT-WebAccess/0.5 (Android Termux; Linux)");
                if let Some((domain, addr)) = pin {
                    // Connect ke IP ternilai; Host/SNI tetap nama asli.
                    builder = builder.resolve(&domain, addr);
                }
                builder
                    .build()
                    .map_err(|e| format!("Gagal membangun klien HTTP: {e}"))?
            };
            let mut req = if post {
                client
                    .post(current.clone())
                    .header(reqwest::header::CONTENT_TYPE, &content_type)
                    .body(body.clone().unwrap_or_default())
            } else {
                client.get(current.clone())
            };
            req = req
                .header(
                    "User-Agent",
                    "Mozilla/5.0 (compatible; OOPBoT/0.5; +https://github.com/Ahmadfauzi34/OOPBoT)",
                )
                .header(
                    "Accept",
                    "text/html,application/xhtml+xml,application/json,text/plain;q=0.9,*/*;q=0.8",
                );
            let res = req
                .send()
                .await
                .map_err(|e| format!("Gagal memuat URL '{}': {}", current, e))?;
            let status = res.status();
            if !status.is_redirection() {
                break res;
            }
            let Some(location) = res
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
            else {
                break res;
            };
            if hops.len() >= 5 {
                return Err("Terlalu banyak redirect (lebih dari 5 hop)".to_string());
            }
            let next = current
                .join(&location)
                .map_err(|e| format!("Redirect tidak valid: {e}"))?;
            if !self.allow_private_for_tests {
                ssrf::validate_redirect(&current, &next, &location).map_err(|sebab| {
                    deny_ssrf(next.host_str().unwrap_or("-"), sebab)
                })?;
            }
            // Satu aturan untuk semua status: hanya 303 (selalu GET)
            // dan 301/302 dari POST (menjadi GET, perilaku browser)
            // yang membuang body. Status redirect lain apa pun —
            // 300/304/305/307/308 dan seterusnya — mempertahankan
            // method+body di loop ini, jadi body yang disetujui
            // untuk origin ini tidak diteruskan ke origin lain
            // (beda skema, host, atau port) tanpa kartu baru.
            // Berhenti jujur; agen memanggil POST langsung ke tujuan
            // agar user menyetujui isi untuk origin itu.
            let downgrade_to_get =
                status.as_u16() == 303 || (post && matches!(status.as_u16(), 301 | 302));
            if post && !downgrade_to_get && !same_origin(&current, &next) {
                return Err(format!(
                    "Redirect {} POST ke origin lain dihentikan: body yang disetujui untuk {} tidak diteruskan ke {} tanpa persetujuan baru. Panggil fetch_page POST langsung ke {} agar kartu persetujuan baru tampil.",
                    status.as_u16(),
                    origin_label(&current),
                    origin_label(&next),
                    next
                ));
            }
            hops.push(current.to_string());
            if downgrade_to_get {
                post = false;
                body = None;
            }
            raw_host = ssrf::raw_host_spelling(&location).map(str::to_string);
            current = next;
        };

        let status = res.status();
        if status.as_u16() == 403 || status.as_u16() == 429 {
            return Err(format!(
                "Server memblokir atau membatasi permintaan (HTTP {}). Situs ini mungkin memerlukan browser atau API resmi.",
                status
            ));
        }
        if !status.is_success() {
            return Err(format!("Server mengembalikan status HTTP {}", status));
        }

        let content_type = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let raw_body = res.text().await.map_err(|e| e.to_string())?;
        let text = if content_type.is_empty()
            || content_type.contains("html")
            || content_type.contains("xml")
        {
            strip_html_tags(&raw_body)
        } else {
            raw_body
        };

        let clean = truncate_tool_result_text(&text, max_bytes);

        Ok(json!({
            "url": url_raw,
            "final_url": current.to_string(),
            "redirect_hops": hops,
            "status": status.as_u16(),
            "content": clean
        }))
    }
}
