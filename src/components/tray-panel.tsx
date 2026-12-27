import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AlertCircle, AppWindow, Check, ChevronRight, Copy, EyeOff, Globe2, LoaderCircle, Play, Power, Server, Settings2, ShieldAlert, Square, TerminalSquare } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Mascot, type MascotMood } from "@/components/mascot";
import { TooltipHost } from "@/components/tooltip-host";

type TrayState = {
  gatewayRunning: boolean; gatewayReady: boolean; tunnelRunning: boolean; tunnelError: string | null;
  provider: "ngrok" | "cloudflare"; oauthEnabled: boolean;
  /** Public address when the tunnel is live, otherwise the address on this computer. */
  base: string; isPublic: boolean;
  servers: { name: string; slug: string }[]; waiting: string[]; terminalWaiting: boolean; windowVisible: boolean;
};
type Busy = "" | "gateway" | "tunnel";

function mascotLine(s: TrayState, busy: Busy): { mood: MascotMood; title: string; text: string } {
  const count = `${s.servers.length} MCP đang bật`;
  if (s.isPublic) return { mood: "cheer", title: "Hầm đã thông!", text: count };
  if (s.tunnelError && s.gatewayReady) return { mood: "worry", title: "Hầm bị tắc", text: s.tunnelError };
  if (s.tunnelRunning) return { mood: "work", title: "Đang đào hầm…", text: "Địa chỉ sẽ hiện khi sẵn sàng" };
  if (s.gatewayReady) return { mood: "happy", title: "Gateway đã chạy", text: count };
  if (s.gatewayRunning || busy === "gateway") return { mood: "work", title: "Đang khởi động…", text: count };
  if (!s.servers.length) return { mood: "happy", title: "Chưa bật MCP", text: "Bật ít nhất một MCP để chạy" };
  return { mood: "sleep", title: "Chũi đang ngủ", text: count };
}

function CopyChip({ name, url }: { name: string; url: string }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try { await navigator.clipboard.writeText(url); setCopied(true); setTimeout(() => setCopied(false), 1400); } catch { /* the bubble still shows the address */ }
  };
  return <button type="button" className={`tray-chip${copied ? " is-copied" : ""}`} title={url} aria-label={`Chép địa chỉ ${name}`} onClick={copy}>
    {copied ? <Check size={13} strokeWidth={3}/> : <Copy size={13}/>}<span>{copied ? "Đã chép" : name}</span>
  </button>;
}

