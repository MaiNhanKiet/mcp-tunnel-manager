//! OAuth 2.1 authorization server + bearer-checking reverse proxy placed in front of Supergateway.
//! Pure std networking: one thread per connection.

use base64::{engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Cursor, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const ACCESS_TTL: u64 = 3600;
const REFRESH_TTL: u64 = 30 * 24 * 3600;
const CODE_TTL: u64 = 300;
const REQUEST_TTL: u64 = 300;
const MAX_PENDING: usize = 5;
const MAX_DCR_CLIENTS: usize = 50;
const SCOPE: &str = "mcp";
const MAX_HEAD: usize = 64 * 1024;
const MAX_BODY: usize = 1024 * 1024;
// Match Supergateway's 4 MiB JSON request limit.
const MAX_MCP_BODY: usize = 4 * 1024 * 1024;
const MAX_CHUNK_LINE: usize = 8192;
const MAX_CHUNK_OVERHEAD: usize = 1024 * 1024;

// ── Data model ───────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Client {
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
    #[serde(default)]
    secret_hash: Option<String>,
    name: String,
    redirect_uris: Vec<String>,
    manual: bool,
    created: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub id: String,
    pub client_id: String,
    pub client_name: String,
    pub created: u64,
    pub last_used: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct TokenRec {
    grant_id: String,
    client_id: String,
    refresh: bool,
    expires: u64,
}

#[derive(Serialize, Deserialize, Default, Debug)]
struct Store {
    #[serde(default)]
    clients: Vec<Client>,
    #[serde(default)]
    tokens: HashMap<String, TokenRec>,
    #[serde(default)]
    grants: Vec<Grant>,
}

struct Pending {
    id: String,
    key: String,
    client_id: String,
    client_name: String,
    redirect_uri: String,
    state: String,
    challenge: String,
    match_code: String,
    created: u64,
    decision: Option<bool>,
}

struct AuthCode {
    client_id: String,
    redirect_uri: String,
    challenge: String,
    expires: u64,
}

struct Inner {
    store: Store,
    pending: Vec<Pending>,
    codes: HashMap<String, AuthCode>,
    last_save: u64,
}

pub struct OAuth {
    path: PathBuf,
    inner: Mutex<Inner>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PendingView {
    pub id: String,
    pub client_name: String,
    pub redirect_host: String,
    pub match_code: String,
    pub created: u64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct OAuthState {
    pub manual_client_id: String,
    pub manual_client_secret: String,
    pub grants: Vec<Grant>,
    pub pending: Vec<PendingView>,
}

// ── Helpers ──────────────────────────────────────────────────

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn random_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest.as_slice())
}

fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    ct_eq(&pkce_challenge(verifier), challenge)
}

fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    // Length mismatch must not be truncated into a u8 (a 256-byte difference would vanish).
    let mut diff: u8 = if a.len() == b.len() { 0 } else { 1 };
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(v) => { out.push(v); i += 2; }
                    None => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~') {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

fn parse_qs(s: &str) -> Vec<(String, String)> {
    s.split('&').filter(|p| !p.is_empty()).map(|p| match p.split_once('=') {
        Some((k, v)) => (url_decode(k), url_decode(v)),
        None => (url_decode(p), String::new()),
    }).collect()
}

fn qget<'a>(q: &'a [(String, String)], key: &str) -> Option<&'a str> {
    q.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn redirect_host(uri: &str) -> String {
    let rest = uri.split_once("://").map(|(_, r)| r).unwrap_or(uri);
    rest.split(['/', '?', '#']).next().unwrap_or("").to_string()
}

fn redirect_allowed(client: &Client, uri: &str) -> bool {
    if client.manual {
        uri.starts_with("https://chatgpt.com/") || uri.starts_with("https://chat.openai.com/")
    } else {
        client.redirect_uris.iter().any(|u| u == uri)
    }
}

fn valid_dcr_redirect(uri: &str) -> bool {
    if uri.len() > 2000 || uri.chars().any(|c| c.is_whitespace() || c.is_control()) { return false; }
    if uri.starts_with("https://") && uri.len() > "https://".len() { return true; }
    for p in ["http://localhost", "http://127.0.0.1"] {
        if let Some(rest) = uri.strip_prefix(p) {
            return rest.is_empty() || rest.starts_with([':', '/', '?']);
        }
    }
    false
}

/// `provided` = secret presented by the client (None if none).
fn check_client_secret(client: &Client, provided: Option<&str>) -> bool {
    match provided {
        Some(secret) => {
            if client.manual {
                client.client_secret.as_deref().is_some_and(|s| ct_eq(s, secret))
            } else {
                client.secret_hash.as_deref().is_some_and(|h| ct_eq(h, &sha256_hex(secret)))
            }
        }
        None => client.manual || client.secret_hash.is_none(),
    }
}

fn persist_store(path: &PathBuf, store: &Store) {
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    let Ok(content) = serde_json::to_vec_pretty(store) else { return };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, content).is_ok() {
        let _ = fs::copy(&tmp, path);
        let _ = fs::remove_file(tmp);
    }
}

fn new_manual_client() -> Client {
    Client {
        client_id: format!("mcp-tunnel-{}", &Uuid::new_v4().simple().to_string()[..12]),
        client_secret: Some(random_token()),
        secret_hash: None,
        name: "ChatGPT (client thủ công)".into(),
        redirect_uris: vec![],
        manual: true,
        created: now(),
    }
}

fn prune(g: &mut Inner) {
    let t = now();
    g.pending.retain(|p| p.created + REQUEST_TTL > t);
    g.codes.retain(|_, c| c.expires > t);
    g.store.tokens.retain(|_, r| r.expires > t);
}

fn revoke_inner(store: &mut Store, grant_id: Option<&str>, client_id: Option<&str>) {
    let gone: Vec<String> = store.grants.iter()
        .filter(|g| grant_id.is_none_or(|id| g.id == id) && client_id.is_none_or(|c| g.client_id == c))
        .map(|g| g.id.clone()).collect();
    store.grants.retain(|g| !gone.contains(&g.id));
    store.tokens.retain(|_, r| !gone.contains(&r.grant_id));
}

fn issue_tokens(store: &mut Store, grant_id: &str, client_id: &str) -> (String, String) {
    let (access, refresh) = (random_token(), random_token());
    let t = now();
    store.tokens.insert(sha256_hex(&access), TokenRec { grant_id: grant_id.into(), client_id: client_id.into(), refresh: false, expires: t + ACCESS_TTL });
    store.tokens.insert(sha256_hex(&refresh), TokenRec { grant_id: grant_id.into(), client_id: client_id.into(), refresh: true, expires: t + REFRESH_TTL });
    (access, refresh)
}

// ── OAuth state API ──────────────────────────────────────────

impl OAuth {
    pub fn load(path: PathBuf) -> Self {
        let mut store: Store = fs::read_to_string(&path).ok()
            .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let mut dirty = false;
        let mut seen = false;
        store.clients.retain(|c| { if c.manual { let keep = !seen; seen = true; keep } else { true } });
        match store.clients.iter_mut().find(|c| c.manual) {
            None => { store.clients.insert(0, new_manual_client()); dirty = true; }
            Some(c) if c.client_secret.is_none() => { c.client_secret = Some(random_token()); dirty = true; }
            _ => {}
        }
        if dirty { persist_store(&path, &store); }
        OAuth { path, inner: Mutex::new(Inner { store, pending: vec![], codes: HashMap::new(), last_save: 0 }) }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, g: &Inner) { persist_store(&self.path, &g.store); }

    pub fn status(&self) -> OAuthState {
        let mut g = self.lock();
        prune(&mut g);
        let manual = g.store.clients.iter().find(|c| c.manual);
        let mut grants = g.store.grants.clone();
        grants.sort_by_key(|g| std::cmp::Reverse(g.last_used));
        OAuthState {
            manual_client_id: manual.map(|c| c.client_id.clone()).unwrap_or_default(),
            manual_client_secret: manual.and_then(|c| c.client_secret.clone()).unwrap_or_default(),
            grants,
            pending: g.pending.iter().filter(|p| p.decision.is_none()).map(view_of).collect(),
        }
    }

    pub fn decide(&self, id: &str, allow: bool) -> Result<(), String> {
        let mut g = self.lock();
        prune(&mut g);
        let p = g.pending.iter_mut().find(|p| p.id == id && p.decision.is_none())
            .ok_or_else(|| "Yêu cầu đã hết hạn hoặc đã được xử lý".to_string())?;
        p.decision = Some(allow);
        Ok(())
    }

    /// `None` revokes every grant and its tokens.
    pub fn revoke(&self, grant_id: Option<&str>) {
        let mut g = self.lock();
        revoke_inner(&mut g.store, grant_id, None);
        self.save(&g);
    }

    /// New secret for the manual client; its grants are revoked.
    pub fn reset_manual_secret(&self) {
        let mut g = self.lock();
        let Some(cid) = g.store.clients.iter().find(|c| c.manual).map(|c| c.client_id.clone()) else { return };
        revoke_inner(&mut g.store, None, Some(&cid));
        if let Some(c) = g.store.clients.iter_mut().find(|c| c.manual) { c.client_secret = Some(random_token()); }
        self.save(&g);
    }
}

fn view_of(p: &Pending) -> PendingView {
    PendingView {
        id: p.id.clone(),
        client_name: p.client_name.clone(),
        redirect_host: redirect_host(&p.redirect_uri),
        match_code: p.match_code.clone(),
        created: p.created,
    }
}

// ── HTTP plumbing ────────────────────────────────────────────

struct Req {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
}

