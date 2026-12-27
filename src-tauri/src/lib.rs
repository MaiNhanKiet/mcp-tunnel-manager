use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc::{self, RecvTimeoutError}, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State};

mod oauth;
mod managed;
mod secret_env;
mod folder_access;
mod approval_broker;
mod ngrok_auth;
mod ngrok_profiles;
mod cloudflare;
mod cloudflare_health;
mod process_lifecycle;
mod tray;
use process_lifecycle::ManagedChild;
use cloudflare::TunnelProvider;

fn default_true() -> bool { true }
fn default_oauth_port() -> u16 { 8001 }

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Profile {
    id: String,
    name: String,
    slug: String,
    kind: String,
    command: String,
    args: Vec<String>,
    url: String,
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    managed_package_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder_access: Option<folder_access::FolderAccess>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct AppConfig {
    install_dir: String,
    gateway_port: u16,
    profiles: Vec<Profile>,
    /// Per-tool directory overrides (keys: node, supergateway, ngrok). Empty = `<install_dir>/<tool>`.
    #[serde(default)]
    tool_dirs: HashMap<String, String>,
    /// Static ngrok domain (e.g. "name.ngrok-free.app"). Empty = let ngrok choose.
    #[serde(default)]
    ngrok_domain: String,
    #[serde(default)]
    ngrok_profile_id: Option<String>,
    #[serde(default)]
    tunnel_provider: TunnelProvider,
    /// Put the OAuth proxy between ngrok and the Gateway.
    #[serde(default = "default_true")]
    oauth_enabled: bool,
    #[serde(default = "default_oauth_port")]
    oauth_port: u16,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OAuthSnapshot {
    enabled: bool,
    port: u16,
    proxy_running: bool,
    manual_client_id: String,
    manual_client_secret: String,
    grants: Vec<oauth::Grant>,
    pending: Vec<oauth::PendingView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolStatus {
    name: String,
    installed: bool,
    version: String,
    path: String,
    /// Tool id used by install_tool / set_tool_dir.
    id: String,
    /// Directory the app installs to / looks in first.
    dir: String,
    /// "portable" (found in `dir`), "system" (found on PATH) or "" (missing).
    source: String,
    /// Extra info, e.g. bundled npm version for Node.js.
    detail: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    config: AppConfig,
    tools: Vec<ToolStatus>,
    gateway_running: bool,
    gateway_ready: bool,
    tunnel_running: bool,
    local_base: String,
    public_base: Option<String>,
    ngrok_error: Option<String>,
    ngrok_profiles: Vec<ngrok_profiles::ProfileView>,
    ngrok_profiles_error: Option<String>,
    cloudflare: cloudflare::View,
    oauth: OAuthSnapshot,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct LogEvent {
    source: String,
    line: String,
}

#[derive(Default)]
struct Processes {
    gateway: Option<ManagedChild>,
    tunnel: Option<ManagedChild>,
    approval: Option<approval_broker::Broker>,
    cloudflare_setup: Option<ManagedChild>,
}

struct AppState {
    config_path: PathBuf,
    package_job: Mutex<()>,
    config: Mutex<AppConfig>,
    processes: Mutex<Processes>,
    /// Recent Gateway output (sequence number, lines) so a probe can pick up what the MCP printed.
    gateway_log: Mutex<(u64, VecDeque<String>)>,
    oauth: Arc<oauth::OAuth>,
    proxy: Mutex<Option<oauth::Proxy>>,
    ngrok_error: Mutex<Option<String>>,
    cloudflare_run: Mutex<Option<cloudflare::Run>>,
    cloudflare_setup: Mutex<Option<cloudflare::SetupRun>>,
}

type AppResult<T> = Result<T, String>;

fn windows_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn emit_log(app: &AppHandle, source: &str, line: impl Into<String>) {
    let line = line.into();
    if source == "Gateway" {
        if let Some(state) = app.try_state::<AppState>() {
            if let Ok(mut log) = state.gateway_log.lock() {
                log.0 += 1;
                log.1.push_back(line.clone());
                if log.1.len() > 400 { log.1.pop_front(); }
            }
        }
    }
    let _ = app.emit("process-log", LogEvent { source: source.into(), line });
}

fn load_config(config_path: &Path, install_dir: &Path) -> AppConfig {
    if let Ok(data) = fs::read_to_string(config_path) {
        if let Ok(cfg) = serde_json::from_str::<AppConfig>(&data) {
            return cfg;
        }
    }
    AppConfig {
        install_dir: install_dir.to_string_lossy().to_string(),
        gateway_port: 8000,
        profiles: vec![Profile {
            id: uuid::Uuid::new_v4().to_string(),
            name: "SolidCraft (ví dụ)".into(),
            slug: "solidcraft".into(),
            kind: "stdio".into(),
            command: "solidcraft-cli".into(),
            args: vec!["mcp".into(), "--connect".into(), "127.0.0.1:27878".into()],
            url: String::new(),
            enabled: false,
            managed_package_id: None,
            folder_access: None,
        }],
        tool_dirs: HashMap::new(),
        ngrok_domain: String::new(),
        ngrok_profile_id: None,
        tunnel_provider: TunnelProvider::Ngrok,
        oauth_enabled: true,
        oauth_port: 8001,
    }
}

fn persist(state: &AppState, cfg: &AppConfig) -> AppResult<()> {
    if let Some(parent) = state.config_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let content = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = state.config_path.with_extension("json.tmp");
    fs::write(&tmp, content).map_err(|e| e.to_string())?;
    // Windows rename cannot replace an existing file; copy-then-remove temp is reliable.
    fs::copy(&tmp, &state.config_path).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(tmp);
    Ok(())
}

const TOOL_IDS: [&str; 4] = ["node", "supergateway", "ngrok", "cloudflared"];

fn runtime_dir(cfg: &AppConfig) -> PathBuf { PathBuf::from(&cfg.install_dir) }
fn tool_dir(cfg: &AppConfig, tool: &str) -> PathBuf {
    match cfg.tool_dirs.get(tool).map(|d| d.trim()).filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => runtime_dir(cfg).join(tool),
    }
}
fn local_node(cfg: &AppConfig) -> PathBuf { tool_dir(cfg, "node").join("node.exe") }
fn local_ngrok(cfg: &AppConfig) -> PathBuf { tool_dir(cfg, "ngrok").join("ngrok.exe") }
fn sg_package(cfg: &AppConfig) -> PathBuf {
    tool_dir(cfg, "supergateway").join("node_modules").join("supergateway")
}

/// Search PATH like the Windows shell does. Command::new("npm") never resolves npm.cmd on its own.
fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::split_paths(&path).find_map(|dir| {
        exts.iter().map(|ext| dir.join(format!("{name}{ext}"))).find(|p| p.is_file())
    })
}
fn path_string(p: PathBuf) -> String { p.to_string_lossy().into_owned() }

fn node_program(cfg: &AppConfig) -> String {
    let p = local_node(cfg);
    if p.is_file() { return path_string(p); }
    which("node").map(path_string).unwrap_or_else(|| "node".into())
}
/// npm ships with Node.js: prefer the npm next to the node.exe in use.
fn npm_program(cfg: &AppConfig) -> String {
    if let Some(dir) = PathBuf::from(node_program(cfg)).parent() {
        let npm = dir.join(if cfg!(windows) { "npm.cmd" } else { "npm" });
        if npm.is_file() { return path_string(npm); }
    }
    which("npm").map(path_string).unwrap_or_else(|| "npm".into())
}
fn ngrok_program(cfg: &AppConfig) -> String {
    let p = local_ngrok(cfg);
    if p.is_file() { return path_string(p); }
    which("ngrok").map(path_string).unwrap_or_else(|| "ngrok".into())
}

fn effective_sg_package(cfg: &AppConfig) -> PathBuf {
    let local = sg_package(cfg);
    if local.join("package.json").is_file() { return local; }
    let mut cmd = windows_command(&npm_program(cfg));
    cmd.args(["root", "-g"]);
    local_bin_env(&mut cmd, cfg);
    if let Ok(output) = cmd.output() {
        if output.status.success() {
            let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let global = PathBuf::from(root).join("supergateway");
            if global.join("package.json").is_file() { return global; }
        }
    }
    local
}

// Managed profiles use an absolute Node executable; keep its npm and child
// programs on PATH ahead of the shared runtime without modifying system PATH.
fn profile_node_path(program: &str) -> Option<String> {
    let path=Path::new(program);
    if !path.is_absolute() || !path.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("node.exe")) {return None;}
    path.parent().map(|dir|format!("{};{}",dir.to_string_lossy(),std::env::var("PATH").unwrap_or_default()))
}
fn local_bin_env(cmd: &mut Command, cfg: &AppConfig) {
    let node = PathBuf::from(node_program(cfg));
    if let Some(parent) = node.parent().filter(|p| p.is_absolute()) {
        let old = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{};{}", parent.to_string_lossy(), old));
    }
}
fn version(program: &str, arg: &str) -> Option<String> {
    let output = windows_command(program).arg(arg).output().ok()?;
    if !output.status.success() { return None; }
    let data = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if data.is_empty() { None } else { Some(data.lines().next().unwrap_or("").to_string()) }
}

fn supergateway_entry(cfg: &AppConfig) -> AppResult<PathBuf> {
    let pkg = effective_sg_package(cfg);
    let raw = fs::read_to_string(pkg.join("package.json"))
        .map_err(|_| "Chưa cài Supergateway trong thư mục ứng dụng".to_string())?;
    let manifest: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let bin = match &manifest["bin"] {
        Value::String(s) => s.clone(),
        Value::Object(map) => map.get("supergateway").and_then(Value::as_str)
            .ok_or("Không tìm thấy CLI supergateway")?.to_string(),
        _ => return Err("Package supergateway không khai báo bin".into()),
    };
    let path = pkg.join(bin);
    if !path.is_file() { return Err("Không tìm thấy entrypoint của supergateway".into()); }
    Ok(path)
}

fn detect_tools(cfg: &AppConfig) -> Vec<ToolStatus> {
    let source = |found: bool, local: bool| {
        if !found { "" } else if local { "portable" } else { "system" }.to_string()
    };
    let dir = |tool: &str| path_string(tool_dir(cfg, tool));

    let node = node_program(cfg);
    let node_v = version(&node, "--version");
    let npm_v = node_v.as_ref().and_then(|_| version(&npm_program(cfg), "--version"));
    let node_detail = match (&node_v, npm_v) {
        (_, Some(v)) => format!("npm {v}"),
        (Some(_), None) => "Không tìm thấy npm đi kèm".into(),
        _ => String::new(),
    };

    let sg_pkg = effective_sg_package(cfg);
    let package = sg_pkg.join("package.json");
    let sg_version = fs::read_to_string(&package).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["version"].as_str().map(str::to_string));

    let ngrok = ngrok_program(cfg);
    let ngrok_v = version(&ngrok, "version");
    vec![
        ToolStatus {
            name: "Node.js".into(), id: "node".into(), installed: node_v.is_some(),
            source: source(node_v.is_some(), local_node(cfg).is_file()), detail: node_detail,
            version: node_v.unwrap_or_default(), path: node, dir: dir("node"),
        },
        ToolStatus {
            name: "Supergateway".into(), id: "supergateway".into(), installed: sg_version.is_some(),
            source: source(sg_version.is_some(), sg_pkg == sg_package(cfg)), detail: String::new(),
            version: sg_version.unwrap_or_default(), path: path_string(package), dir: dir("supergateway"),
        },
        ToolStatus {
            name: "ngrok".into(), id: "ngrok".into(), installed: ngrok_v.is_some(),
            source: source(ngrok_v.is_some(), local_ngrok(cfg).is_file()), detail: String::new(),
            version: ngrok_v.unwrap_or_default(), path: ngrok, dir: dir("ngrok"),
        },
        cloudflare::tool(cfg),
    ]
}