export default function TrayPanel() {
  const [state, setState] = useState<TrayState | null>(null);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState<Busy>("");
  const [error, setError] = useState("");
  const [leaving, setLeaving] = useState(false);
  /** The page keeps the last pointer position while hidden; hover styles wait for a real move. */
  const [pointed, setPointed] = useState(false);
  const sheet = useRef<HTMLDivElement>(null);
  const card = useRef<HTMLElement>(null);

  const read = useCallback(async () => {
    try { setState(await invoke<TrayState>("tray_state")); } catch (e) { setError(String(e)); }
  }, []);
  const go = (action: string, section?: string) => void invoke("tray_action", { action, section: section ?? null }).catch(e => setError(String(e)));

  useEffect(() => {
    let live = true;
    const stops: (() => void)[] = [];
    const on = <T,>(name: string, run: (payload: T) => void) => void listen<T>(name, e => run(e.payload)).then(stop => { if (live) stops.push(stop); else stop(); });
    on<TrayState>("tray-state", setState);
    on("tray-open", () => {
      document.documentElement.classList.toggle("dark", localStorage.getItem("mcp-theme") !== "light");
      setError(""); setLeaving(false); setOpen(true);
      card.current?.focus();
    });
    on("tray-close", () => { setOpen(false); setLeaving(false); setPointed(false); });
    void read();
    return () => { live = false; stops.forEach(stop => stop()); };
  }, [read]);

  // Only follow the state while the panel is on screen.
  useEffect(() => {
    if (!open) return;
    let live = true;
    void (async () => { while (live) { await read(); await new Promise(r => setTimeout(r, 1000)); } })();
    return () => { live = false; };
  }, [open, read]);

  // The window is exactly as tall as its content.
  useLayoutEffect(() => {
    const el = sheet.current;
    if (!el) return;
    const fit = () => void invoke("tray_fit", { height: el.offsetHeight }).catch(() => {});
    const watcher = new ResizeObserver(fit);
    watcher.observe(el);
    return () => watcher.disconnect();
  }, []);

  const run = async (name: Busy, command: string) => {
    if (busy) return;
    setBusy(name); setError("");
    try { await invoke(command); } catch (e) { setError(String(e)); }
    go("sync");
    await read();
    setBusy("");
  };
  const keys = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); if (leaving) setLeaving(false); else go("close"); return; }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const all = [...card.current!.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
    const at = all.indexOf(document.activeElement as HTMLButtonElement);
    all[e.key === "ArrowDown" ? (at + 1) % all.length : (at <= 0 ? all.length : at) - 1]?.focus();
  };

  const running = Boolean(state?.gatewayRunning), ready = Boolean(state?.gatewayReady), tunneling = Boolean(state?.tunnelRunning);
  const line = state ? mascotLine(state, busy) : { mood: "happy" as const, title: "MCP Tunnel Manager", text: "Đang đọc trạng thái…" };
  const waiting = state?.waiting.length ? `${state.waiting[0]} đang chờ bạn cho phép` : state?.terminalWaiting ? "Có lệnh Terminal chờ bạn duyệt" : "";
  const spin = <LoaderCircle className="spin" size={14}/>;

  return <div className="tray-sheet" ref={sheet}>
    <section className={`tray-card${open ? " is-open" : ""}${pointed ? " is-pointed" : ""}`} ref={card} tabIndex={-1} aria-label="MCP Tunnel Manager" onKeyDown={keys} onPointerMove={() => setPointed(true)}>
      <header className="tray-head">
        <Mascot mood={line.mood} lit={running} size={74}/>
        <div aria-live="polite"><b>{line.title}</b><span title={line.text}>{line.text}</span></div>
      </header>

      {waiting && <button type="button" className="tray-alert" onClick={() => go("open")}><ShieldAlert size={16}/><span>{waiting}</span><ChevronRight size={15}/></button>}

      <div className="tray-rows">
        <div className="tray-row"><span className={`lamp ${ready ? "on" : running ? "wait" : ""}`}/><b>Gateway</b><small>{ready ? "Đang chạy" : running ? "Khởi động…" : "Đã dừng"}</small>
          {running
            ? <Button variant="secondary" className="btn btn-sm btn-danger-soft" disabled={Boolean(busy)} title={tunneling ? "Dừng Gateway và đóng Tunnel" : undefined} aria-label="Dừng Gateway" onClick={() => void run("gateway", "stop_gateway")}>{busy === "gateway" ? spin : <Square size={13}/>} Dừng</Button>
            : <Button className="btn btn-sm btn-primary" disabled={!state || Boolean(busy)} aria-label="Chạy Gateway" onClick={() => void run("gateway", "start_gateway")}>{busy === "gateway" ? spin : <Play size={13}/>} Chạy</Button>}
        </div>
        <div className="tray-row"><span className={`lamp ${state?.isPublic ? "on" : tunneling ? "wait" : ""}`}/><b>Tunnel</b><small>{state?.isPublic ? "Đang mở" : tunneling ? "Kết nối…" : ready ? "Đã đóng" : "Cần Gateway chạy"}</small>
          {tunneling
            ? <Button variant="secondary" className="btn btn-sm btn-danger-soft" disabled={Boolean(busy)} aria-label="Dừng Tunnel" onClick={() => void run("tunnel", "stop_tunnel")}>{busy === "tunnel" ? spin : <Square size={13}/>} Dừng</Button>
            : <Button variant="secondary" className="btn btn-sm btn-secondary" disabled={!ready || Boolean(busy)} aria-label="Mở Tunnel" title={ready ? "Mở cửa sổ chính để bạn xác nhận" : "Chạy Gateway trước"} onClick={() => go("open-tunnel")}><Globe2 size={13}/> Mở</Button>}
        </div>
        <button type="button" className="tray-row tray-link" title="Mở cài đặt bảo mật Tunnel" onClick={() => go("open", "tunnel-settings")}><span className={`lamp ${!state ? "" : state.oauthEnabled ? "on" : "bad"}`}/><b>OAuth</b><small className={state && !state.oauthEnabled ? "is-bad" : ""}>{!state ? "…" : state.oauthEnabled ? "Đang bật" : "Đang tắt"}</small><ChevronRight size={16}/></button>
      </div>

      {error && <p className="tray-error" role="alert"><AlertCircle size={15}/><span>{error}</span></p>}

      {ready && state!.servers.length > 0 && <div className="tray-copy"><small>{state!.isPublic ? "Chép địa chỉ cho AI trên Internet" : "Chép địa chỉ dùng trên máy này"}</small>
        <div>{state!.servers.map(s => <CopyChip key={s.slug} name={s.name} url={`${state!.base}/${s.slug}/mcp`}/>)}</div></div>}

      <nav className="tray-nav" aria-label="Mở nhanh">
        <button type="button" onClick={() => go("open")}><AppWindow size={19}/>Mở app</button>
        <button type="button" onClick={() => go("open", "servers")}><Server size={19}/>MCP</button>
        <button type="button" onClick={() => go("open", "logs")}><TerminalSquare size={19}/>Nhật ký</button>
        <button type="button" onClick={() => go("open", "settings")}><Settings2 size={19}/>Cài đặt</button>
      </nav>

      <footer className={`tray-foot${leaving ? " is-asking" : ""}`}>
        {leaving
          ? <><p>Thoát sẽ dừng Gateway{tunneling ? " và Tunnel" : ""}.</p><div><Button autoFocus variant="secondary" className="btn btn-sm btn-secondary" onClick={() => setLeaving(false)}>Ở lại</Button><Button variant="secondary" className="btn btn-sm btn-danger-soft" onClick={() => go("quit")}><Power size={13}/> Thoát</Button></div></>
          : <>{state?.windowVisible && <button type="button" onClick={() => go("hide")}><EyeOff size={16}/>Ẩn cửa sổ</button>}
              <button type="button" className="is-quit" onClick={() => running ? setLeaving(true) : go("quit")}><Power size={16}/>Thoát hoàn toàn</button></>}
      </footer>
    </section>
    <TooltipHost/>
  </div>;
}