impl Req {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

fn parse_head(head: &[u8]) -> Option<Req> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_string();
    let target = first.next()?.to_string();
    let version = first.next()?;
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1") || first.next().is_some()
        || !target.starts_with('/') || target.starts_with("//")
        || !target.bytes().all(|b| (33..=126).contains(&b))
        || !method.bytes().all(|b| b.is_ascii_uppercase()) { return None; }
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        let (k, v) = line.split_once(':')?;
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_\x60|~".contains(&b))
            || v.bytes().any(|b| (b < 32 && b != b'\t') || b == 127) { return None; }
        if matches!(k.to_ascii_lowercase().as_str(), "host" | "authorization" | "expect" | "content-length" | "transfer-encoding")
            && headers.iter().any(|(name, _)| name.eq_ignore_ascii_case(k)) { return None; }
        headers.push((k.to_string(), v.trim().to_string()));
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    Some(Req { method, path, query, headers })
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Returns (head bytes without the blank line, bytes already read past it).
fn read_head(s: &mut TcpStream) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(i) = find_head_end(&buf) { return if i <= MAX_HEAD { Some((buf[..i].to_vec(), buf[i + 4..].to_vec())) } else { None }; }
        if buf.len() > MAX_HEAD { return None; }
        let n = s.read(&mut chunk).ok()?;
        if n == 0 { return None; }
        buf.extend_from_slice(&chunk[..n]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyFraming { Length(usize), Chunked }

fn body_framing(req: &Req) -> Result<BodyFraming, u16> {
    let length = req.header("content-length");
    if let Some(te) = req.header("transfer-encoding") {
        // Do not allow ambiguous framing or unsupported transfer codings.
        if length.is_some() || !te.eq_ignore_ascii_case("chunked") { return Err(400); }
        return Ok(BodyFraming::Chunked);
    }
    match length {
        None => Ok(BodyFraming::Length(0)),
        Some(v) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) =>
            v.parse::<usize>().map(BodyFraming::Length).map_err(|_| 400),
        _ => Err(400),
    }
}

fn framing_label(req: &Req) -> &'static str {
    match body_framing(req) {
        Ok(BodyFraming::Chunked) => "chunked",
        Ok(BodyFraming::Length(_)) if req.header("content-length").is_some() => "content-length",
        Ok(_) => "no-body",
        Err(_) => "invalid-framing",
    }
}

fn chunk_line(reader: &mut impl BufRead, overhead: &mut usize) -> Result<Vec<u8>, u16> {
    let mut line = Vec::new();
    let n = reader.take((MAX_CHUNK_LINE + 1) as u64).read_until(b'\n', &mut line).map_err(|_| 400u16)?;
    if n > MAX_CHUNK_LINE || !line.ends_with(b"\r\n") { return Err(400); }
    *overhead = overhead.checked_add(n).ok_or(413u16)?;
    if *overhead > MAX_CHUNK_OVERHEAD { return Err(413); }
    line.truncate(n - 2);
    Ok(line)
}

fn decode_chunks(reader: &mut impl BufRead, max: usize) -> Result<Vec<u8>, u16> {
    let mut out = Vec::new();
    let mut overhead = 0usize;
    loop {
        let line = chunk_line(reader, &mut overhead)?;
        let hex = line.split(|&b| b == b';').next().ok_or(400u16)?;
        if hex.is_empty() || !hex.iter().all(u8::is_ascii_hexdigit) { return Err(400); }
        let size = usize::from_str_radix(std::str::from_utf8(hex).map_err(|_| 400u16)?, 16).map_err(|_| 413u16)?;
        if size == 0 {
            // Consume bounded trailers, never forward them to the Gateway.
            let before = overhead;
            loop {
                let trailer = chunk_line(reader, &mut overhead)?;
                if overhead - before > MAX_HEAD { return Err(413); }
                if trailer.is_empty() { return Ok(out); }
                if !trailer.contains(&b':') || trailer[0].is_ascii_whitespace()
                    || trailer.iter().any(|&b| (b < 32 && b != b'\t') || b == 127) { return Err(400); }
            }
        }
        let end = out.len().checked_add(size).filter(|&n| n <= max).ok_or(413u16)?;
        let start = out.len();
        out.resize(end, 0);
        reader.read_exact(&mut out[start..]).map_err(|_| 400u16)?;
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).map_err(|_| 400u16)?;
        if crlf != *b"\r\n" { return Err(400); }
        overhead += 2;
    }
}

fn read_body(s: &mut TcpStream, req: &Req, extra: Vec<u8>, max: usize) -> Result<Vec<u8>, u16> {
    let framing = body_framing(req)?;
    if matches!(framing, BodyFraming::Length(n) if n > max) { return Err(413); }
    if let Some(expect) = req.header("expect") {
        if !expect.eq_ignore_ascii_case("100-continue") { return Err(417); }
        // Cloudflare/HTTP clients may wait for 100 before sending a body.
        if extra.is_empty() && framing != BodyFraming::Length(0) {
            s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").map_err(|_| 400u16)?;
            s.flush().map_err(|_| 400u16)?;
        }
    }
    let mut reader = BufReader::new(Cursor::new(extra).chain(s));
    match framing {
        BodyFraming::Length(n) => {
            let mut body = vec![0; n];
            reader.read_exact(&mut body).map_err(|_| 400u16)?;
            Ok(body)
        }
        BodyFraming::Chunked => decode_chunks(&mut reader, max),
    }
}

fn base_url(req: &Req) -> String {
    let host = req.header("x-forwarded-host").or_else(|| req.header("host")).unwrap_or("localhost");
    let host = host.split(',').next().unwrap_or(host).trim();
    let proto = match req.header("x-forwarded-proto").map(|p| p.split(',').next().unwrap_or("").trim().to_ascii_lowercase()) {
        Some(p) if p == "http" || p == "https" => p,
        _ => if host.starts_with("127.0.0.1") || host.starts_with("localhost") { "http".into() } else { "https".into() },
    };
    format!("{proto}://{host}")
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK", 201 => "Created", 204 => "No Content", 302 => "Found", 400 => "Bad Request",
        401 => "Unauthorized", 413 => "Payload Too Large", 417 => "Expectation Failed", 429 => "Too Many Requests",
        502 => "Bad Gateway", _ => "Error",
    }
}

fn respond(s: &mut TcpStream, code: u16, ctype: &str, extra: &[(&str, String)], body: &[u8]) -> u16 {
    let length = if code == 204 { String::new() } else { format!("Content-Length: {}\r\n", body.len()) };
    let mut head = format!(
        "HTTP/1.1 {code} {}\r\nContent-Type: {ctype}\r\n{length}Connection: close\r\nCache-Control: no-store\r\n\
         Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Authorization, Content-Type, Mcp-Session-Id, Mcp-Protocol-Version\r\n\
         Access-Control-Expose-Headers: WWW-Authenticate, Mcp-Session-Id\r\n",
        status_text(code));
    for (k, v) in extra {
        let v: String = v.chars().filter(|c| *c != '\r' && *c != '\n').collect();
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body);
    let _ = s.flush();
    code
}

fn respond_json(s: &mut TcpStream, code: u16, extra: &[(&str, String)], v: Value) -> u16 {
    respond(s, code, "application/json; charset=utf-8", extra, v.to_string().as_bytes())
}

fn oauth_error(s: &mut TcpStream, code: u16, error: &str, desc: &str) -> u16 {
    respond_json(s, code, &[], json!({"error": error, "error_description": desc}))
}

