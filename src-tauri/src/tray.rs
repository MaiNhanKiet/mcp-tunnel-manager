//! The tray icon: hover text with the live state, and a small themed panel instead of the
//! plain Windows menu. The panel is a second window of the same page (`index.html#tray`).
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder, Window, WindowEvent,
};

const ICON: &str = "mcp-tunnel-tray";
pub(super) const PANEL: &str = "tray";
/// Logical pixels, including the 10 px margin the page keeps around the card.
const WIDTH: f64 = 336.0;

/// Screen area in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area { x: f64, y: f64, w: f64, h: f64 }

pub(super) struct Panel {
    /// Where the icon was when it was last clicked.
    anchor: Mutex<Option<Area>>,
    height: Mutex<f64>,
    hidden_at: Mutex<Option<Instant>>,
    /// The press that closed the panel must not open it again on release.
    closing: AtomicBool,
}

#[derive(Serialize, Clone)]
struct Server { name: String, slug: String }

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrayState {
    gateway_running: bool,
    gateway_ready: bool,
    tunnel_running: bool,
    tunnel_error: Option<String>,
    provider: TunnelProvider,
    oauth_enabled: bool,
    base: String,
    is_public: bool,
    servers: Vec<Server>,
    waiting: Vec<String>,
    terminal_waiting: bool,
    window_visible: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TrayRequest { section: Option<String>, open_tunnel: bool }

/// Unlike `get_snapshot`, starts no program and carries no secret.
fn collect(app: &AppHandle) -> AppResult<TrayState> {
    let state = app.state::<AppState>();
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    if cfg.ngrok_profile_id.is_some() {
        cfg.ngrok_domain = ngrok_profiles::selected(&state, &cfg).ok().flatten().map(|p| p.domain.clone()).unwrap_or_default();
    }
    let mut processes = state.processes.lock().map_err(|e| e.to_string())?;
    let gateway_running = is_alive(&mut processes.gateway);
    let tunnel_running = is_alive(&mut processes.tunnel);
    let terminal_waiting = gateway_running && processes.approval.as_ref().is_some_and(|b| b.waiting());
    drop(processes);
    let gateway_ready = gateway_running && gateway_port_ready(cfg.gateway_port);
    let public = public_address(&state, &cfg, gateway_ready, tunnel_running);
    Ok(TrayState {
        gateway_running,
        gateway_ready,
        tunnel_running,
        tunnel_error: if cfg.tunnel_provider == TunnelProvider::Cloudflare { cloudflare::problem(&state) }
            else { state.ngrok_error.lock().ok().and_then(|e| e.clone()) },
        provider: cfg.tunnel_provider,
        oauth_enabled: cfg.oauth_enabled,
        is_public: public.is_some(),
        base: public.unwrap_or_else(|| format!("http://127.0.0.1:{}", cfg.gateway_port)),
        servers: cfg.profiles.iter().filter(|p| p.enabled).map(|p| Server { name: p.name.clone(), slug: p.slug.clone() }).collect(),
        waiting: state.oauth.status().pending.into_iter().map(|p| p.client_name).collect(),
        terminal_waiting,
        window_visible: app.get_webview_window("main").and_then(|w| w.is_visible().ok()).unwrap_or(false),
    })
}

fn hover_text(s: &TrayState) -> String {
    let gateway = if s.gateway_ready { format!("đang chạy ({} MCP)", s.servers.len()) }
        else if s.gateway_running { "đang khởi động".into() } else { "đã dừng".into() };
    let tunnel = if s.is_public { "đang mở" } else if s.tunnel_running { "đang kết nối" } else { "đã đóng" };
    let mut text = format!("MCP Tunnel Manager\nGateway: {gateway}\nTunnel: {tunnel}");
    if s.terminal_waiting || !s.waiting.is_empty() { text.push_str("\nCó yêu cầu chờ bạn duyệt"); }
    text
}

fn set_hover_text(app: &AppHandle, s: &TrayState) {
    if let Some(icon) = app.tray_by_id(ICON) { let _ = icon.set_tooltip(Some(hover_text(s))); }
}

#[tauri::command]
pub(super) async fn tray_state(app: AppHandle) -> AppResult<TrayState> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = collect(&app)?;
        set_hover_text(&app, &state);
        Ok(state)
    }).await.map_err(|e| e.to_string())?
}

/// The page reports how tall its content is.
#[tauri::command]
pub(super) fn tray_fit(app: AppHandle, height: f64) {
    if !height.is_finite() { return; }
    if let Some(panel) = app.try_state::<Panel>() {
        if let Ok(mut h) = panel.height.lock() { *h = height.clamp(80.0, 1200.0); }
    }
    place(&app);
}