fn is_alive(child: &mut Option<ManagedChild>) -> bool {
    if let Some(proc) = child {
        match proc.try_wait() {
            Ok(Some(_)) => { *child = None; false },
            Ok(None) => true,
            Err(_) => { *child = None; false },
        }
    } else { false }
}
fn kill_child(child: &mut Option<ManagedChild>) {
    if let Some(mut proc) = child.take() {
        proc.stop();
    }
}

fn stop_proxy(state: &AppState) {
    if let Ok(mut proxy) = state.proxy.lock() {
        if let Some(p) = proxy.take() { p.stop(); }
    }
}

fn read_public_url(port: u16) -> Option<String> {
    let response = ureq::get("http://127.0.0.1:4040/api/tunnels")
        .timeout(Duration::from_millis(500)).call().ok()?;
    let value: Value = response.into_json().ok()?;
    value["tunnels"].as_array()?.iter().find_map(|entry| {
        let addr = entry["config"]["addr"].as_str().unwrap_or("");
        let public = entry["public_url"].as_str().unwrap_or("");
        if addr.contains(&format!(":{port}")) && public.starts_with("https://") {
            Some(public.to_string())
        } else { None }
    })
}

fn gateway_port_ready(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(200)).is_ok()
}

/// The verified HTTPS address of the open tunnel, if there is one.
fn public_address(state: &AppState, cfg: &AppConfig, gateway_ready: bool, tunnel_running: bool) -> Option<String> {
    if !tunnel_running { return None; }
    if cfg.tunnel_provider == TunnelProvider::Cloudflare {
        let proxy_running = state.proxy.lock().map(|p| p.is_some()).unwrap_or(false);
        return if gateway_ready && proxy_running { cloudflare::public_base(state) } else { None };
    }
    read_public_url(if cfg.oauth_enabled { cfg.oauth_port } else { cfg.gateway_port })
        .filter(|u| cfg.ngrok_profile_id.is_none() || *u == format!("https://{}", cfg.ngrok_domain))
}

#[tauri::command]
async fn get_snapshot(app: AppHandle) -> AppResult<Snapshot> {
    tauri::async_runtime::spawn_blocking(move || get_snapshot_sync(app.state::<AppState>()))
        .await.map_err(|e| e.to_string())?
}

fn get_snapshot_sync(state: State<'_, AppState>) -> AppResult<Snapshot> {
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    let (ngrok_profiles, mut ngrok_profiles_error) = match ngrok_profiles::load(&state) {
        Ok(profiles) => (profiles, None), Err(e) => (vec![], Some(e)),
    };
    if let Some(id) = &cfg.ngrok_profile_id {
        cfg.ngrok_domain = ngrok_profiles.iter().find(|p| p.id() == id).map(|p|p.domain.clone()).unwrap_or_default();
        if cfg.ngrok_domain.is_empty() && ngrok_profiles_error.is_none() { ngrok_profiles_error=Some("Không tìm thấy cấu hình ngrok đã chọn.".into()); }
    }
    let tools = detect_tools(&cfg);
    let mut processes = state.processes.lock().map_err(|e| e.to_string())?;
    let gateway_running = is_alive(&mut processes.gateway);
    let tunnel_running = is_alive(&mut processes.tunnel);
    drop(processes);
    let gateway_ready = gateway_running && gateway_port_ready(cfg.gateway_port);
    let proxy_running = state.proxy.lock().map(|p| p.is_some()).unwrap_or(false);
    let st = state.oauth.status();
    Ok(Snapshot {
        tools,
        local_base: format!("http://127.0.0.1:{}", cfg.gateway_port),
        public_base: public_address(&state, &cfg, gateway_ready, tunnel_running),
        cloudflare: cloudflare::view(&state),
        ngrok_profiles: ngrok_profiles::views(&ngrok_profiles),
        ngrok_profiles_error,
        ngrok_error: state.ngrok_error.lock().ok().and_then(|e|e.clone()),
        oauth: OAuthSnapshot {
            enabled: cfg.oauth_enabled, port: cfg.oauth_port, proxy_running,
            manual_client_id: st.manual_client_id, manual_client_secret: st.manual_client_secret,
            grants: st.grants, pending: st.pending,
        },
        config: cfg,
        gateway_running,
        gateway_ready,
        tunnel_running,
    })
}