fn html_page(title: &str, inner: &str, script: &str) -> String {
    format!(r#"<!doctype html><html lang="vi"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title><style>
*{{box-sizing:border-box}}body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:#0f1115;color:#e7e9ee;font-family:system-ui,-apple-system,"Segoe UI",sans-serif}}
.card{{width:min(440px,92vw);background:#181b22;border:1px solid #2a2f3a;border-radius:16px;padding:32px 28px;text-align:center;box-shadow:0 12px 40px rgba(0,0,0,.4)}}
h1{{font-size:20px;margin:0 0 8px}}p{{color:#aab1bf;line-height:1.55;margin:12px 0;font-size:14px}}
.name{{font-weight:600;color:#fff}}.code{{font-size:52px;letter-spacing:.18em;font-weight:700;margin:18px 0;color:#7cc4ff;font-variant-numeric:tabular-nums}}
.dot{{display:inline-block;width:8px;height:8px;border-radius:50%;background:#7cc4ff;margin-right:8px;animation:p 1.2s infinite}}@keyframes p{{50%{{opacity:.25}}}}
</style></head><body><div class="card">{inner}</div>{script}</body></html>"#)
}

fn respond_html(s: &mut TcpStream, code: u16, body: &str) -> u16 {
    respond(s, code, "text/html; charset=utf-8", &[], body.as_bytes())
}

fn html_error(s: &mut TcpStream, code: u16, msg: &str) -> u16 {
    respond_html(s, code, &html_page("Lỗi", &format!("<h1>Không thể tiếp tục</h1><p>{}</p>", html_escape(msg)), ""))
}

fn with_params(uri: &str, params: &[(&str, &str)]) -> String {
    let mut out = uri.to_string();
    let mut sep = if uri.contains('?') { '&' } else { '?' };
    for (k, v) in params {
        out.push(sep);
        sep = '&';
        out.push_str(&format!("{k}={}", url_encode(v)));
    }
    out
}

fn redirect_to(s: &mut TcpStream, location: String) -> u16 {
    respond(s, 302, "text/plain", &[("Location", location)], b"")
}

// ── Proxy ────────────────────────────────────────────────────

// This marker identifies only the manager's own health checks for log filtering.
// It never authorizes a request or changes the response status.
pub const HEALTH_PROBE_HEADER: &str = "x-mcp-internal-health-check";
#[derive(Clone)]
pub struct HealthProbe { marker: String, mcp_path: String }
impl HealthProbe {
    pub fn new(slug: &str) -> Self {
        Self { marker: random_token(), mcp_path: format!("/{slug}/mcp") }
    }
    pub fn header_value(&self) -> &str { &self.marker }
    fn expected(&self, req: &Req, status: u16) -> bool {
        req.method == "GET" && req.query.is_empty()
            && req.header("authorization").is_none()
            && body_framing(req) == Ok(BodyFraming::Length(0))
            && req.header(HEALTH_PROBE_HEADER).is_some_and(|v| ct_eq(v, &self.marker))
            && ((req.path == "/.well-known/oauth-authorization-server" && status == 200)
                || (req.path == self.mcp_path && status == 401))
    }
}

pub struct ProxyCtx {
    pub oauth: Arc<OAuth>,
    pub upstream_port: u16,
    pub notify: Arc<dyn Fn(&PendingView) + Send + Sync>,
    pub public_origin: Option<String>,
    pub instance_id: Option<String>,
    pub health_probe: Option<HealthProbe>,
    pub audit: Option<Arc<dyn Fn(&str, String) + Send + Sync>>,
}

impl ProxyCtx {
    fn log(&self, source: &str, line: String) {
        if let Some(audit) = &self.audit { audit(source, line); }
    }
}

pub struct Proxy {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Proxy {
    /// Binds 127.0.0.1 only. `port` 0 picks a free port (see `Proxy::port`).
    pub fn start(ctx: ProxyCtx, port: u16) -> Result<Proxy, String> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("Cổng OAuth proxy {port} đã được sử dụng: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let ctx = Arc::new(ctx);
        thread::spawn(move || {
            for conn in listener.incoming() {
                if flag.load(Ordering::SeqCst) { break; }
                if let Ok(stream) = conn {
                    let ctx = ctx.clone();
                    thread::spawn(move || handle(&ctx, stream));
                }
            }
        });
        Ok(Proxy { port, stop })
    }

    pub fn stop(&self) {
        if self.stop.swap(true, Ordering::SeqCst) { return; }
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_secs(1));
    }
}

impl Drop for Proxy {
    fn drop(&mut self) { self.stop(); }
}

fn http_method(req: &Req) -> &'static str {
    match req.method.as_str() {
        "GET" => "GET", "POST" => "POST", "DELETE" => "DELETE",
        "HEAD" => "HEAD", "OPTIONS" => "OPTIONS", _ => "OTHER",
    }
}

fn request_label(req: &Req) -> (&'static str, &'static str) {
    match req.path.as_str() {
        "/oauth/register" => ("OAuth", "/oauth/register"),
        "/oauth/authorize" => ("OAuth", "/oauth/authorize"),
        "/oauth/authorize/poll" => ("OAuth", "/oauth/authorize/poll"),
        "/oauth/token" => ("OAuth", "/oauth/token"),
        p if p.starts_with("/.well-known/oauth-protected-resource") => ("OAuth", "protected-resource metadata"),
        p if p.starts_with("/.well-known/oauth-authorization-server") || p.starts_with("/.well-known/openid-configuration") => ("OAuth", "authorization-server metadata"),
        _ => ("HTTP", "MCP endpoint"),
    }
}

fn handle(ctx: &ProxyCtx, mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
    let Some((head, extra)) = read_head(&mut s) else { return };
    let Some(req) = parse_head(&head) else {
        oauth_error(&mut s, 400, "invalid_request", "Yêu cầu HTTP không hợp lệ");
        ctx.log("HTTP", "Malformed HTTP request -> 400".into());
        return;
    };
    let (source, label) = request_label(&req);
    let status = dispatch(ctx, &mut s, &req, extra);
    // Successful MCP responses are logged as soon as their response headers arrive.
    // Do not flood the log with the browser's approval polling requests.
    if status != 0 && !(label == "/oauth/authorize/poll" && status == 200)
        && !ctx.health_probe.as_ref().is_some_and(|p| p.expected(&req, status)) {
        ctx.log(source, format!("{} {} [{}] -> HTTP {}", http_method(&req), label, framing_label(&req), status));
    }
}

fn dispatch(ctx: &ProxyCtx, s: &mut TcpStream, req: &Req, extra: Vec<u8>) -> u16 {
    let base = ctx.public_origin.clone().unwrap_or_else(||base_url(req));
    if let Some(origin)=&ctx.public_origin {
        let host=origin.trim_start_matches("https://");
        if !req.header("host").is_some_and(|h|h.eq_ignore_ascii_case(host)||h.eq_ignore_ascii_case(&format!("{host}:443"))){
            ctx.log("HTTP", "Cloudflare hostname mismatch (request host rejected)".into());
            return oauth_error(s,400,"invalid_request","Hostname không khớp Cloudflare Tunnel");
        }
    }
    if body_framing(req).is_err() {
        return oauth_error(s,400,"invalid_request","HTTP body framing không hợp lệ");
    }
    let path = req.path.as_str();
    if req.method == "OPTIONS" {
        return respond(s, 204, "text/plain", &[], b"");
    }
    let get = req.method == "GET";
    let post = req.method == "POST";
    if get && path.starts_with("/.well-known/oauth-protected-resource") {
        let suffix = &path["/.well-known/oauth-protected-resource".len()..];
        return respond_json(s, 200, &[], json!({
            "resource": format!("{base}{suffix}"), "authorization_servers": [base],
            "scopes_supported": [SCOPE], "bearer_methods_supported": ["header"],
            "resource_name": "MCP Tunnel Manager"}));
    }
    if get && (path.starts_with("/.well-known/oauth-authorization-server") || path.starts_with("/.well-known/openid-configuration")) {
        let extra=ctx.instance_id.as_ref().map(|id|vec![("X-MCP-Tunnel-Instance",id.clone())]).unwrap_or_default();
        return respond_json(s, 200, &extra, json!({
            "issuer": base, "authorization_endpoint": format!("{base}/oauth/authorize"),
            "token_endpoint": format!("{base}/oauth/token"), "registration_endpoint": format!("{base}/oauth/register"),
            "response_types_supported": ["code"], "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["client_secret_post", "client_secret_basic", "none"],
            "scopes_supported": [SCOPE], "client_id_metadata_document_supported": false}));
    }
    if post && path == "/oauth/register" {
        return match read_body(s, req, extra, MAX_BODY) {
            Ok(body) => route_register(ctx, s, &body),
            Err(c) => oauth_error(s, c, "invalid_request", "Nội dung yêu cầu không hợp lệ"),
        };
    }
    if get && path == "/oauth/authorize" { return route_authorize(ctx, s, req); }
    if get && path == "/oauth/authorize/poll" { return route_poll(ctx, s, req); }
    if post && path == "/oauth/token" {
        return match read_body(s, req, extra, MAX_BODY) {
            Ok(body) => route_token(ctx, s, req, &body),
            Err(c) => oauth_error(s, c, "invalid_request", "Nội dung yêu cầu không hợp lệ"),
        };
    }
    protected(ctx, s, req, extra, &base)
}

fn route_register(ctx: &ProxyCtx, s: &mut TcpStream, body: &[u8]) -> u16 {
    let Ok(v) = serde_json::from_slice::<Value>(body) else {
        return oauth_error(s, 400, "invalid_client_metadata", "JSON không hợp lệ");
    };
    let uris: Vec<String> = v["redirect_uris"].as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    if uris.is_empty() || uris.len() > 10 || uris.iter().any(|u| !valid_dcr_redirect(u)) {
        return oauth_error(s, 400, "invalid_redirect_uri", "redirect_uris phải là https:// hoặc http://localhost");
    }
    let method = v["token_endpoint_auth_method"].as_str().unwrap_or("client_secret_basic").to_string();
    if !matches!(method.as_str(), "none" | "client_secret_post" | "client_secret_basic") {
        return oauth_error(s, 400, "invalid_client_metadata", "token_endpoint_auth_method không được hỗ trợ");
    }
    let name = v["client_name"].as_str().unwrap_or("").trim().to_string();
    if name.chars().count() > 80 {
        return oauth_error(s, 400, "invalid_client_metadata", "client_name quá dài (tối đa 80 ký tự)");
    }
    let name = if name.is_empty() { "Ứng dụng không tên".to_string() } else { name };
    let client_id = format!("dcr-{}", &Uuid::new_v4().simple().to_string()[..24]);
    let secret = if method == "none" { None } else { Some(random_token()) };
    let created = now();
    {
        let mut g = ctx.oauth.lock();
        g.store.clients.push(Client {
            client_id: client_id.clone(), client_secret: None, secret_hash: secret.as_deref().map(sha256_hex),
            name: name.clone(), redirect_uris: uris.clone(), manual: false, created,
        });
        // Registration is public, so it must never evict a client the user has approved:
        // only clients without grants are dropped; if every slot holds an approved client, refuse.
        loop {
            let dcr_count = g.store.clients.iter().filter(|c| !c.manual).count();
            if dcr_count <= MAX_DCR_CLIENTS { break; }
            let victim = g.store.clients.iter()
                .filter(|c| !c.manual && !g.store.grants.iter().any(|gr| gr.client_id == c.client_id))
                .min_by_key(|c| c.created).map(|c| c.client_id.clone());
            match victim {
                Some(id) => g.store.clients.retain(|c| c.client_id != id),
                None => {
                    g.store.clients.retain(|c| c.client_id != client_id);
                    drop(g);
                    return oauth_error(s, 429, "temporarily_unavailable", "Đã đạt giới hạn ứng dụng đăng ký. Thu hồi bớt phiên trong MCP Tunnel Manager.");
                }
            }
        }
        ctx.oauth.save(&g);
    }
    let mut out = json!({
        "client_id": client_id, "client_id_issued_at": created, "redirect_uris": uris,
        "token_endpoint_auth_method": method, "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"], "client_name": name});
    if let Some(sec) = secret {
        out["client_secret"] = json!(sec);
        out["client_secret_expires_at"] = json!(0);
    }
    respond_json(s, 201, &[], out)
}

fn route_authorize(ctx: &ProxyCtx, s: &mut TcpStream, req: &Req) -> u16 {
    let q = parse_qs(&req.query);
    let client = {
        let g = ctx.oauth.lock();
        qget(&q, "client_id").and_then(|id| g.store.clients.iter().find(|c| c.client_id == id).cloned())
    };
    let Some(client) = client else { return html_error(s, 400, "client_id không hợp lệ hoặc chưa được đăng ký.") };
    let redirect_uri = qget(&q, "redirect_uri").unwrap_or("").to_string();
    if redirect_uri.is_empty() || !redirect_allowed(&client, &redirect_uri) {
        return html_error(s, 400, "redirect_uri không được phép cho ứng dụng này.");
    }
    let state = qget(&q, "state").unwrap_or("").to_string();
    let fail = |s: &mut TcpStream, error: &str, desc: &str| {
        let mut params = vec![("error", error), ("error_description", desc)];
        if !state.is_empty() { params.push(("state", state.as_str())); }
        redirect_to(s, with_params(&redirect_uri, &params))
    };
    if qget(&q, "response_type") != Some("code") {
        return fail(s, "unsupported_response_type", "Chỉ hỗ trợ response_type=code");
    }
    let challenge = qget(&q, "code_challenge").unwrap_or("").to_string();
    if challenge.is_empty() || qget(&q, "code_challenge_method") != Some("S256") {
        return fail(s, "invalid_request", "Cần PKCE với code_challenge_method=S256");
    }
    let created = {
        let mut g = ctx.oauth.lock();
        prune(&mut g);
        if g.pending.len() >= MAX_PENDING { None } else {
            let n = u32::from_le_bytes(Uuid::new_v4().as_bytes()[..4].try_into().unwrap());
            let p = Pending {
                id: Uuid::new_v4().simple().to_string(), key: random_token(), client_id: client.client_id.clone(),
                client_name: client.name.clone(), redirect_uri: redirect_uri.clone(), state: state.clone(), challenge,
                match_code: format!("{:04}", n % 10000), created: now(), decision: None,
            };
            let out = (view_of(&p), p.key.clone());
            g.pending.push(p);
            Some(out)
        }
    };
    let Some((view, key)) = created else {
        return html_error(s, 429, "Có quá nhiều yêu cầu đang chờ. Hãy thử lại sau ít phút.");
    };
    (ctx.notify)(&view);
    let inner = format!(
        r#"<h1>Xác nhận trong MCP Tunnel Manager</h1><p>Ứng dụng <span class="name">{}</span> muốn truy cập các MCP của bạn.</p>
<div class="code">{}</div>
<p>Mở ứng dụng MCP Tunnel Manager trên máy tính và bấm Cho phép. Mã xác nhận phải trùng với mã hiển thị trong ứng dụng.</p>
<p id="msg"><span class="dot"></span>Đang chờ xác nhận...</p>"#, html_escape(&view.client_name), view.match_code);
    let script = format!(r#"<script>
var ID="{}",K="{key}",stop=false;
function tick(){{ if(stop)return;
 fetch("/oauth/authorize/poll?id="+ID+"&key="+K,{{cache:"no-store"}}).then(function(r){{return r.json()}}).then(function(j){{
  if((j.status==="approved"||j.status==="denied")&&j.redirect){{stop=true;location.replace(j.redirect);return}}
  if(j.status==="expired"){{stop=true;document.getElementById("msg").textContent="Yêu cầu đã hết hạn. Hãy quay lại ứng dụng AI và thử kết nối lại.";return}}
  setTimeout(tick,1500)}}).catch(function(){{setTimeout(tick,3000)}})}}
tick();
</script>"#, view.id);
    respond_html(s, 200, &html_page("Xác nhận trong MCP Tunnel Manager", &inner, &script))
}

fn route_poll(ctx: &ProxyCtx, s: &mut TcpStream, req: &Req) -> u16 {
    let q = parse_qs(&req.query);
    let (id, key) = (qget(&q, "id").unwrap_or(""), qget(&q, "key").unwrap_or(""));
    let reply = {
        let mut g = ctx.oauth.lock();
        prune(&mut g);
        match g.pending.iter().position(|p| p.id == id && ct_eq(&p.key, key)) {
            None => json!({"status": "expired"}),
            Some(idx) => match g.pending[idx].decision {
                None => json!({"status": "pending"}),
                Some(allow) => {
                    let p = g.pending.remove(idx);
                    let mut params: Vec<(&str, &str)> = vec![];
                    let code = random_token();
                    if allow {
                        params.push(("code", code.as_str()));
                    } else {
                        params.push(("error", "access_denied"));
                        params.push(("error_description", "Người dùng đã từ chối"));
                    }
                    if !p.state.is_empty() { params.push(("state", p.state.as_str())); }
                    let redirect = with_params(&p.redirect_uri, &params);
                    if allow {
                        g.codes.insert(code.clone(), AuthCode {
                            client_id: p.client_id, redirect_uri: p.redirect_uri, challenge: p.challenge, expires: now() + CODE_TTL,
                        });
                    }
                    json!({"status": if allow {"approved"} else {"denied"}, "redirect": redirect})
                }
            },
        }
    };
    respond_json(s, 200, &[], reply)
}

type TokenResult = Result<(String, String), (&'static str, &'static str)>;

fn exchange_code(g: &mut Inner, client: &Client, form: &[(String, String)]) -> TokenResult {
    let code = qget(form, "code").ok_or(("invalid_request", "Thiếu code"))?;
    let verifier = qget(form, "code_verifier").ok_or(("invalid_request", "Thiếu code_verifier"))?;
    let rec = g.codes.remove(code).ok_or(("invalid_grant", "Code không hợp lệ hoặc đã dùng"))?;
    if rec.expires <= now() { return Err(("invalid_grant", "Code đã hết hạn")); }
    if rec.client_id != client.client_id { return Err(("invalid_grant", "Code không thuộc client này")); }
    if qget(form, "redirect_uri") != Some(rec.redirect_uri.as_str()) { return Err(("invalid_grant", "redirect_uri không khớp")); }
    if !pkce_matches(verifier, &rec.challenge) { return Err(("invalid_grant", "code_verifier không khớp")); }
    let t = now();
    let grant = Grant { id: random_token()[..24].to_string(), client_id: client.client_id.clone(), client_name: client.name.clone(), created: t, last_used: t };
    let gid = grant.id.clone();
    g.store.grants.push(grant);
    Ok(issue_tokens(&mut g.store, &gid, &client.client_id))
}

fn exchange_refresh(g: &mut Inner, client: &Client, form: &[(String, String)]) -> TokenResult {
    let token = qget(form, "refresh_token").ok_or(("invalid_request", "Thiếu refresh_token"))?;
    let hash = sha256_hex(token);
    let rec = g.store.tokens.get(&hash).cloned()
        .filter(|r| r.refresh && r.expires > now() && r.client_id == client.client_id
            && g.store.grants.iter().any(|gr| gr.id == r.grant_id))
        .ok_or(("invalid_grant", "refresh_token không hợp lệ"))?;
    g.store.tokens.remove(&hash);
    Ok(issue_tokens(&mut g.store, &rec.grant_id, &client.client_id))
}

fn route_token(ctx: &ProxyCtx, s: &mut TcpStream, req: &Req, body: &[u8]) -> u16 {
    let form = parse_qs(&String::from_utf8_lossy(body));
    let mut client_id = qget(&form, "client_id").map(String::from);
    let mut secret = qget(&form, "client_secret").filter(|v| !v.is_empty()).map(String::from);
    if let Some(basic) = req.header("authorization").and_then(|a| a.strip_prefix("Basic ").or_else(|| a.strip_prefix("basic "))) {
        if let Some(decoded) = STANDARD.decode(basic.trim()).ok().and_then(|b| String::from_utf8(b).ok()) {
            if let Some((u, p)) = decoded.split_once(':') {
                client_id = Some(url_decode(u));
                secret = Some(url_decode(p));
            }
        }
    }
    let result = {
        let mut g = ctx.oauth.lock();
        prune(&mut g);
        let client = client_id.as_deref().and_then(|id| g.store.clients.iter().find(|c| c.client_id == id).cloned());
        match client {
            None => Err(("invalid_client", "Client không tồn tại")),
            Some(c) if !check_client_secret(&c, secret.as_deref()) => Err(("invalid_client", "Sai client secret")),
            Some(c) => {
                let r = match qget(&form, "grant_type") {
                    Some("authorization_code") => exchange_code(&mut g, &c, &form),
                    Some("refresh_token") => exchange_refresh(&mut g, &c, &form),
                    Some(_) => Err(("unsupported_grant_type", "grant_type không được hỗ trợ")),
                    None => Err(("invalid_request", "Thiếu grant_type")),
                };
                if r.is_ok() { ctx.oauth.save(&g); }
                r
            }
        }
    };
    match result {
        Ok((access, refresh)) => respond_json(s, 200, &[], json!({
            "access_token": access, "token_type": "Bearer", "expires_in": ACCESS_TTL, "refresh_token": refresh, "scope": SCOPE})),
        Err(("invalid_client", d)) => oauth_error(s, 401, "invalid_client", d),
        Err((e, d)) => oauth_error(s, 400, e, d),
    }
}

fn authorize_bearer(oauth: &OAuth, token: &str) -> bool {
    let mut g = oauth.lock();
    let t = now();
    let hash = sha256_hex(token);
    let Some(rec) = g.store.tokens.get(&hash).cloned().filter(|r| !r.refresh && r.expires > t) else { return false };
    let Some(grant) = g.store.grants.iter_mut().find(|gr| gr.id == rec.grant_id) else { return false };
    grant.last_used = t;
    if t >= g.last_save + 60 {
        g.last_save = t;
        oauth.save(&g);
    }
    true
}

fn mcp_method(body: &[u8]) -> &'static str {
    let Ok(v) = serde_json::from_slice::<Value>(body) else { return "other"; };
    if v.is_array() { return "batch"; }
    match v["method"].as_str() {
        Some("initialize") => "initialize",
        Some("notifications/initialized") => "notifications/initialized",
        Some("tools/list") => "tools/list",
        Some("tools/call") => "tools/call",
        Some("resources/list") => "resources/list",
        Some("resources/read") => "resources/read",
        Some("prompts/list") => "prompts/list",
        Some("prompts/get") => "prompts/get",
        Some("ping") => "ping",
        _ => "other",
    }
}

// The local OAuth listener handles exactly one HTTP request per TCP connection.
// An upstream SDK can nevertheless return keep-alive (especially for SSE).
// Frame the response ourselves and close after its actual message boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResponseFraming {
    Empty,
    Length(u64),
    Chunked,
    UntilEof,
}

impl ResponseFraming {
    fn label(self) -> &'static str {
        match self {
            Self::Empty => "no-body",
            Self::Length(_) => "content-length",
            Self::Chunked => "chunked",
            Self::UntilEof => "close-delimited",
        }
    }
}

struct ResponsePlan {
    status: u16,
    head: Vec<u8>,
    framing: ResponseFraming,
    format: &'static str,
}

fn plan_response(head: &[u8], method: &str) -> Option<ResponsePlan> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.splitn(3, ' ');
    if !matches!(first.next()?, "HTTP/1.0" | "HTTP/1.1") { return None; }
    let code = first.next()?;
    if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let status = code.parse::<u16>().ok().filter(|n| (200..=599).contains(n))?;
    let reason = first.next().unwrap_or("");
    if reason.bytes().any(|b| (b < 32 && b != b'\t') || b == 127) { return None; }
    let mut headers: Vec<(&str, &str)> = Vec::new();
    let mut length = None;
    let mut chunked = false;
    let mut connection_headers = Vec::new();
    let mut content_type = "";
    for line in lines {
        let (k, v) = line.split_once(':')?;
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_\x60|~".contains(&b))
            || v.bytes().any(|b| (b < 32 && b != b'\t') || b == 127) { return None; }
        let v = v.trim();
        match k.to_ascii_lowercase().as_str() {
            "content-length" => {
                if length.is_some() || v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) { return None; }
                length = Some(v.parse::<u64>().ok()?);
            }
            "transfer-encoding" => {
                // Only the supported HTTP/1.1 framing coding is accepted.
                if chunked || !v.eq_ignore_ascii_case("chunked") { return None; }
                chunked = true;
            }
            "connection" => connection_headers.extend(v.split(',').map(|part| part.trim().to_ascii_lowercase())),
            "content-type" => content_type = v,
            _ => {}
        }
        headers.push((k, v));
    }
    if chunked && length.is_some() { return None; }
    let framing = if method == "HEAD" || matches!(status, 204 | 205 | 304) {
        ResponseFraming::Empty
    } else if chunked {
        ResponseFraming::Chunked
    } else if let Some(n) = length {
        ResponseFraming::Length(n)
    } else {
        ResponseFraming::UntilEof
    };
    let content_type = content_type.to_ascii_lowercase();
    let format = if content_type.starts_with("text/event-stream") { "SSE" }
        else if content_type.starts_with("application/json") { "JSON" }
        else { "other" };

    let mut out = format!("HTTP/1.1 {status} {reason}\r\n");
    for (k, v) in headers {
        let name = k.to_ascii_lowercase();
        if matches!(name.as_str(), "connection" | "keep-alive" | "proxy-connection"
            | "transfer-encoding" | "content-length" | "trailer" | "te" | "upgrade"
            | "proxy-authenticate" | "proxy-authorization" | "cache-control" | "x-accel-buffering")
            || connection_headers.contains(&name) { continue; }
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    match framing {
        ResponseFraming::Length(n) => out.push_str(&format!("Content-Length: {n}\r\n")),
        ResponseFraming::Chunked => out.push_str("Transfer-Encoding: chunked\r\n"),
        ResponseFraming::Empty if status == 205 => out.push_str("Content-Length: 0\r\n"),
        _ => {}
    }
    // Authenticated tool responses must never be cached. SSE should not be buffered.
    out.push_str("Cache-Control: no-store, no-transform\r\n");
    if format == "SSE" { out.push_str("X-Accel-Buffering: no\r\n"); }
    out.push_str("Connection: close\r\n\r\n");
    Some(ResponsePlan { status, head: out.into_bytes(), framing, format })
}

fn response_framing_error() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid upstream HTTP body framing")
}

fn copy_exact_response(reader: &mut impl Read, writer: &mut impl Write, len: u64) -> std::io::Result<u64> {
    let mut limited = reader.take(len);
    let copied = std::io::copy(&mut limited, writer)?;
    if copied != len { return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "truncated upstream body")); }
    Ok(copied)
}

fn response_chunk_line(reader: &mut impl BufRead) -> std::io::Result<Vec<u8>> {
    let mut line = Vec::new();
    let n = reader.take((MAX_CHUNK_LINE + 1) as u64).read_until(b'\n', &mut line)?;
    if n > MAX_CHUNK_LINE || !line.ends_with(b"\r\n") { return Err(response_framing_error()); }
    line.truncate(n - 2);
    Ok(line)
}

// Stream each chunk immediately, without buffering an entire SSE response.
// Consume the terminating chunk and bounded trailers; do not wait for TCP EOF.
fn copy_chunked_response(reader: &mut impl BufRead, writer: &mut impl Write) -> std::io::Result<u64> {
    let mut copied = 0u64;
    loop {
        let line = response_chunk_line(reader)?;
        let hex = line.split(|&b| b == b';').next().ok_or_else(response_framing_error)?;
        if hex.is_empty() || !hex.iter().all(u8::is_ascii_hexdigit) { return Err(response_framing_error()); }
        let hex = std::str::from_utf8(hex).map_err(|_| response_framing_error())?;
        let size = u64::from_str_radix(hex, 16).map_err(|_| response_framing_error())?;
        if size == 0 {
            let mut trailer_bytes = 0usize;
            loop {
                let trailer = response_chunk_line(reader)?;
                trailer_bytes = trailer_bytes.checked_add(trailer.len() + 2).ok_or_else(response_framing_error)?;
                if trailer_bytes > MAX_HEAD { return Err(response_framing_error()); }
                if trailer.is_empty() { break; }
                if !trailer.contains(&b':') || trailer[0].is_ascii_whitespace()
                    || trailer.iter().any(|&b| (b < 32 && b != b'\t') || b == 127) {
                    return Err(response_framing_error());
                }
            }
            writer.write_all(b"0\r\n\r\n")?;
            writer.flush()?;
            return Ok(copied);
        }
        // Canonical chunk framing; omit chunk extensions and hop-by-hop trailers.
        write!(writer, "{size:x}\r\n")?;
        copy_exact_response(reader, writer, size)?;
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf)?;
        if crlf != *b"\r\n" { return Err(response_framing_error()); }
        writer.write_all(b"\r\n")?;
        writer.flush()?;
        copied = copied.checked_add(size).ok_or_else(response_framing_error)?;
    }
}

fn forward_response_body(reader: &mut impl BufRead, writer: &mut impl Write, framing: ResponseFraming) -> std::io::Result<u64> {
    match framing {
        ResponseFraming::Empty => Ok(0),
        ResponseFraming::Length(n) => copy_exact_response(reader, writer, n),
        ResponseFraming::Chunked => copy_chunked_response(reader, writer),
        ResponseFraming::UntilEof => std::io::copy(reader, writer),
    }
}

fn protected(ctx: &ProxyCtx, s: &mut TcpStream, req: &Req, extra: Vec<u8>, base: &str) -> u16 {
    let bearer = req.header("authorization").and_then(|a| {
        let (scheme, rest) = a.split_once(' ')?;
        scheme.eq_ignore_ascii_case("bearer").then(|| rest.trim().to_string())
    });
    if !bearer.as_deref().is_some_and(|t| authorize_bearer(&ctx.oauth, t)) {
        let sent = bearer.is_some();
        let mut www = format!(r#"Bearer realm="mcp", resource_metadata="{base}/.well-known/oauth-protected-resource{}", scope="{SCOPE}""#, req.path);
        if sent { www.push_str(r#", error="invalid_token""#); }
        return respond_json(s, 401, &[("WWW-Authenticate", www)], json!({
            "error": if sent { "invalid_token" } else { "unauthorized" },
            "error_description": if sent { "Token không hợp lệ hoặc đã hết hạn" } else { "Cần Authorization: Bearer token" }}));
    }
    // Read exactly one complete request. Do not copy an unbounded client byte stream
    // into the trusted Gateway: it could contain another unauthenticated request.
    let body = match read_body(s, req, extra, MAX_MCP_BODY) {
        Ok(body) => body,
        Err(code) => return oauth_error(s, code, "invalid_request", "MCP HTTP body không hợp lệ"),
    };
    let rpc = mcp_method(&body);
    let unavailable = |s: &mut TcpStream| respond_json(s, 502, &[], json!({"error": "gateway_unavailable", "error_description": "Gateway không trả về phản hồi HTTP hợp lệ"}));
    let Ok(mut up) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], ctx.upstream_port)), Duration::from_secs(3)) else {
        return unavailable(s);
    };
    let _ = up.set_write_timeout(Some(Duration::from_secs(30)));
    let target = if req.query.is_empty() { req.path.clone() } else { format!("{}?{}", req.path, req.query) };
    let mut out = format!("{} {} HTTP/1.1\r\n", req.method, target);
    let connection_headers: Vec<String> = req.headers.iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("connection"))
        .flat_map(|(_, v)| v.split(',').map(|v| v.trim().to_ascii_lowercase()))
        .collect();
    for (k, v) in &req.headers {
        let name = k.to_ascii_lowercase();
        if matches!(name.as_str(), "authorization" | "proxy-authorization" | "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "content-length" | "trailer" | "te" | "upgrade" | "expect")
            || name == HEALTH_PROBE_HEADER || connection_headers.contains(&name) { continue; }
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    // Preserve MCP-Session-Id, MCP-Protocol-Version, Accept and Content-Type.
    // Forward the decoded payload using a single canonical Content-Length.
    out.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    if up.write_all(out.as_bytes()).is_err() || up.write_all(&body).is_err() { return unavailable(s); }

    // Normalize response headers and stream only this message's framed body.
    let Some((response_head, rest)) = read_head(&mut up) else { return unavailable(s); };
    let Some(plan) = plan_response(&response_head, &req.method) else {
        ctx.log("HTTP", format!("MCP {rpc}: invalid upstream response headers"));
        return unavailable(s);
    };
    ctx.log("HTTP", format!("{} MCP {} [{}; auth OK] -> HTTP {} ({}; {})", http_method(req), rpc, framing_label(req), plan.status, plan.format, plan.framing.label()));
    if s.write_all(&plan.head).is_err() {
        ctx.log("HTTP", format!("MCP {rpc}: client disconnected before response"));
        return 0;
    }
    let _ = s.flush();
    let result = {
        let mut reader = BufReader::new(Cursor::new(rest).chain(&mut up));
        forward_response_body(&mut reader, s, plan.framing)
    };
    match result {
        Ok(bytes) => {
            let _ = s.flush();
            ctx.log("HTTP", format!("MCP {rpc}: response complete ({bytes} bytes; Connection: close)"));
        }
        Err(err) => ctx.log("HTTP", format!("MCP {rpc}: response interrupted ({:?})", err.kind())),
    }
    let _ = up.shutdown(Shutdown::Both);
    let _ = s.shutdown(Shutdown::Write);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mcp-oauth-test-{}-{name}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir.join("oauth.json")
    }

    #[test]
    fn pkce_rfc7636_vector() {
        let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(pkce_challenge(v), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(pkce_matches(v, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(!pkce_matches("wrong", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
    }

    #[test]
    fn url_helpers() {
        assert_eq!(url_decode("a%20b+c%2Fd%zz%4"), "a b c/d%zz%4");
        assert_eq!(url_encode("a b/c~d-e_f.g"), "a%20b%2Fc~d-e_f.g");
        assert_eq!(url_decode(&url_encode("https://x.y/z?q=1&r=ü")), "https://x.y/z?q=1&r=ü");
        let q = parse_qs("a=1&b=hello+world&c=%26&d");
        assert_eq!(qget(&q, "a"), Some("1"));
        assert_eq!(qget(&q, "b"), Some("hello world"));
        assert_eq!(qget(&q, "c"), Some("&"));
        assert_eq!(qget(&q, "d"), Some(""));
        assert_eq!(html_escape("<a href=\"x\">&'"), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;");
        assert!(ct_eq("abc", "abc") && !ct_eq("abc", "abd") && !ct_eq("abc", "abcd"));
    }

    #[test]
    fn parses_request_head() {
        let r = parse_head(b"POST /a/mcp?x=1 HTTP/1.1\r\nHost: h:1\r\nauthorization: Bearer t\r\nContent-Length: 5").unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.query.as_str()), ("POST", "/a/mcp", "x=1"));
        assert_eq!(r.header("Authorization"), Some("Bearer t"));
        assert_eq!(r.header("content-length"), Some("5"));
        assert!(parse_head(b"garbage").is_none());
        assert_eq!(base_url(&r), "https://h:1");
        let r = parse_head(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:8001").unwrap();
        assert_eq!(base_url(&r), "http://127.0.0.1:8001");
        let r = parse_head(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:8001\r\nX-Forwarded-Host: a.ngrok.app\r\nX-Forwarded-Proto: https").unwrap();
        assert_eq!(base_url(&r), "https://a.ngrok.app");
    }

    fn client(manual: bool, secret: Option<&str>) -> Client {
        Client {
            client_id: "c".into(), client_secret: if manual { secret.map(String::from) } else { None },
            secret_hash: if manual { None } else { secret.map(sha256_hex) },
            name: "n".into(), redirect_uris: vec!["https://app.example/cb".into()], manual, created: 0,
        }
    }

    #[test]
    fn secret_rules() {
        let m = client(true, Some("s3"));
        assert!(check_client_secret(&m, Some("s3")));
        assert!(!check_client_secret(&m, Some("bad")));
        assert!(check_client_secret(&m, None));
        let d = client(false, Some("s4"));
        assert!(check_client_secret(&d, Some("s4")));
        assert!(!check_client_secret(&d, Some("bad")));
        assert!(!check_client_secret(&d, None));
        let public = client(false, None);
        assert!(check_client_secret(&public, None));
        assert!(!check_client_secret(&public, Some("x")));
    }

    #[test]
    fn redirect_rules() {
        let m = client(true, Some("s"));
        assert!(redirect_allowed(&m, "https://chatgpt.com/connector_platform_oauth_redirect"));
        assert!(redirect_allowed(&m, "https://chat.openai.com/aip/x/oauth/callback"));
        assert!(!redirect_allowed(&m, "https://chatgpt.com.evil.io/cb"));
        assert!(!redirect_allowed(&m, "https://evil.io/"));
        let d = client(false, None);
        assert!(redirect_allowed(&d, "https://app.example/cb"));
        assert!(!redirect_allowed(&d, "https://app.example/cb2"));
        assert!(valid_dcr_redirect("https://a.b/cb") && valid_dcr_redirect("http://localhost:3000/cb") && valid_dcr_redirect("http://127.0.0.1/x"));
        assert!(!valid_dcr_redirect("http://evil.com/cb") && !valid_dcr_redirect("http://localhost.evil.com/") && !valid_dcr_redirect("javascript:alert(1)"));
    }

    #[test]
    fn load_creates_single_manual_client_and_resets() {
        let path = tmp_path("load");
        let o = OAuth::load(path.clone());
        let s1 = o.status();
        assert!(s1.manual_client_id.starts_with("mcp-tunnel-") && s1.manual_client_secret.len() == 64);
        let o2 = OAuth::load(path);
        assert_eq!(o2.status().manual_client_id, s1.manual_client_id);
        o2.reset_manual_secret();
        assert_ne!(o2.status().manual_client_secret, s1.manual_client_secret);
    }

    #[test]
    fn ct_eq_length_is_not_truncated() {
        let secret = "abc";
        let padded = format!("{secret}{}", "\0".repeat(256));
        assert!(ct_eq(secret, secret));
        assert!(!ct_eq(secret, &padded));
        assert!(!ct_eq(&padded, secret));
    }

    /// Public DCR must not be able to push out a client the user approved (and revoke its sessions).
    #[test]
    fn dcr_flood_never_evicts_approved_clients() {
        let oauth = Arc::new(OAuth::load(tmp_path("dcr-flood")));
        let proxy = Proxy::start(ProxyCtx { oauth: oauth.clone(), upstream_port: 1, notify: Arc::new(|_| {}), public_origin: None, instance_id: None, health_probe: None, audit: None }, 0).unwrap();
        let reg = |name: &str| post(proxy.port, "/oauth/register", "application/json",
            &format!(r#"{{"redirect_uris":["https://chatgpt.com/cb"],"token_endpoint_auth_method":"none","client_name":"{name}"}}"#), "");
        let (st, _, body) = reg("ChatGPT");
        assert_eq!(st, 201);
        let approved = between(&body, "\"client_id\":\"", "\"").to_string();
        {
            let mut g = oauth.lock();
            g.store.grants.push(Grant { id: "g1".into(), client_id: approved.clone(), client_name: "ChatGPT".into(), created: now(), last_used: now() });
        }
        for i in 0..(MAX_DCR_CLIENTS + 5) { assert_eq!(reg(&format!("spam{i}")).0, 201); }
        let g = oauth.lock();
        assert!(g.store.clients.iter().any(|c| c.client_id == approved), "approved client was evicted");
        assert!(g.store.grants.iter().any(|gr| gr.id == "g1"), "approved grant was revoked");
        assert!(g.store.clients.iter().filter(|c| !c.manual).count() <= MAX_DCR_CLIENTS);
    }

    #[test]
    fn chunked_framing_and_limits() {
        let valid = b"3;ext=x\r\nabc\r\n2\r\nde\r\n0\r\nX-Test: v\r\n\r\n";
        assert_eq!(decode_chunks(&mut BufReader::new(&valid[..]), 5).unwrap(), b"abcde");
        assert_eq!(decode_chunks(&mut BufReader::new(&valid[..]), 4), Err(413));
        assert_eq!(decode_chunks(&mut BufReader::new(&b"3\r\nabcxx0\r\n\r\n"[..]), 100), Err(400));
        assert_eq!(decode_chunks(&mut BufReader::new(&b"ZZ\r\n"[..]), 100), Err(400));
        assert_eq!(decode_chunks(&mut BufReader::new(&b"0\r\n"[..]), 100), Err(400));
        let req = parse_head(b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 3\r\nTransfer-Encoding: chunked").unwrap();
        assert_eq!(body_framing(&req), Err(400));
        let req = parse_head(b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: invalid").unwrap();
        assert_eq!(body_framing(&req), Err(400));
        assert!(parse_head(b"POST /mcp HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 4").is_none());
        assert!(parse_head(b"POST /mcp HTTP/1.1\r\nHost: x\r\n Host: y").is_none());
    }

    fn chunked_post(port: u16, host: &str, path: &str, ctype: &str, body: &str, extra: &str) -> (u16, String, String) {
        let bytes = body.as_bytes();
        let split = bytes.len()/2;
        let first = std::str::from_utf8(&bytes[..split]).unwrap();
        let second = std::str::from_utf8(&bytes[split..]).unwrap();
        http(port, &format!("POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: {ctype}\r\nTransfer-Encoding: chunked\r\n{extra}Connection: close\r\n\r\n{:x}\r\n{first}\r\n{:x}\r\n{second}\r\n0\r\n\r\n", first.len(), second.len()))
    }

    #[test]
    fn cloudflare_chunked_oauth_registration() {
        let oauth = Arc::new(OAuth::load(tmp_path("cf-chunked")));
        let lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let logs = lines.clone();
        let proxy = Proxy::start(ProxyCtx {
            oauth, upstream_port: 1, notify: Arc::new(|_| {}),
            public_origin: Some("https://mcp.example.test".into()), instance_id: Some("test".into()), health_probe: None,
            audit: Some(Arc::new(move |source, line| logs.lock().unwrap().push(format!("{source}: {line}")))),
        }, 0).unwrap();
        let host = "mcp.example.test";
        let (st, _, body) = chunked_post(proxy.port, host, "/oauth/register", "application/json",
            r#"{"redirect_uris":["https://app.example/cb"],"token_endpoint_auth_method":"none","client_name":"ChunkedTest"}"#, "");
        assert_eq!(st, 201, "{body}");
        assert!(serde_json::from_str::<Value>(&body).unwrap()["client_id"].is_string());
        assert_eq!(chunked_post(proxy.port, "wrong.example.test", "/oauth/register", "application/json", "{}", "").0, 400);
        let (st, _, body) = http(proxy.port, &format!("POST /oauth/token HTTP/1.1\r\nHost: {host}\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n"));
        assert_eq!(st, 400, "{body}");
        assert!(lines.lock().unwrap().iter().any(|l| l.contains("/oauth/register [chunked] -> HTTP 201")));
        assert!(!lines.lock().unwrap().iter().any(|l| l.contains("ChunkedTest") || l.contains("dcr-")));
    }

    #[test]
    fn response_header_normalization() {
        let h = b"HTTP/1.1 200 OK\r\nConnection: keep-alive, X-Hop\r\nKeep-Alive: timeout=60\r\nX-Hop: remove\r\nContent-Type: text/event-stream\r\nMcp-Session-Id: test-session\r\nMcp-Protocol-Version: 2025-11-25\r\nTransfer-Encoding: chunked\r\nCache-Control: no-cache, no-transform\r\nx-accel-buffering: no";
        let plan = plan_response(h, "POST").unwrap();
        assert_eq!(plan.framing, ResponseFraming::Chunked);
        assert_eq!(plan.format, "SSE");
        let out = String::from_utf8(plan.head).unwrap().to_ascii_lowercase();
        assert!(out.contains("connection: close\r\n"));
        assert!(!out.contains("keep-alive") && !out.contains("x-hop:"));
        assert!(out.contains("mcp-session-id: test-session") && out.contains("mcp-protocol-version: 2025-11-25"));
        assert_eq!(out.matches("cache-control:").count(), 1);
        assert_eq!(out.matches("x-accel-buffering:").count(), 1);
        assert!(plan_response(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nTransfer-Encoding: chunked", "POST").is_none());
        assert!(plan_response(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nContent-Length: 3", "POST").is_none());
        assert_eq!(plan_response(b"HTTP/1.1 204 No Content", "POST").unwrap().framing, ResponseFraming::Empty);
        assert_eq!(plan_response(b"HTTP/1.1 200 OK\r\nContent-Length: 11", "HEAD").unwrap().framing, ResponseFraming::Empty);
        assert_eq!(plan_response(b"HTTP/1.1 200 OK", "GET").unwrap().framing, ResponseFraming::UntilEof);
    }

    #[test]
    fn response_body_exact_framing() {
        let mut input = BufReader::new(&b"4;ext=x\r\ndata\r\n5\r\n: x\n\n\r\n0\r\nX-Trailer: done\r\n\r\nDO NOT FORWARD"[..]);
        let mut out = Vec::new();
        assert_eq!(forward_response_body(&mut input, &mut out, ResponseFraming::Chunked).unwrap(), 9);
        assert_eq!(out, b"4\r\ndata\r\n5\r\n: x\n\n\r\n0\r\n\r\n");
        assert_eq!(input.fill_buf().unwrap(), b"DO NOT FORWARD");
        let mut input = BufReader::new(&b"testEXTRA"[..]);
        out.clear();
        assert_eq!(forward_response_body(&mut input, &mut out, ResponseFraming::Length(4)).unwrap(), 4);
        assert_eq!(out, b"test");
        assert_eq!(input.fill_buf().unwrap(), b"EXTRA");
        let mut input = BufReader::new(&b"3\r\nabcxx0\r\n\r\n"[..]);
        out.clear();
        assert!(forward_response_body(&mut input, &mut out, ResponseFraming::Chunked).is_err());
        assert!(!out.ends_with(b"0\r\n\r\n"));
        let mut input = BufReader::new(&b"ab"[..]);
        assert!(forward_response_body(&mut input, &mut Vec::new(), ResponseFraming::Length(3)).is_err());
    }

    #[test]
    fn proxy_finishes_responses_while_gateway_keeps_socket_open() {
        // The upstream deliberately refuses to close first, as the real SDK does.
        // The proxy must stream and finish based on message framing, not TCP EOF.
        let oauth = Arc::new(OAuth::load(tmp_path("keepalive-response")));
        let token = {
            let mut g = oauth.lock();
            g.store.grants.push(Grant { id: "test-grant".into(), client_id: "test-client".into(), client_name: "local-test".into(), created: now(), last_used: now() });
            issue_tokens(&mut g.store, "test-grant", "test-client").0
        };
        let cases: [(&[u8], &[u8]); 3] = [
            (b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nContent-Type: text/event-stream\r\nMcp-Session-Id: test-session\r\nTransfer-Encoding: chunked\r\n\r\n4\r\ndata\r\n0\r\n\r\n", b"4\r\ndata\r\n0\r\n\r\n"),
            (b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nContent-Length: 4\r\n\r\ntestEXTRA", b"test"),
            (b"HTTP/1.1 204 No Content\r\nConnection: keep-alive\r\n\r\n", b""),
        ];
        for (wire, expected) in cases {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let upstream_port = listener.local_addr().unwrap().port();
            let server = thread::spawn(move || {
                let (mut c, _) = listener.accept().unwrap();
                c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let (head, rest) = read_head(&mut c).unwrap();
                let req = parse_head(&head).unwrap();
                assert!(!req.header("authorization").is_some());
                assert_eq!(read_body(&mut c, &req, rest, MAX_MCP_BODY).unwrap(), b"{}");
                c.write_all(wire).unwrap();
                c.flush().unwrap();
                // This does not close the connection until the proxy completes.
                let mut b = [0u8; 1];
                assert_eq!(c.read(&mut b).unwrap(), 0, "proxy must close upstream");
            });
            let proxy = Proxy::start(ProxyCtx {
                oauth: oauth.clone(), upstream_port, notify: Arc::new(|_| {}),
                public_origin: Some("https://mcp.example.test".into()), instance_id: None, health_probe: None, audit: None,
            }, 0).unwrap();
            let mut client = TcpStream::connect(("127.0.0.1", proxy.port)).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            client.write_all(format!("POST /mcp HTTP/1.1\r\nHost: mcp.example.test\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\nContent-Type: application/json\r\n\r\n{{}}").as_bytes()).unwrap();
            let mut buf = Vec::new();
            client.read_to_end(&mut buf).expect("response must complete without upstream EOF");
            let end = find_head_end(&buf).unwrap();
            let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
            assert!(head.contains("connection: close"));
            assert!(!head.contains("keep-alive"));
            assert_eq!(&buf[end+4..], expected);
            server.join().unwrap();
            proxy.stop();
        }
    }

    #[test]
    fn health_probe_only_hides_expected_internal_requests() {
        let p = HealthProbe::new("desktop-commander");
        let marker=p.header_value();
        let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let out=logs.clone();
        let proxy=Proxy::start(ProxyCtx {
            oauth:Arc::new(OAuth::load(tmp_path("health-probe"))),upstream_port:1,
            notify:Arc::new(|_|{}),public_origin:Some("https://mcp.example.test".into()),
            instance_id:Some("test".into()),health_probe:Some(p.clone()),
            audit:Some(Arc::new(move|source,line|out.lock().unwrap().push(format!("{source}: {line}")))),
        },0).unwrap();
        let call=|path:&str,method:&str,extra:&str| {
            http(proxy.port,&format!("{method} {path} HTTP/1.1\r\nHost: mcp.example.test\r\n{extra}Connection: close\r\n\r\n")).0
        };
        let internal=format!("{HEALTH_PROBE_HEADER}: {marker}\r\n");
        let mcp="/desktop-commander/mcp";
        assert_eq!(call("/.well-known/oauth-authorization-server","GET",&internal),200);
        assert_eq!(call(mcp,"GET",&internal),401);
        assert!(logs.lock().unwrap().is_empty());
        assert_eq!(call(mcp,"GET",""),401);
        assert_eq!(call(mcp,"POST",&internal),401);
        assert_eq!(call(mcp,"GET",&format!("{HEALTH_PROBE_HEADER}: wrong\r\n")),401);
        assert_eq!(call(mcp,"GET",&format!("{internal}Authorization: Bearer wrong\r\n")),401);
        assert_eq!(call("/other/mcp","GET",&internal),401);
        let lines=logs.lock().unwrap();
        assert_eq!(lines.len(),5);
        assert!(lines.iter().all(|line|line.contains("HTTP 401")&&!line.contains(marker)));
    }

    // ── End-to-end ───────────────────────────────────────────

    fn http(port: u16, raw: &str) -> (u16, String, String) {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c.write_all(raw.as_bytes()).unwrap();
        let mut buf = Vec::new();
        let _ = c.read_to_end(&mut buf);
        let text = String::from_utf8_lossy(&buf).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        (status, head.to_string(), body.to_string())
    }

    fn get(port: u16, path: &str, extra: &str) -> (u16, String, String) {
        http(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}Connection: close\r\n\r\n"))
    }

    fn post(port: u16, path: &str, ctype: &str, body: &str, extra: &str) -> (u16, String, String) {
        http(port, &format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}", body.len()))
    }

    fn between<'a>(s: &'a str, a: &str, b: &str) -> &'a str {
        let i = s.find(a).unwrap() + a.len();
        &s[i..i + s[i..].find(b).unwrap()]
    }

    #[test]
    fn end_to_end_flow() {
        // Fake upstream.
        let up = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_port = up.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![]));
        let seen2 = seen.clone();
        thread::spawn(move || {
            for conn in up.incoming() {
                let Ok(mut c) = conn else { break };
                let Some((head, mut rest)) = read_head(&mut c) else { continue };
                let head = String::from_utf8_lossy(&head).to_string();
                let len: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())).unwrap_or(0);
                while rest.len() < len {
                    let mut b = [0u8; 256];
                    let n = c.read(&mut b).unwrap_or(0);
                    if n == 0 { break; }
                    rest.extend_from_slice(&b[..n]);
                }
                seen2.lock().unwrap().push(head);
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nupstream-ok");
            }
        });

        let oauth = Arc::new(OAuth::load(tmp_path("e2e")));
        let views: Arc<Mutex<Vec<PendingView>>> = Arc::new(Mutex::new(vec![]));
        let v2 = views.clone();
        let proxy = Proxy::start(ProxyCtx {
            oauth: oauth.clone(), upstream_port: up_port,
            notify: Arc::new(move |v| v2.lock().unwrap().push(v.clone())),
            public_origin: None, instance_id: None, health_probe: None, audit: None,
        }, 0).unwrap();
        let port = proxy.port;

        // (a) no token
        let (st, head, _) = post(port, "/slug/mcp", "application/json", "{}", "");
        assert_eq!(st, 401);
        assert!(head.contains("WWW-Authenticate: Bearer") && head.contains("resource_metadata=\"http://127.0.0.1:"), "{head}");
        assert!(head.contains("/.well-known/oauth-protected-resource/slug/mcp"));
        let (st, _, body) = post(port, "/slug/mcp", "application/json", "{}", "Authorization: Bearer nope\r\n");
        assert_eq!(st, 401);
        assert!(body.contains("invalid_token"));
        assert!(seen.lock().unwrap().is_empty());

        // (b) metadata
        let (st, _, body) = get(port, "/.well-known/oauth-protected-resource/slug/mcp", "X-Forwarded-Host: t.ngrok.app\r\n");
        assert_eq!(st, 200);
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["resource"], "https://t.ngrok.app/slug/mcp");
        assert_eq!(v["authorization_servers"][0], "https://t.ngrok.app");
        let (st, _, body) = get(port, "/.well-known/oauth-authorization-server", "");
        assert_eq!(st, 200);
        let meta: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(meta["token_endpoint"], format!("http://127.0.0.1:{port}/oauth/token"));
        assert_eq!(meta["code_challenge_methods_supported"][0], "S256");
        assert_eq!(get(port, "/.well-known/openid-configuration", "").0, 200);
        assert_eq!(http(port, "OPTIONS /x HTTP/1.1\r\nHost: h\r\n\r\n").0, 204);

        // (c) DCR
        let (st, _, body) = post(port, "/oauth/register", "application/json",
            r#"{"redirect_uris":["https://app.example/cb"],"token_endpoint_auth_method":"none","client_name":"Test <App>"}"#, "");
        assert_eq!(st, 201, "{body}");
        let reg: Value = serde_json::from_str(&body).unwrap();
        let cid = reg["client_id"].as_str().unwrap().to_string();
        assert!(cid.starts_with("dcr-") && reg.get("client_secret").is_none());
        assert_eq!(post(port, "/oauth/register", "application/json", r#"{"redirect_uris":["http://evil.com/cb"]}"#, "").0, 400);

        let redirect = "https://app.example/cb";
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = pkce_challenge(verifier);
        let flow = |state: &str| -> String {
            let qs = format!("response_type=code&client_id={cid}&redirect_uri={}&state={state}&code_challenge={challenge}&code_challenge_method=S256", url_encode(redirect));
            let n_before = views.lock().unwrap().len();
            // (d) authorize
            let (st, _, html) = get(port, &format!("/oauth/authorize?{qs}"), "");
            assert_eq!(st, 200);
            assert!(html.contains("Xác nhận trong MCP Tunnel Manager") && html.contains("Test &lt;App&gt;"));
            let view = views.lock().unwrap()[n_before].clone();
            assert_eq!(view.match_code.len(), 4);
            assert_eq!(view.redirect_host, "app.example");
            assert!(html.contains(&view.match_code));
            let key = between(&html, "K=\"", "\"").to_string();
            assert_eq!(between(&html, "ID=\"", "\""), view.id);
            let poll = format!("/oauth/authorize/poll?id={}&key={key}", view.id);
            // (e) poll
            let v: Value = serde_json::from_str(&get(port, &poll, "").2).unwrap();
            assert_eq!(v["status"], "pending");
            let v: Value = serde_json::from_str(&get(port, &format!("/oauth/authorize/poll?id={}&key=wrong", view.id), "").2).unwrap();
            assert_eq!(v["status"], "expired");
            assert_eq!(oauth.status().pending.len(), 1);
            oauth.decide(&view.id, true).unwrap();
            let v: Value = serde_json::from_str(&get(port, &poll, "").2).unwrap();
            assert_eq!(v["status"], "approved");
            let loc = v["redirect"].as_str().unwrap();
            assert!(loc.starts_with("https://app.example/cb?code="));
            let q = parse_qs(loc.split_once('?').unwrap().1);
            assert_eq!(qget(&q, "state"), Some(state));
            assert_eq!(oauth.status().pending.len(), 0);
            qget(&q, "code").unwrap().to_string()
        };
        let token_body = |code: &str, ver: &str| format!("grant_type=authorization_code&code={code}&client_id={cid}&redirect_uri={}&code_verifier={ver}", url_encode(redirect));
        let form = "application/x-www-form-urlencoded";

        // (f) wrong verifier, then right
        let code = flow("s1");
        let (st, _, body) = post(port, "/oauth/token", form, &token_body(&code, "x".repeat(43).as_str()), "");
        assert_eq!(st, 400);
        assert!(body.contains("invalid_grant"));
        let code = flow("s2");
        let (st, _, body) = chunked_post(port, &format!("127.0.0.1:{port}"), "/oauth/token", form, &token_body(&code, verifier), "");
        assert_eq!(st, 200, "{body}");
        let tok: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(tok["token_type"], "Bearer");
        assert_eq!(tok["expires_in"], 3600);
        let (access, refresh) = (tok["access_token"].as_str().unwrap().to_string(), tok["refresh_token"].as_str().unwrap().to_string());
        // (g) code reuse
        let (st, _, body) = post(port, "/oauth/token", form, &token_body(&code, verifier), "");
        assert_eq!((st, body.contains("invalid_grant")), (400, true));
        assert_eq!(oauth.status().grants.len(), 1);
        // unknown client
        assert_eq!(post(port, "/oauth/token", form, "grant_type=refresh_token&client_id=nope&refresh_token=x", "").0, 401);

        // (h) proxied
        let (st, _, body) = chunked_post(port, &format!("127.0.0.1:{port}"), "/slug/mcp?x=1", "application/json", "{\"a\":1}", &format!("Authorization: Bearer {access}\r\nMcp-Session-Id: test-session\r\nMcp-Protocol-Version: 2025-03-26\r\n"));
        assert_eq!((st, body.as_str()), (200, "upstream-ok"));
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            let h = seen[0].to_ascii_lowercase();
            assert!(!h.contains("authorization") && h.starts_with("post /slug/mcp?x=1 "), "{h}");
            assert!(h.contains("connection: close"));
            assert!(h.contains("content-length: 7") && !h.contains("transfer-encoding"));
            assert!(h.contains("mcp-session-id: test-session") && h.contains("mcp-protocol-version: 2025-03-26"));
        }
        // refresh token is not usable as bearer
        assert_eq!(post(port, "/slug/mcp", "application/json", "{}", &format!("Authorization: Bearer {refresh}\r\n")).0, 401);

        // (i) refresh rotation
        let rbody = |r: &str| format!("grant_type=refresh_token&refresh_token={r}&client_id={cid}");
        let (st, _, body) = post(port, "/oauth/token", form, &rbody(&refresh), "");
        assert_eq!(st, 200, "{body}");
        let tok2: Value = serde_json::from_str(&body).unwrap();
        let (access2, refresh2) = (tok2["access_token"].as_str().unwrap().to_string(), tok2["refresh_token"].as_str().unwrap().to_string());
        assert_ne!(refresh, refresh2);
        let (st, _, body) = post(port, "/oauth/token", form, &rbody(&refresh), "");
        assert_eq!((st, body.contains("invalid_grant")), (400, true));
        assert_eq!(oauth.status().grants.len(), 1);
        assert_eq!(post(port, "/slug/mcp", "application/json", "{}", &format!("Authorization: Bearer {access2}\r\n")).0, 200);

        // (j) revoke
        oauth.revoke(None);
        assert_eq!(post(port, "/slug/mcp", "application/json", "{}", &format!("Authorization: Bearer {access2}\r\n")).0, 401);
        assert_eq!(post(port, "/oauth/token", form, &rbody(&refresh2), "").0, 400);
        assert!(oauth.status().grants.is_empty());

        // denied flow
        let qs = format!("response_type=code&client_id={cid}&redirect_uri={}&state=zz&code_challenge={challenge}&code_challenge_method=S256", url_encode(redirect));
        let (_, _, html) = get(port, &format!("/oauth/authorize?{qs}"), "");
        let id = views.lock().unwrap().last().unwrap().id.clone();
        let key = between(&html, "K=\"", "\"");
        oauth.decide(&id, false).unwrap();
        let v: Value = serde_json::from_str(&get(port, &format!("/oauth/authorize/poll?id={id}&key={key}"), "").2).unwrap();
        assert_eq!(v["status"], "denied");
        assert!(v["redirect"].as_str().unwrap().contains("error=access_denied&error_description=") && v["redirect"].as_str().unwrap().contains("state=zz"));

        // authorize errors: bad redirect => 400 page, bad PKCE => redirect with error
        assert_eq!(get(port, &format!("/oauth/authorize?response_type=code&client_id={cid}&redirect_uri=https%3A%2F%2Fevil.io%2F&code_challenge={challenge}&code_challenge_method=S256"), "").0, 400);
        assert_eq!(get(port, "/oauth/authorize?client_id=unknown", "").0, 400);
        let (st, head, _) = get(port, &format!("/oauth/authorize?response_type=code&client_id={cid}&redirect_uri={}&state=q&code_challenge={challenge}&code_challenge_method=plain", url_encode(redirect)), "");
        assert_eq!(st, 302);
        assert!(head.contains("error=invalid_request") && head.contains("state=q"));

        proxy.stop();
    }
}