#[tauri::command]
pub(super) fn tray_action(app: AppHandle, action: String, section: Option<String>) -> AppResult<()> {
    let ask = |request: TrayRequest| { let _ = app.emit_to("main", "tray-request", request); };
    match action.as_str() {
        "open" => { hide(&app); show_main_window(&app); if section.is_some() { ask(TrayRequest { section, open_tunnel: false }); } }
        // Going public always needs the confirmation in the main window.
        "open-tunnel" => { hide(&app); show_main_window(&app); ask(TrayRequest { section: Some("dashboard".into()), open_tunnel: true }); }
        "sync" => ask(TrayRequest { section: None, open_tunnel: false }),
        "hide" => { hide(&app); hide_main_window(&app); }
        "close" => hide(&app),
        "quit" => app.exit(0),
        _ => return Err("Thao tác không hợp lệ".into()),
    }
    Ok(())
}

/// Above the icon and centred on it, but always inside the screen; below it when the taskbar is on top.
fn position(icon: Area, screen: Area, w: f64, h: f64) -> (f64, f64) {
    let x = (icon.x + icon.w / 2.0 - w / 2.0).min(screen.x + screen.w - w).max(screen.x);
    let above = icon.y.min(screen.y + screen.h) - h;
    let y = if above >= screen.y { above } else { (icon.y + icon.h).max(screen.y).min(screen.y + screen.h - h).max(screen.y) };
    (x.round(), y.round())
}

fn place(app: &AppHandle) {
    let (Some(window), Some(panel)) = (app.get_webview_window(PANEL), app.try_state::<Panel>()) else { return };
    let Some(icon) = panel.anchor.lock().ok().and_then(|a| *a) else { return };
    let height = panel.height.lock().map(|h| *h).unwrap_or(420.0);
    let monitor = app.monitor_from_point(icon.x + icon.w / 2.0, icon.y + icon.h / 2.0).ok().flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let (scale, area) = (monitor.scale_factor(), monitor.work_area());
    let screen = Area { x: area.position.x as f64, y: area.position.y as f64, w: area.size.width as f64, h: area.size.height as f64 };
    let (w, h) = ((WIDTH * scale).round(), (height * scale).ceil().min(screen.h));
    let (x, y) = position(icon, screen, w, h);
    let _ = window.set_position(PhysicalPosition::new(x as i32, y as i32));
    let _ = window.set_size(PhysicalSize::new(w as u32, h as u32));
}

fn open(app: &AppHandle, icon: Area) {
    let (Some(window), Some(panel)) = (app.get_webview_window(PANEL), app.try_state::<Panel>()) else { return };
    if let Ok(mut anchor) = panel.anchor.lock() { *anchor = Some(icon); }
    place(app);
    let _ = app.emit_to(PANEL, "tray-open", ());
    let _ = window.show();
    let _ = window.set_focus();
}

fn hide(app: &AppHandle) {
    let Some(window) = app.get_webview_window(PANEL) else { return };
    if !window.is_visible().unwrap_or(false) { return; }
    let _ = window.hide();
    if let Some(panel) = app.try_state::<Panel>() {
        if let Ok(mut at) = panel.hidden_at.lock() { *at = Some(Instant::now()); }
    }
    let _ = app.emit_to(PANEL, "tray-close", ());
}

fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") { let _ = window.hide(); }
}

/// Clicking anywhere else closes the panel, like a menu.
pub(super) fn on_window_event(window: &Window, event: &WindowEvent) {
    match event {
        WindowEvent::Focused(false) => hide(window.app_handle()),
        WindowEvent::CloseRequested { api, .. } => { api.prevent_close(); hide(window.app_handle()); }
        _ => {}
    }
}

fn on_icon_event(app: &AppHandle, event: TrayIconEvent) {
    match event {
        TrayIconEvent::Enter { .. } => {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || if let Ok(state) = collect(&app) {
                set_hover_text(&app, &state);
                let _ = app.emit_to(PANEL, "tray-state", state);
            });
        }
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => { hide(app); show_main_window(app); }
        TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Down, .. } => {
            let (Some(window), Some(panel)) = (app.get_webview_window(PANEL), app.try_state::<Panel>()) else { return };
            // The press itself takes the focus away, so the panel may already be hidden here.
            let just_hidden = panel.hidden_at.lock().ok().and_then(|at| *at).is_some_and(|at| at.elapsed() < Duration::from_millis(250));
            panel.closing.store(window.is_visible().unwrap_or(false) || just_hidden, Ordering::Relaxed);
        }
        TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Up, position, rect, .. } => {
            let Some(panel) = app.try_state::<Panel>() else { return };
            if panel.closing.swap(false, Ordering::Relaxed) { hide(app); return; }
            let (at, size) = (rect.position.to_physical::<f64>(1.0), rect.size.to_physical::<f64>(1.0));
            open(app, if size.width > 0.0 && size.height > 0.0 { Area { x: at.x, y: at.y, w: size.width, h: size.height } }
                else { Area { x: position.x, y: position.y, w: 0.0, h: 0.0 } });
        }
        _ => {}
    }
}