#[tauri::command]
fn save_settings(install_dir: String, gateway_port: u16, state: State<'_, AppState>) -> AppResult<()> {
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    if gateway_port < 1024 { return Err("Cổng gateway phải từ 1024 trở lên".into()); }
    let path = PathBuf::from(install_dir.trim());
    if !path.is_absolute() { return Err("Hãy chọn đường dẫn thư mục tuyệt đối".into()); }
    let processes = state.processes.lock().map_err(|e| e.to_string())?;
    if processes.gateway.is_some() || processes.tunnel.is_some() || processes.cloudflare_setup.is_some() {
        return Err("Dừng Gateway và Tunnel trước khi đổi thiết lập".into());
    }
    drop(processes);
    fs::create_dir_all(&path).map_err(|e| format!("Không tạo được thư mục: {e}"))?;
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    cfg.install_dir = path.to_string_lossy().to_string();
    cfg.gateway_port = gateway_port;
    persist(&state, &cfg)
}

/// Accepts "name.ngrok-free.app", "https://name.ngrok-free.app/" etc.; returns the bare host.
fn normalize_domain(raw: &str) -> AppResult<String> {
    let host = raw.trim().trim_start_matches("https://").trim_start_matches("http://")
        .trim_end_matches('/').to_ascii_lowercase();
    if host.is_empty() { return Ok(host); }
    let valid = host.contains('.') && !host.starts_with(['.', '-']) && !host.ends_with(['.', '-'])
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !valid { return Err(format!("Domain không hợp lệ: {raw}. Ví dụ: ten-cua-ban.ngrok-free.app")); }
    Ok(host)
}

#[tauri::command]
fn set_ngrok_domain(domain: String, state: State<'_, AppState>) -> AppResult<String> {
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    let host = normalize_domain(&domain)?;
    let processes = state.processes.lock().map_err(|e| e.to_string())?;
    if processes.tunnel.is_some() { return Err("Dừng Tunnel trước khi đổi domain".into()); }
    drop(processes);
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    if cfg.ngrok_profile_id.is_some(){return Err("Sửa domain trong cấu hình ngrok đã chọn, hoặc chọn cấu hình mặc định.".into());}
    cfg.ngrok_domain = host.clone();
    persist(&state, &cfg)?;
    Ok(host)
}

/// Reads text from the Windows clipboard (fallback when the webview's clipboard API is denied).
#[tauri::command]
async fn read_clipboard() -> AppResult<String> {
    let output = tauri::async_runtime::spawn_blocking(|| {
        windows_command("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command",
                   "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw"])
            .output()
    }).await.map_err(|e| e.to_string())?.map_err(|e| format!("Không đọc được clipboard: {e}"))?;
    if !output.status.success() { return Err("Không đọc được clipboard".into()); }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_string())
}

/// External pages the UI may open. Anything else is refused so the webview cannot launch arbitrary URLs.
const OPENABLE_HOSTS: [&str; 5] = ["dashboard.ngrok.com", "ngrok.com", "github.com", "dash.cloudflare.com", "developers.cloudflare.com"];

fn openable(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !url.chars().any(|c| c.is_whitespace() || c == '"' || c == '^' || c == '&' || c == '|')
        && OPENABLE_HOSTS.contains(&host)
}

/// Opens a page in the user's default browser (the webview ignores target="_blank").
#[tauri::command]
fn open_external(url: String) -> AppResult<()> {
    if !openable(&url) { return Err(format!("Không cho phép mở liên kết: {url}")); }
    #[cfg(target_os = "windows")]
    let result = windows_command("rundll32.exe").args(["url.dll,FileProtocolHandler", &url]).spawn();
    #[cfg(not(target_os = "windows"))]
    let result = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(&url).spawn();
    result.map(|_| ()).map_err(|e| format!("Không mở được trình duyệt: {e}"))
}

#[tauri::command]
fn set_tool_dir(tool: String, dir: String, state: State<'_, AppState>) -> AppResult<()> {
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    if !TOOL_IDS.contains(&tool.as_str()) { return Err("Công cụ không hợp lệ".into()); }
    let processes = state.processes.lock().map_err(|e| e.to_string())?;
    if processes.gateway.is_some() || processes.tunnel.is_some() || processes.cloudflare_setup.is_some() {
        return Err("Dừng Gateway và Tunnel trước khi đổi thư mục".into());
    }
    drop(processes);
    let dir = dir.trim().to_string();
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    if dir.is_empty() {
        cfg.tool_dirs.remove(&tool);
    } else {
        if !Path::new(&dir).is_absolute() { return Err("Hãy chọn đường dẫn thư mục tuyệt đối".into()); }
        cfg.tool_dirs.insert(tool, dir);
    }
    persist(&state, &cfg)
}

fn validate_profile(p: &Profile) -> AppResult<()> {
    if p.name.trim().is_empty() { return Err("Tên MCP không được để trống".into()); }
    if p.slug.is_empty() || !p.slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
        return Err("Slug chỉ chứa a-z, 0-9, dấu - và _".into());
    }
    if !matches!(p.kind.as_str(), "stdio" | "http" | "sse") {
        return Err("Loại MCP không hợp lệ".into());
    }
    if p.kind == "stdio" && p.command.trim().is_empty() {
        return Err("MCP STDIO cần chương trình thực thi".into());
    }
    if p.kind != "stdio" && !(p.url.starts_with("http://") || p.url.starts_with("https://")) {
        return Err("HTTP/SSE cần URL http:// hoặc https://".into());
    }
    Ok(())
}

#[tauri::command]
fn save_profile(mut profile: Profile, state: State<'_, AppState>) -> AppResult<String> {
    validate_profile(&profile)?;
    let processes = state.processes.lock().map_err(|e| e.to_string())?;
    if processes.gateway.is_some() { return Err("Hãy dừng Gateway trước khi sửa cấu hình MCP".into()); }
    drop(processes);
    if profile.id.trim().is_empty() { profile.id = uuid::Uuid::new_v4().to_string(); }
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    if cfg.profiles.iter().any(|p| p.slug == profile.slug && p.id != profile.id) {
        return Err("Slug MCP đã tồn tại".into());
    }
    // Package linkage is backend-owned; editing a profile cannot change its version identity.
    profile.managed_package_id=cfg.profiles.iter().find(|p|p.id==profile.id).and_then(|p|p.managed_package_id.clone());
    profile.folder_access=cfg.profiles.iter().find(|p|p.id==profile.id).and_then(|p|p.folder_access.clone());
    if profile.folder_access.is_some()&&profile.kind!="stdio"{return Err("Tắt chế độ giới hạn thư mục trước khi đổi giao thức.".into());}
    // An MCP may only be switched on through enable_profile, which tests the connection first.
    // Re-saving an already-enabled profile unchanged keeps it on; any change needs a new test.
    let unchanged_enabled = cfg.profiles.iter().find(|p| p.id == profile.id).is_some_and(|old| {
        old.enabled && old.kind == profile.kind && old.command == profile.command
            && old.args == profile.args && old.url == profile.url && old.slug == profile.slug
    });
    if profile.enabled && !unchanged_enabled { profile.enabled = false; }
    let id = profile.id.clone();
    if let Some(existing) = cfg.profiles.iter_mut().find(|p| p.id == profile.id) {
        *existing = profile;
    } else {
        cfg.profiles.push(profile);
    }
    persist(&state, &cfg)?;
    Ok(id)
}

#[tauri::command]
fn delete_profile(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let processes = state.processes.lock().map_err(|e| e.to_string())?;
    if processes.gateway.is_some() { return Err("Hãy dừng Gateway trước khi xóa MCP".into()); }
    drop(processes);
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    cfg.profiles.retain(|p| p.id != id);
    persist(&state, &cfg)?;
    secret_env::remove(&state.config_path,&id);
    Ok(())
}

#[tauri::command]
async fn start_gateway(app: AppHandle) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || start_gateway_sync(app.clone(), app.state::<AppState>()))
        .await.map_err(|e| e.to_string())?
}
fn start_gateway_sync(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package; thử lại sau")?;
    let cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    let mut processes = state.processes.lock().map_err(|e| e.to_string())?;
    if is_alive(&mut processes.cloudflare_setup) { return Err("Dừng connector thiết lập Cloudflare trước khi chạy Gateway.".into()); }
    if is_alive(&mut processes.gateway) { return Err("Gateway đang chạy".into()); }
    if cfg.profiles.iter().all(|p| !p.enabled) { return Err("Hãy bật ít nhất một MCP".into()); }
    let entry = supergateway_entry(&cfg)?;
    if version(&node_program(&cfg), "--version").is_none() { return Err("Chưa có Node.js".into()); }
    let listener = TcpListener::bind(("127.0.0.1", cfg.gateway_port))
        .map_err(|e| format!("Cổng {} đã được sử dụng: {e}", cfg.gateway_port))?;
    drop(listener);

    let mut servers = Map::new();
    let mut gateway_secrets=secret_env::Env::new();
    processes.approval.take();
    let approved_profiles:Vec<(String,String)>=cfg.profiles.iter().filter(|p|p.enabled&&p.folder_access.as_ref().is_some_and(folder_access::requires_oauth)).map(|p|(p.id.clone(),p.name.clone())).collect();
    let approval=if approved_profiles.is_empty(){None}else{Some(approval_broker::Broker::start(app.clone(),approved_profiles)?)};
    for p in cfg.profiles.iter().filter(|p| p.enabled) {
        validate_profile(p)?;
        let obj = if p.folder_access.is_some() {
            if p.kind!="stdio"{return Err("Chế độ thư mục chỉ hỗ trợ STDIO".into());}
            let scoped=folder_access::scoped_profile(p,&state.config_path)?;
            let mut obj=json!({"command":scoped.command,"args":scoped.args,"outputTransport":"streamableHttp"});
            if p.folder_access.as_ref().is_some_and(folder_access::requires_oauth){
                let (env,key)=approval.as_ref().ok_or("Chưa mở kênh phê duyệt")?.environment(&p.id)?;
                gateway_secrets.insert(format!("approval-{}",p.id),key);
                obj["env"]=env;
            }
            obj
        } else if p.kind == "stdio" {
            let env=secret_env::load(&state.config_path,&p.id)?;
            managed::verify_required_env(&state,p,&env)?;
            let mut obj=if env.is_empty(){
                json!({"command":p.command,"args":p.args,"outputTransport":"streamableHttp"})
            }else{
                for (i,value) in env.into_values().enumerate(){gateway_secrets.insert(format!("{}-{i}",p.id),value);}
                let launcher=std::env::current_exe().map_err(|e|e.to_string())?;
                json!({"command":path_string(launcher),"args":["--mcp-launch",&path_string(state.config_path.clone()),&p.id],"outputTransport":"streamableHttp"})
            };
            if let Some(path)=profile_node_path(&p.command) {obj["env"]=json!({"PATH":path});}
            obj
        } else {
            json!({"url":p.url,"type":p.kind,"outputTransport":"streamableHttp"})
        };
        servers.insert(p.slug.clone(), obj);
    }
    let file = runtime_dir(&cfg).join("gateway-servers.json");
    fs::create_dir_all(runtime_dir(&cfg)).map_err(|e| e.to_string())?;
    fs::write(&file, serde_json::to_vec_pretty(&json!({
        "port":cfg.gateway_port, "host":"127.0.0.1", "outputTransport":"streamableHttp", "mcpServers":servers
    })).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;

    let mut cmd = windows_command(&node_program(&cfg));
    cmd.arg(entry).arg("--config").arg(&file)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    local_bin_env(&mut cmd, &cfg);
    let mut proc = ManagedChild::spawn(&mut cmd).map_err(|e| format!("Không chạy được Supergateway: {e}"))?;
    fn stream_gateway<R:std::io::Read+Send+'static>(app:AppHandle,reader:R,secrets:Arc<secret_env::Env>){
        thread::spawn(move||{
            for line in BufReader::new(reader).lines().map_while(Result::ok){
                emit_log(&app,"Gateway",secret_env::redact(&line,&secrets));
            }
        });
    }
    let secrets=Arc::new(gateway_secrets);
    if let Some(stdout) = proc.stdout.take() { stream_gateway(app.clone(),stdout,secrets.clone()); }
    if let Some(stderr) = proc.stderr.take() { stream_gateway(app.clone(),stderr,secrets); }
    processes.gateway = Some(proc);
    processes.approval=approval;
    emit_log(&app, "System", format!("Gateway bắt đầu trên 127.0.0.1:{}", cfg.gateway_port));
    Ok(())
}

#[tauri::command]
fn stop_gateway(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let mut processes = state.processes.lock().map_err(|e| e.to_string())?;
    kill_child(&mut processes.tunnel);
    processes.approval.take();
    cloudflare::stop_setup_locked(&state,&mut processes);
    kill_child(&mut processes.gateway);
    cloudflare::reset(&state);
    stop_proxy(&state);
    drop(processes);
    emit_log(&app, "System", "Đã dừng Gateway và Tunnel");
    Ok(())
}

#[tauri::command]
async fn start_tunnel(app: AppHandle, consent: bool) -> AppResult<()> {
    tauri::async_runtime::spawn_blocking(move || start_tunnel_sync(app.clone(), app.state::<AppState>(), consent))
        .await.map_err(|e| e.to_string())?
}
fn start_tunnel_sync(app: AppHandle, state: State<'_, AppState>, consent: bool) -> AppResult<()> {
    if !consent { return Err("Cần xác nhận rủi ro bảo mật trước khi mở public tunnel".into()); }
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ cài đặt hoặc kiểm tra ngrok.")?;
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    if !cfg.oauth_enabled && cfg.profiles.iter().any(|p|p.enabled&&p.folder_access.as_ref().is_some_and(folder_access::requires_oauth)){
        return Err("Bật OAuth trước khi public MCP có Terminal phê duyệt.".into());
    }
    let cf = cfg.tunnel_provider==TunnelProvider::Cloudflare;
    if cf && !cfg.oauth_enabled {return Err("Cloudflare yêu cầu OAuth luôn bật.".into());}
    let cf_creds = if cf {Some(cloudflare::credentials(&state)?)} else {None};
    let selected = if cf {None}else{ngrok_profiles::selected(&state,&cfg)?};
    if let Some(p)=&selected { if !cfg.oauth_enabled {return Err("Bật OAuth trước khi mở Tunnel với cấu hình đã lưu.".into());} cfg.ngrok_domain=p.domain.clone(); }
    let mut processes = state.processes.lock().map_err(|e| e.to_string())?;
    if is_alive(&mut processes.cloudflare_setup) { return Err("Dừng connector thiết lập Cloudflare trước khi mở Tunnel.".into()); }
    if !is_alive(&mut processes.gateway) { return Err("Hãy chạy Gateway trước".into()); }
    if !gateway_port_ready(cfg.gateway_port) { return Err("Gateway đang khởi động. Hãy thử lại khi cổng đã sẵn sàng.".into()); }
    if is_alive(&mut processes.tunnel) { return Err("Tunnel đang chạy".into()); }
    if cf {if version(&cloudflare::program(&cfg),"--version").is_none(){return Err("Chưa cài cloudflared".into());}}
    else if version(&ngrok_program(&cfg), "version").is_none() { return Err("Chưa cài ngrok".into()); }
    let instance=uuid::Uuid::new_v4().to_string();
    let cf_base=cf_creds.as_ref().map(|c|format!("https://{}",c.domain));
    let cf_slug=cfg.profiles.iter().find(|p|p.enabled).map(|p|p.slug.clone()).ok_or("Hãy bật ít nhất một MCP")?;
    let health_probe=cf.then(||oauth::HealthProbe::new(&cf_slug));
    let mut cmd=if let Some(c)=&cf_creds {cloudflare::command(&state,&cfg,c)?}else{windows_command(&ngrok_program(&cfg))};
    cloudflare::reset(&state);
    let target_port = if cfg.oauth_enabled { cfg.oauth_port } else { cfg.gateway_port };
    if cfg.oauth_enabled {
        if cfg.oauth_port == cfg.gateway_port { return Err("Cổng OAuth phải khác cổng Gateway".into()); }
        let mut proxy = state.proxy.lock().map_err(|e| e.to_string())?;
        // No tunnel is live here. Recreate the proxy for the new provider/instance.
        if let Some(p) = proxy.take() { p.stop(); }
        if proxy.is_none() {
            let app2 = app.clone();
            let notify: Arc<dyn Fn(&oauth::PendingView) + Send + Sync> = Arc::new(move |view| {
                let _ = app2.emit("oauth-request", view.clone());
                emit_log(&app2, "System", format!("Yêu cầu OAuth từ {}: mã {}", view.client_name, view.match_code));
                if let Some(w) = app2.get_webview_window("main") {
                    let _ = w.unminimize();
                    let _ = w.show();
                    let _ = w.set_focus();
                    let _ = w.request_user_attention(Some(tauri::UserAttentionType::Critical));
                }
            });
            let audit_app = app.clone();
            let ctx = oauth::ProxyCtx { oauth: state.oauth.clone(), upstream_port: cfg.gateway_port, notify, public_origin: cf_base.clone(), instance_id: if cf{Some(instance.clone())}else{None}, health_probe: health_probe.clone(), audit: Some(Arc::new(move |source, line| emit_log(&audit_app, source, line))) };
            *proxy = Some(oauth::Proxy::start(ctx, cfg.oauth_port)?);
        }
    }
    if !cf {
        if let Some(p)=&selected { cmd.env("NGROK_AUTHTOKEN",&p.authtoken); }
        cmd.args(["http", &format!("http://127.0.0.1:{target_port}"), "--log", "stdout", "--log-format", "json"]);
        if !cfg.ngrok_domain.is_empty() {
            cmd.arg("--url").arg(format!("https://{}", cfg.ngrok_domain));
            emit_log(&app, "System", format!("ngrok dùng domain cố định https://{} → 127.0.0.1:{}", cfg.ngrok_domain, target_port));
        }
    }
    if cfg.oauth_enabled {
        emit_log(&app, "System", format!("OAuth bật: {} → proxy {} → Gateway {}", if cf{"Cloudflare"}else{"ngrok"}, cfg.oauth_port, cfg.gateway_port));
    } else {
        emit_log(&app, "System", "CẢNH BÁO: Tunnel KHÔNG có xác thực (OAuth đang tắt)");
    }
    cmd
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut proc = match ManagedChild::spawn(&mut cmd) {
        Ok(p) => p,
        Err(_) => { stop_proxy(&state); return Err(format!("Không chạy được {}",if cf{"cloudflared"}else{"ngrok"})); }
    };
    if let Ok(mut e)=state.ngrok_error.lock(){*e=None;}
    if cf {
        if let Some(stdout)=proc.stdout.take(){cloudflare::stream(app.clone(),stdout);}
        if let Some(stderr)=proc.stderr.take(){cloudflare::stream(app.clone(),stderr);}
    }else{
        if let Some(stdout)=proc.stdout.take(){ngrok_auth::stream_ngrok(app.clone(),stdout);}
        if let Some(stderr)=proc.stderr.take(){ngrok_auth::stream_ngrok(app.clone(),stderr);}
    }
    let pid=proc.id();
    processes.tunnel=Some(proc);
    if let (Some(base),Some(marker))=(cf_base,health_probe) {
        cloudflare::monitor(app.clone(),pid,instance,base,cf_slug,marker);
        emit_log(&app,"System","Cloudflare đang kết nối. Chờ xác minh HTTPS và OAuth.");
    }else{
        emit_log(&app,"System","Đã yêu cầu mở tunnel. Chờ ngrok kết nối.");
    }
    drop(processes);
    Ok(())
}