fn create_panel(app: &tauri::App) -> tauri::Result<()> {
    app.manage(Panel { anchor: Mutex::new(None), height: Mutex::new(420.0), hidden_at: Mutex::new(None), closing: AtomicBool::new(false) });
    let window = WebviewWindowBuilder::new(app, PANEL, WebviewUrl::App("index.html#tray".into()))
        .title("MCP Tunnel Manager").inner_size(WIDTH, 420.0)
        .visible(false).focused(false).decorations(false).transparent(true).shadow(false)
        .resizable(false).maximizable(false).minimizable(false).always_on_top(true).skip_taskbar(true)
        .build()?;
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() { let _ = process_lifecycle::install_shutdown_hook(hwnd.0.cast()); }
    #[cfg(not(windows))]
    let _ = window;
    Ok(())
}

pub(super) fn setup(app: &tauri::App) -> tauri::Result<()> {
    let mut icon = TrayIconBuilder::with_id(ICON)
        .tooltip("MCP Tunnel Manager")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| on_icon_event(tray.app_handle(), event));
    if let Some(image) = app.default_window_icon() { icon = icon.icon(image.clone()); }
    if let Err(e) = create_panel(app) {
        // Without the panel the app must still be reachable from the tray.
        emit_log(app.handle(), "System", format!("Không tạo được bảng khay hệ thống: {e}; dùng menu Windows"));
        let open = MenuItem::with_id(app, "open", "Mở MCP Tunnel Manager", true, None::<&str>)?;
        let hide = MenuItem::with_id(app, "hide", "Ẩn xuống khay hệ thống", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Thoát hoàn toàn (dừng MCP)", true, None::<&str>)?;
        icon = icon.menu(&Menu::with_items(app, &[&open, &hide, &quit])?).on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "hide" => hide_main_window(app),
            "quit" => app.exit(0),
            _ => {}
        });
    }
    icon.build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area { x: 0.0, y: 0.0, w: 1920.0, h: 1032.0 };

    #[test]
    fn panel_sits_above_the_icon_and_inside_the_screen() {
        // Taskbar at the bottom, icon near the clock.
        assert_eq!(position(Area { x: 1700.0, y: 1040.0, w: 24.0, h: 32.0 }, SCREEN, 336.0, 500.0), (1544.0, 532.0));
        // Icon in the last pixels on the right: pushed back in.
        assert_eq!(position(Area { x: 1896.0, y: 1040.0, w: 24.0, h: 32.0 }, SCREEN, 336.0, 500.0), (1584.0, 532.0));
        // Icon in the overflow flyout, above the taskbar.
        assert_eq!(position(Area { x: 1600.0, y: 900.0, w: 32.0, h: 32.0 }, SCREEN, 336.0, 500.0), (1448.0, 400.0));
    }

    #[test]
    fn panel_opens_below_a_taskbar_on_top_and_on_a_second_screen() {
        let top = Area { x: 0.0, y: 48.0, w: 1920.0, h: 1032.0 };
        assert_eq!(position(Area { x: 1700.0, y: 8.0, w: 24.0, h: 32.0 }, top, 336.0, 500.0), (1544.0, 48.0));
        let left = Area { x: -1280.0, y: 0.0, w: 1280.0, h: 680.0 };
        assert_eq!(position(Area { x: -40.0, y: 690.0, w: 24.0, h: 24.0 }, left, 336.0, 500.0), (-336.0, 180.0));
        // Taller than the screen: starts at the top instead of going off it.
        assert_eq!(position(Area { x: -40.0, y: 690.0, w: 24.0, h: 24.0 }, left, 336.0, 680.0).1, 0.0);
    }

    #[test]
    fn hover_text_fits_the_windows_limit() {
        let s = TrayState { gateway_running: true, gateway_ready: true, tunnel_running: true, tunnel_error: None, provider: TunnelProvider::Cloudflare,
            oauth_enabled: true, base: String::new(), is_public: false, servers: vec![Server { name: "a".into(), slug: "a".into() }; 120],
            waiting: vec!["ChatGPT".into()], terminal_waiting: false, window_visible: true };
        let text = hover_text(&s);
        assert!(text.contains("đang chạy (120 MCP)") && text.contains("đang kết nối") && text.contains("chờ bạn duyệt"));
        assert!(text.encode_utf16().count() < 128);
    }
}