#[tauri::command]
fn stop_tunnel(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let mut processes = state.processes.lock().map_err(|e| e.to_string())?;
    if let Some(broker)=&processes.approval{broker.cancel_pending();}
    cloudflare::stop_setup_locked(&state,&mut processes);
    kill_child(&mut processes.tunnel);
    cloudflare::reset(&state);
    stop_proxy(&state);
    drop(processes);
    emit_log(&app, "System", "Đã dừng Tunnel");
    Ok(())
}

#[tauri::command]
fn oauth_configure(app: AppHandle, enabled: bool, port: u16, state: State<'_, AppState>) -> AppResult<()> {
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    let processes = state.processes.lock().map_err(|e| e.to_string())?;
    if processes.tunnel.is_some() || processes.cloudflare_setup.is_some() { return Err("Dừng Tunnel và connector thiết lập trước khi đổi OAuth".into()); }
    drop(processes);
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    if port < 1024 { return Err("Cổng OAuth phải từ 1024 trở lên".into()); }
    if port == cfg.gateway_port { return Err("Cổng OAuth phải khác cổng Gateway".into()); }
    if !enabled && (cfg.tunnel_provider==TunnelProvider::Cloudflare||cfg.ngrok_profile_id.is_some()||cfg.profiles.iter().any(|p|p.enabled&&p.folder_access.as_ref().is_some_and(folder_access::requires_oauth))){return Err("Cấu hình Tunnel hiện tại yêu cầu OAuth. Không thể tắt xác thực.".into());}
    cfg.oauth_enabled = enabled;
    cfg.oauth_port = port;
    persist(&state, &cfg)?;
    emit_log(&app, "System", format!("OAuth {} (cổng proxy {port})", if enabled { "bật" } else { "tắt" }));
    Ok(())
}

#[tauri::command]
fn oauth_decide(app: AppHandle, id: String, allow: bool, state: State<'_, AppState>) -> AppResult<()> {
    state.oauth.decide(&id, allow)?;
    emit_log(&app, "System", if allow { "Đã cho phép yêu cầu OAuth" } else { "Đã từ chối yêu cầu OAuth" });
    Ok(())
}

#[tauri::command]
fn oauth_revoke(app: AppHandle, grant_id: Option<String>, state: State<'_, AppState>) -> AppResult<()> {
    state.oauth.revoke(grant_id.as_deref());
    emit_log(&app, "System", if grant_id.is_some() { "Đã thu hồi một phiên OAuth" } else { "Đã thu hồi tất cả phiên OAuth" });
    Ok(())
}

#[tauri::command]
fn oauth_reset_secret(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    state.oauth.reset_manual_secret();
    emit_log(&app, "System", "Đã tạo lại client secret OAuth và thu hồi các phiên của client thủ công");
    Ok(())
}

#[tauri::command]
async fn install_tool(app: AppHandle, state: State<'_, AppState>, tool: String) -> AppResult<String> {
    if !TOOL_IDS.contains(&tool.as_str()) { return Err("Công cụ không hợp lệ".into()); }
    let cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    // The MutexGuard must be dropped before awaiting spawn_blocking.
    // An explicit lexical scope ensures the async Tauri command remains Send.
    {
        let processes = state.processes.lock().map_err(|e| e.to_string())?;
        if processes.gateway.is_some() || processes.tunnel.is_some() || processes.cloudflare_setup.is_some() {
            return Err("Dừng Gateway/Tunnel trước khi cài hoặc cập nhật".into());
        }
    }
    let script_path = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("install-tools.ps1");
    if let Some(parent) = script_path.parent() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
    fs::write(&script_path, include_str!("../scripts/install-tools.ps1")).map_err(|e| e.to_string())?;
    let target = path_string(tool_dir(&cfg, &tool));
    let node_exe = node_program(&cfg);
    emit_log(&app, "Installer", format!("Bắt đầu cài {tool} vào {target}"));
    let app2 = app.clone();
    let output = tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = windows_command("powershell.exe");
        cmd.arg("-NoProfile").arg("-NonInteractive").arg("-ExecutionPolicy").arg("Bypass")
            .arg("-File").arg(script_path).arg("-Kind").arg(tool)
            .arg("-Target").arg(target).arg("-NodeExe").arg(node_exe);
        ManagedChild::output(&mut cmd).map_err(|e| format!("Không chạy được PowerShell installer: {e}"))
    }).await.map_err(|e| e.to_string())??;
    let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
    for line in out.lines().chain(err.lines()) { emit_log(&app2, "Installer", line); }
    if !output.status.success() { return Err(format!("Cài đặt thất bại: {}", if err.is_empty() { &out } else { &err })); }
    emit_log(&app2, "Installer", "Cài đặt hoàn tất. Kiểm tra môi trường để cập nhật trạng thái.");
    Ok(if out.is_empty() { "Cài đặt thành công".into() } else { out })
}

// ── Connection probe ─────────────────────────────────────────
// Performs a real MCP handshake (initialize → tools/list) and collects warnings the server printed,
// e.g. "Could not connect to Blender". Read-only: no tool is ever called.

#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProbeResult {
    ok: bool,
    /// "gateway" | "stdio" | "http" | "sse"
    via: String,
    server: String,
    tools: Vec<String>,
    warnings: Vec<String>,
    error: Option<String>,
    elapsed_ms: u64,
    /// Handshake worked AND the server printed no error-level lines (e.g. "Failed to connect to Blender").
    connected: bool,
    /// The profile was switched off because it is not connected.
    disabled: bool,
    /// The profile is enabled after this call.
    enabled: bool,
}

type Handshake = AppResult<(String, Vec<String>)>;

// The first start of uvx/npx may download packages, so initialize gets a long timeout.
const PROBE_INIT_TIMEOUT: Duration = Duration::from_secs(90);
const PROBE_STEP_TIMEOUT: Duration = Duration::from_secs(20);

fn init_request() -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-03-26","capabilities":{},
        "clientInfo":{"name":"mcp-tunnel-manager","version":env!("CARGO_PKG_VERSION")}}})
}
fn server_label(init: &Value) -> String {
    let info = &init["result"]["serverInfo"];
    format!("{} {}", info["name"].as_str().unwrap_or("MCP"), info["version"].as_str().unwrap_or("")).trim().to_string()
}
fn tool_names(list: &Value) -> Vec<String> {
    list["result"]["tools"].as_array()
        .map(|tools| tools.iter().filter_map(|t| t["name"].as_str().map(String::from)).collect())
        .unwrap_or_default()
}
fn rpc_error(v: &Value) -> Option<String> {
    v.get("error").map(|e| e["message"].as_str().unwrap_or("lỗi JSON-RPC").to_string())
}
fn http_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body: String = resp.into_string().unwrap_or_default().chars().take(200).collect();
            format!("HTTP {code}: {}", body.trim())
        }
        other => format!("Không kết nối được: {other}"),
    }
}

/// Lines that look like problems; keeps the last few distinct ones.
fn warning_lines(lines: &[String]) -> Vec<String> {
    const KEYS: [&str; 10] = ["error", "warn", "fail", "refused", "could not", "cannot", "traceback", "exception", "not found", "lỗi"];
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        let mut t = line.trim();
        // Drop a leading "2026-11-23 21:02:03,011 - " style timestamp so repeats collapse.
        if t.starts_with(|c: char| c.is_ascii_digit()) {
            if let Some((head, rest)) = t.split_once(" - ") {
                if head.chars().all(|c| c.is_ascii_digit() || " -:.,T".contains(c)) { t = rest; }
            }
        }
        let low = t.to_lowercase();
        if t.is_empty() || !KEYS.iter().any(|k| low.contains(k)) { continue; }
        let short: String = t.chars().take(300).collect();
        if !out.contains(&short) { out.push(short); }
    }
    let skip = out.len().saturating_sub(6);
    out.into_iter().skip(skip).collect()
}

/// Supergateway tags each child's output as "[supergateway] [slug] …" and also echoes JSON-RPC traffic
/// ("Child → StreamableHttp: {...}"). Traffic is not diagnostics: tool descriptions in it contain words like
/// "error", which would flag a healthy MCP. Keep only this MCP's own non-traffic lines.
fn gateway_line_is_ours(line: &str, own_tag: &str) -> bool {
    if line.contains("\"jsonrpc\"") || line.contains('→') || line.contains("->") { return false; }
    let tagged = line.trim_start().strip_prefix("[supergateway]").map(str::trim_start).is_some_and(|rest| rest.starts_with('['));
    !tagged || line.contains(own_tag)
}

fn has_error_lines(lines: &[String]) -> bool {
    const KEYS: [&str; 8] = ["error", "fail", "refused", "could not", "cannot", "traceback", "exception", "lỗi"];
    lines.iter().any(|l| { let low = l.to_lowercase(); KEYS.iter().any(|k| low.contains(k)) })
}

/// Handshake over a message stream (stdio, or legacy SSE where replies arrive on the event stream).
fn stream_handshake(send: &mut dyn FnMut(&Value) -> AppResult<()>, rx: &mpsc::Receiver<String>) -> Handshake {
    let wait = |id: i64, timeout: Duration| -> AppResult<Value> {
        let deadline = Instant::now() + timeout;
        loop {
            let line = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).map_err(|e| match e {
                RecvTimeoutError::Timeout => "Hết thời gian chờ phản hồi từ MCP".to_string(),
                RecvTimeoutError::Disconnected => "MCP đã thoát trước khi phản hồi".to_string(),
            })?;
            if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                if v["id"].as_i64() == Some(id) { return Ok(v); }
            }
        }
    };
    send(&init_request())?;
    let init = wait(1, PROBE_INIT_TIMEOUT)?;
    if let Some(e) = rpc_error(&init) { return Err(format!("initialize lỗi: {e}")); }
    send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
    send(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}))?;
    let list = wait(2, PROBE_STEP_TIMEOUT)?;
    if let Some(e) = rpc_error(&list) { return Err(format!("tools/list lỗi: {e}")); }
    Ok((server_label(&init), tool_names(&list)))
}

/// Starts the STDIO command on its own, handshakes, then kills the whole process tree.
fn probe_stdio(cfg: &AppConfig, p: &Profile) -> (Handshake, Vec<String>) {
    probe_stdio_env(cfg,p,&secret_env::Env::new())
}
fn probe_stdio_env(cfg: &AppConfig, p: &Profile, env:&secret_env::Env) -> (Handshake, Vec<String>) {
    // Resolve bare names like "npx" to npx.cmd the way a shell would.
    let bare = !p.command.contains(['\\', '/']) && Path::new(&p.command).extension().is_none();
    let program = if bare { which(&p.command).map(path_string).unwrap_or_else(|| p.command.clone()) } else { p.command.clone() };
    let mut cmd = windows_command(&program);
    cmd.args(&p.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    local_bin_env(&mut cmd, cfg);
    if let Some(path)=profile_node_path(&p.command) {cmd.env("PATH",path);}
    cmd.envs(env);
    let mut child = match ManagedChild::spawn(&mut cmd) {
        Ok(child) => child,
        Err(e) => return (Err(format!("Không chạy được \"{}\": {e}", p.command)), vec![]),
    };
    let (tx, rx) = mpsc::channel();
    if let Some(out) = child.stdout.take() {
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() { break; }
            }
        });
    }
    let stderr = Arc::new(Mutex::new(Vec::<String>::new()));
    if let Some(err) = child.stderr.take() {
        let stderr = stderr.clone();
        thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                if let Ok(mut v) = stderr.lock() { v.push(line); }
            }
        });
    }
    let result = {
        let mut stdin = child.stdin.take();
        let mut send = |v: &Value| -> AppResult<()> {
            let w = stdin.as_mut().ok_or_else(|| "stdin đã đóng".to_string())?;
            writeln!(w, "{v}").and_then(|_| w.flush()).map_err(|e| format!("Không gửi được tới MCP: {e}"))
        };
        stream_handshake(&mut send, &rx)
    };
    thread::sleep(Duration::from_millis(300)); // let late stderr lines arrive
    kill_child(&mut Some(child));
    let lines = stderr.lock().map(|v| v.iter().map(|line|secret_env::redact(line,env)).collect()).unwrap_or_default();
    let result=result.map(|(server,tools)|(secret_env::redact(&server,env),tools.into_iter().map(|t|secret_env::redact(&t,env)).collect()))
        .map_err(|e|secret_env::redact(&e,env));
    (result, lines)
}

/// Streamable HTTP (also what Supergateway exposes at /{slug}/mcp).
fn probe_streamable(url: &str) -> Handshake {
    let mut session: Option<String> = None;
    let mut post = |v: &Value, timeout: Duration| -> AppResult<Option<Value>> {
        let mut req = ureq::post(url).timeout(timeout)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        if let Some(s) = &session { req = req.set("Mcp-Session-Id", s); }
        let resp = req.send_string(&v.to_string()).map_err(http_err)?;
        if let Some(s) = resp.header("mcp-session-id") { session = Some(s.to_string()); }
        let Some(id) = v.get("id").cloned() else { return Ok(None) };
        let body = resp.into_string().map_err(|e| e.to_string())?;
        let body = body.trim();
        let candidates: Vec<&str> = if body.starts_with('{') { vec![body] }
            else { body.lines().filter_map(|l| l.strip_prefix("data:")).map(str::trim).collect() };
        Ok(candidates.into_iter().filter_map(|c| serde_json::from_str::<Value>(c).ok()).find(|m| m.get("id") == Some(&id)))
    };
    let init = post(&init_request(), PROBE_INIT_TIMEOUT)?.ok_or("initialize không có phản hồi")?;
    if let Some(e) = rpc_error(&init) { return Err(format!("initialize lỗi: {e}")); }
    post(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}), PROBE_STEP_TIMEOUT)?;
    let list = post(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}), PROBE_STEP_TIMEOUT)?
        .ok_or("tools/list không có phản hồi")?;
    if let Some(e) = rpc_error(&list) { return Err(format!("tools/list lỗi: {e}")); }
    Ok((server_label(&init), tool_names(&list)))
}

fn resolve_url(base: &str, endpoint: &str) -> String {
    if endpoint.starts_with("http://") || endpoint.starts_with("https://") { return endpoint.into(); }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let host_end = base[scheme_end..].find('/').map(|i| scheme_end + i).unwrap_or(base.len());
    if endpoint.starts_with('/') { return format!("{}{}", &base[..host_end], endpoint); }
    let dir_end = base.rfind('/').filter(|&i| i >= host_end).unwrap_or(host_end);
    format!("{}/{}", &base[..dir_end], endpoint)
}

/// Legacy HTTP+SSE: GET opens the stream, the "endpoint" event says where to POST.
fn probe_sse(url: &str) -> Handshake {
    let resp = ureq::get(url).set("Accept", "text/event-stream")
        .timeout(PROBE_INIT_TIMEOUT + PROBE_STEP_TIMEOUT).call().map_err(http_err)?;
    let (tx, rx) = mpsc::channel::<String>();
    let (endpoint_tx, endpoint_rx) = mpsc::channel::<String>();
    let reader = resp.into_reader();
    thread::spawn(move || {
        let mut event = String::new();
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            if let Some(name) = line.strip_prefix("event:") { event = name.trim().into(); }
            else if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim().to_string();
                if event == "endpoint" { let _ = endpoint_tx.send(data); }
                else if tx.send(data).is_err() { break; }
            } else if line.is_empty() { event.clear(); }
        }
    });
    let endpoint = endpoint_rx.recv_timeout(PROBE_STEP_TIMEOUT)
        .map_err(|_| "Server SSE không gửi event endpoint".to_string())?;
    let post_url = resolve_url(url, &endpoint);
    let mut send = |v: &Value| -> AppResult<()> {
        ureq::post(&post_url).timeout(PROBE_STEP_TIMEOUT).set("Content-Type", "application/json")
            .send_string(&v.to_string()).map(|_| ()).map_err(http_err)
    };
    stream_handshake(&mut send, &rx)
}

async fn run_probe(app: &AppHandle, state: &State<'_, AppState>, profile: Profile, gateway_running: bool) -> AppResult<ProbeResult> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    // While the Gateway serves this MCP, test through it: a second copy could fight over
    // single-client resources such as the Blender add-on socket.
    let via = if gateway_running && profile.enabled { "gateway" } else { profile.kind.as_str() }.to_string();
    let log_seq = state.gateway_log.lock().map(|l| l.0).unwrap_or(0);
    let started = Instant::now();
    let name = profile.name.clone();
    let own_tag = format!("[{}]", profile.slug);
    let (slug, port, via2) = (profile.slug.clone(), cfg.gateway_port, via.clone());
    let scoped=profile.folder_access.is_some();
    let env=if profile.kind=="stdio"&&!scoped{secret_env::load(&state.config_path,&profile.id)?}else{secret_env::Env::new()};
    if profile.kind=="stdio"&&!scoped{managed::verify_required_env(&state,&profile,&env)?;}
    let profile=if scoped&&via!="gateway"{folder_access::scoped_profile(&profile,&state.config_path)?}else{profile};
    let probe_env=env.clone();
    let (handshake, stderr) = tauri::async_runtime::spawn_blocking(move || match via2.as_str() {
        "gateway" => (probe_streamable(&format!("http://127.0.0.1:{port}/{slug}/mcp")), vec![]),
        "stdio" => probe_stdio_env(&cfg, &profile,&probe_env),
        "sse" => (probe_sse(&profile.url), vec![]),
        _ => (probe_streamable(&profile.url), vec![]),
    }).await.map_err(|e| e.to_string())?;

    let handshake=handshake.map(|(server,tools)|(secret_env::redact(&server,&env),tools.into_iter().map(|t|secret_env::redact(&t,&env)).collect())).map_err(|e|secret_env::redact(&e,&env));
    let mut output = stderr;
    if via == "gateway" {
        if let Ok(log) = state.gateway_log.lock() {
            let fresh = (log.0.saturating_sub(log_seq) as usize).min(log.1.len());
            output.extend(log.1.iter().skip(log.1.len() - fresh).filter(|l| gateway_line_is_ours(l, &own_tag)).cloned());
        }
    }
    let mut result = ProbeResult { via, warnings: warning_lines(&output), elapsed_ms: started.elapsed().as_millis() as u64, ..Default::default() };
    match handshake {
        Ok((server, tools)) => {
            result.ok = true;
            result.server = server;
            result.tools = tools;
            result.connected = !has_error_lines(&result.warnings);
            if !result.connected {
                result.error = Some("MCP khởi động được nhưng báo lỗi kết nối tới dịch vụ phía sau".into());
            }
            emit_log(app, "System", format!("Kiểm tra {name}: {} qua {} · {} tools",
                if result.connected { "KẾT NỐI OK" } else { "CHƯA KẾT NỐI" }, result.via, result.tools.len()));
        }
        Err(e) => {
            emit_log(app, "System", format!("Kiểm tra {name}: LỖI qua {} · {e}", result.via));
            result.error = Some(e);
        }
    }
    for w in &result.warnings { emit_log(app, "System", format!("  ⚠ {w}")); }
    Ok(result)
}

fn gateway_alive(state: &State<'_, AppState>) -> AppResult<bool> {
    let mut processes = state.processes.lock().map_err(|e| e.to_string())?;
    Ok(is_alive(&mut processes.gateway))
}

fn set_enabled(state: &State<'_, AppState>, id: &str, enabled: bool) -> AppResult<()> {
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    let p = cfg.profiles.iter_mut().find(|p| p.id == id).ok_or("Không tìm thấy MCP")?;
    p.enabled = enabled;
    persist(state, &cfg)
}

fn find_profile(state: &State<'_, AppState>, id: &str) -> AppResult<Profile> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?;
    cfg.profiles.iter().find(|p| p.id == id).cloned().ok_or_else(|| "Không tìm thấy MCP".into())
}

/// Manual diagnostic only: testing must not modify the saved profile.
#[tauri::command]
async fn test_profile(app: AppHandle, state: State<'_, AppState>, id: String, require_gateway: Option<bool>) -> AppResult<ProbeResult> {
    let profile = find_profile(&state, &id)?;
    let gateway_running = gateway_alive(&state)?;
    let was_enabled = profile.enabled;
    if require_gateway.unwrap_or(false) && (!gateway_running || !was_enabled) {
        return Ok(ProbeResult { via: "gateway".into(), enabled: was_enabled, error: Some("Gateway is no longer running or MCP is disabled".into()), ..Default::default() });
    }
    if gateway_running && was_enabled {
        let port = state.config.lock().map_err(|e| e.to_string())?.gateway_port;
        if !gateway_port_ready(port) {
            return Ok(ProbeResult { via: "gateway".into(), enabled: was_enabled,
                error: Some("Gateway đang khởi động, hãy kiểm tra lại khi sẵn sàng".into()),
                ..Default::default() });
        }
    }
    let mut result = run_probe(&app, &state, profile, gateway_running).await?;
    result.enabled = was_enabled;
    Ok(result)
}

/// The only way to switch an MCP on: it is enabled only if the connection test passes.
#[tauri::command]
async fn enable_profile(app: AppHandle, state: State<'_, AppState>, id: String) -> AppResult<ProbeResult> {
    if gateway_alive(&state)? { return Err("Hãy dừng Gateway trước khi bật/tắt MCP".into()); }
    let profile = find_profile(&state, &id)?;
    let name = profile.name.clone();
    let mut result = run_probe(&app, &state, profile, false).await?;
    if result.connected {
        set_enabled(&state, &id, true)?;
        result.enabled = true;
        emit_log(&app, "System", format!("Đã bật {name}"));
    } else {
        set_enabled(&state, &id, false)?;
        emit_log(&app, "System", format!("Không bật {name}: chưa kết nối được"));
    }
    Ok(result)
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn run() {
    if let Some(code)=folder_access::launch_mode(){std::process::exit(code);}
    if let Some(code)=secret_env::launch_mode(){std::process::exit(code);}
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            fs::create_dir_all(&data)?;
            let config_path = data.join("settings.json");
            let config = load_config(&config_path, &data.join("tools"));
            app.manage(AppState {
                config_path,
                package_job: Mutex::new(()),
                config: Mutex::new(config),
                processes: Mutex::new(Processes::default()),
                gateway_log: Mutex::new((0, VecDeque::new())),
                oauth: Arc::new(oauth::OAuth::load(data.join("oauth.json"))),
                proxy: Mutex::new(None),
                ngrok_error: Mutex::new(None),
                cloudflare_run: Mutex::new(None),
                cloudflare_setup: Mutex::new(None),
            });
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                if let Ok(hwnd) = window.hwnd() {
                    if let Err(e) = process_lifecycle::install_shutdown_hook(hwnd.0.cast()) {
                        emit_log(app.handle(), "System", format!("Windows shutdown hook: {e}; using native event loop fallback"));
                    }
                }
            }
            tray::setup(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            } else if window.label() == tray::PANEL {
                tray::on_window_event(window, event);
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot, save_settings, save_profile, delete_profile,
            start_gateway, stop_gateway, start_tunnel, stop_tunnel,
            cloudflare::set_tunnel_provider, cloudflare::save_cloudflare,
            cloudflare::start_cloudflare_setup, cloudflare::stop_cloudflare_setup, cloudflare::check_cloudflare_health,
            ngrok_profiles::ngrok_profile_save, ngrok_profiles::ngrok_profile_select, ngrok_profiles::ngrok_profile_delete, ngrok_profiles::ngrok_profile_quota,
            install_tool, ngrok_auth::save_ngrok_token, ngrok_auth::ngrok_auth_status, ngrok_auth::verify_ngrok_auth, set_tool_dir, test_profile, enable_profile, set_ngrok_domain, open_external, read_clipboard,
            oauth_configure, oauth_decide, oauth_revoke, oauth_reset_secret,
            managed::managed_runtime, managed::managed_npm_preflight, managed::managed_install_node_version, managed::managed_install_uv, managed::managed_list, managed::managed_install, managed::managed_attach, managed::managed_remove, managed::managed_registry, managed::managed_external, managed::managed_adopt_existing,
            secret_env::managed_env_keys, secret_env::managed_set_env, folder_access::set_folder_access,
            approval_broker::terminal_pending, approval_broker::terminal_decide,
            tray::tray_state, tray::tray_fit, tray::tray_action,
            managed::ops::managed_doctor, managed::ops::managed_switch_version, managed::ops::managed_history, managed::ops::managed_export_backup, managed::ops::managed_import_backup
        ])
        .build(tauri::generate_context!())
        .expect("Không thể khởi động MCP Tunnel Manager");
    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            // Tao sends Exit during WM_ENDSESSION, on the UI thread. Do not
            // wait for worker locks, taskkill, sockets, or pending approvals.
            // All app-owned service trees live in non-inheritable kill-on-close
            // jobs; Windows closes their handles when this process exits.
            #[cfg(windows)]
            { let _ = handle; std::process::exit(0); }
            #[cfg(not(windows))]
            if let Some(state) = handle.try_state::<AppState>() {
                if let Ok(mut processes) = state.processes.lock() {
                    kill_child(&mut processes.tunnel);
                    processes.approval.take();
                    cloudflare::stop_setup_locked(&state,&mut processes);
                    kill_child(&mut processes.gateway);
                }
                stop_proxy(&state);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_sse_endpoints() {
        assert_eq!(resolve_url("http://h:1/sse", "/messages?s=1"), "http://h:1/messages?s=1");
        assert_eq!(resolve_url("http://h:1/a/sse", "messages"), "http://h:1/a/messages");
        assert_eq!(resolve_url("http://h:1", "/m"), "http://h:1/m");
        assert_eq!(resolve_url("http://h:1/sse", "https://x/y"), "https://x/y");
    }

    #[test]
    fn keeps_only_problem_lines() {
        let lines: Vec<String> = [
            "INFO - Processing request of type ListToolsRequest",
            "ERROR - Failed to connect to Blender: [WinError 10061] refused",
            "ERROR - Failed to connect to Blender: [WinError 10061] refused",
            "WARNING - Could not connect to Blender on startup",
        ].iter().map(|s| s.to_string()).collect();
        let w = warning_lines(&lines);
        assert_eq!(w.len(), 2);
        assert!(w[0].contains("Failed to connect"));
    }

    #[test]
    fn only_known_https_pages_open() {
        assert!(openable("https://dashboard.ngrok.com/domains"));
        assert!(openable("https://dashboard.ngrok.com/get-started/your-authtoken"));
        assert!(!openable("http://dashboard.ngrok.com/domains"));
        assert!(!openable("https://evil.example/dashboard.ngrok.com"));
        assert!(!openable("https://dashboard.ngrok.com.evil.example/"));
        assert!(!openable("https://dashboard.ngrok.com/x&calc"));
    }

    #[test]
    fn normalizes_ngrok_domains() {
        assert_eq!(normalize_domain("https://My-App.ngrok-free.app/").unwrap(), "my-app.ngrok-free.app");
        assert_eq!(normalize_domain("  ").unwrap(), "");
        assert!(normalize_domain("not a domain").is_err());
        assert!(normalize_domain("localhost").is_err());
    }

    #[test]
    fn gateway_traffic_and_other_mcps_are_ignored() {
        let tag = "[blender]";
        let traffic = r#"[supergateway] [blender] Child → StreamableHttp: {"jsonrpc":"2.0","id":2,"result":{"tools":[{"description":"Raises an error if"}]}}"#;
        assert!(!gateway_line_is_ours(traffic, tag));
        assert!(!gateway_line_is_ours("[supergateway] [solidcraft] ERROR: something", tag));
        assert!(gateway_line_is_ours("[supergateway] [blender] ERROR - Failed to connect to Blender", tag));
        assert!(gateway_line_is_ours("[supergateway] Listening on port 8000", tag));
    }

    #[test]
    fn only_error_lines_block_enabling() {
        let npm = vec!["npm warn deprecated inflight@1.0.6".to_string()];
        assert!(!has_error_lines(&npm));
        let blender = vec!["BlenderMCPServer - ERROR - Failed to connect to Blender".to_string()];
        assert!(has_error_lines(&blender));
    }

    /// Real probe of a STDIO profile. Opt-in: `MCP_PROBE_CMD="uvx mcp-for-blender" cargo test -- --ignored`
    #[test]
    #[ignore]
    fn probes_real_stdio_server() {
        let raw = std::env::var("MCP_PROBE_CMD").expect("set MCP_PROBE_CMD");
        let mut parts = raw.split_whitespace().map(String::from);
        let profile = Profile {
            id: "t".into(), name: "t".into(), slug: "t".into(), kind: "stdio".into(),
            command: parts.next().unwrap(), args: parts.collect(), url: String::new(), enabled: true, managed_package_id: None, folder_access: None,
        };
        let cfg = AppConfig { install_dir: std::env::temp_dir().to_string_lossy().into(), gateway_port: 8000, profiles: vec![], tool_dirs: HashMap::new(), ngrok_domain: String::new(), ngrok_profile_id: None, tunnel_provider: TunnelProvider::Ngrok, oauth_enabled: true, oauth_port: 8001 };
        let (result, stderr) = probe_stdio(&cfg, &profile);
        let (server, tools) = result.expect("handshake");
        println!("server={server} tools={}", tools.len());
        for w in warning_lines(&stderr) { println!("warn: {w}"); }
        assert!(!tools.is_empty());
    }
}