import { useEffect, useRef, useState } from "react";
import appIcon from "./assets/app-icon.png";
import { version } from "../package.json";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";
import { Toaster } from "@/components/ui/sonner";
import { toast as notify } from "sonner";
import { ConfirmDialogHost, confirmAction } from "@/components/app-confirm";
import { TerminalApprovalDialog, useTerminalApproval } from "@/components/terminal-approval-dialog";
import { OAuthConsentDialog, OAuthSecurityCard, AIClientSetupCard, OAuthGrantsCard, type OAuthInfo } from "@/components/oauth";
import { SettingCard, SettingRow } from "@/components/settings";
import { ProductTour, TOUR_STEPS, readTourProgress, saveTourProgress } from "@/components/product-tour";
import { PackageCenter } from "@/components/package-center";
import { NgrokAuthPanel } from "@/components/ngrok-auth";
import { CloudflareCard, TunnelProviderSelect, type CloudflareView, type TunnelProvider } from "@/components/cloudflare";
import { NgrokProfileManager, NgrokProfileSelect, QuotaStatus, useNgrokQuotaMonitor, type NgrokProfile } from "@/components/ngrok-profiles";
import { FolderAccessControl, type FolderAccess } from "@/components/folder-access";
import { Mascot, type MascotMood } from "@/components/mascot";
import { DigHero } from "@/components/dig-hero";
import { Avatar, McpDetail, McpRow } from "@/components/mcp-row";
import { TooltipHost } from "@/components/tooltip-host";
import { Monitor, PlugZap, Store } from "lucide-react";
import { ArgsEditor, QuickFill, MCP_PRESETS, type ImportedMcp } from "@/components/mcp-args";
import {
  Activity, AlertCircle, ArrowRight, BookOpen, Check, CheckCircle2, Copy, Download, ExternalLink,
  FolderOpen, Globe2, LayoutDashboard, LoaderCircle, LockKeyhole, Pencil, Play, Plus, RadioTower, RefreshCw,
  CircleDashed, CircleX, RotateCcw, Save, Server, Settings2, ShieldAlert, ShieldCheck, Square,
  TerminalSquare, TriangleAlert, Wrench, Trash2, Moon, Sun
} from "lucide-react";

type Kind = "stdio" | "http" | "sse";
type Profile = {
  id: string; name: string; slug: string; kind: Kind;
  command: string; args: string[]; url: string; enabled: boolean; managedPackageId?: string; folderAccess?: FolderAccess | null;
};
type Config = { installDir: string; gatewayPort: number; profiles: Profile[]; ngrokDomain: string; ngrokProfileId?: string | null; tunnelProvider?: TunnelProvider; oauthEnabled?: boolean; oauthPort?: number };
type ToolStatus = { id: string; name: string; installed: boolean; version: string; path: string; dir: string; source: "portable" | "system" | ""; detail: string };
type Snapshot = {
  config: Config; tools: ToolStatus[]; gatewayRunning: boolean; gatewayReady: boolean; tunnelRunning: boolean;
  localBase: string; publicBase: string | null; oauth?: OAuthInfo; ngrokError?: string | null;
  ngrokProfiles?: NgrokProfile[]; ngrokProfilesError?: string | null; cloudflare?: CloudflareView;
};
type ProbeResult = { ok: boolean; connected: boolean; enabled: boolean; disabled: boolean; via: string; server: string; tools: string[]; warnings: string[]; error: string | null; elapsedMs: number };
type Probe = { state: "checking" } | ({ state: "done" } & ProbeResult);
type SettingsTab = "tunnel" | "ai" | "general";
type Section = "dashboard" | "servers" | "environment" | "logs" | "settings" | "packages";
type TrayRequest = { section: string | null; openTunnel: boolean };
type LogLine = { source: string; line: string; time: string };
const blank = (): Profile => ({ id: "", name: "", slug: "", kind: "stdio", command: "", args: [], url: "", enabled: true });

function probePassed(probe?: Probe) { return probe?.state === "done" && probe.connected && probe.tools.length > 0; }
function probeLevel(probe: Probe & { state: "done" }) { return !probe.connected ? "error" : probe.warnings.length || !probe.tools.length ? "warn" : "ok"; }
function ProbePill({ probe }: { probe?: Probe }) {
  if (!probe) return <div className="probe-pill idle" title="Chưa kiểm tra kết nối"><CircleDashed size={11}/> Chưa kiểm tra</div>;
  if (probe.state === "checking") return <div className="probe-pill checking"><LoaderCircle size={11} className="spin"/> Đang kiểm tra</div>;
  const level = probeLevel(probe);
  const label = level === "error" ? (probe.ok ? "Chưa kết nối" : "Lỗi") : `${probe.tools.length} tools`;
  return <div className={`probe-pill ${level}`} title={`${probe.server || "MCP"} · ${probe.tools.length} tools${probe.error ? `\n${probe.error}` : ""}${probe.warnings.length ? `\n${probe.warnings.join("\n")}` : ""}`}>
    {level === "ok" ? <Wrench size={11} strokeWidth={2.4}/> : level === "warn" ? <TriangleAlert size={11} strokeWidth={2.4}/> : <CircleX size={11} strokeWidth={2.4}/>}{label}
  </div>;
}
function probeIssue(probe?: Probe) {
  if (!probe || probe.state !== "done" || probeLevel(probe) === "ok") return null;
  return probe.error ?? probe.warnings[probe.warnings.length - 1] ?? null;
}
/** Full result of the last check, shown inside an opened row. */
function ProbeStatus({ probe }: { probe?: Probe }) {
  if (!probe) return <>Chưa kiểm tra kết nối</>;
  if (probe.state === "checking") return <>Đang kiểm tra kết nối…</>;
  const via = probe.via === "gateway" ? "qua Gateway" : `trực tiếp (${probe.via.toUpperCase()})`;
  const title = probe.connected ? `${probe.server} · ${probe.tools.length} tools`
    : probe.ok ? `Chưa kết nối · ${probe.server} báo lỗi` : "Không kết nối được MCP";
  return <div className={`probe probe-${probeLevel(probe)}`}>
    <span>{title} <small>{via}, {(probe.elapsedMs / 1000).toFixed(1)}s</small></span>
    {probe.error && <p>{probe.error}</p>}
    {probe.disabled && <p className="probe-note">Đã tự tắt MCP này. Khắc phục rồi gạt Bật lại để kiểm tra.</p>}
    {probe.warnings.length > 0 && <ul aria-label="Cảnh báo">{probe.warnings.map((w, i) => <li key={i}>{w}</li>)}</ul>}
  </div>;
}
/** What a server may touch, in a few words. */
function accessSummary(p: Profile) {
  if (p.kind !== "stdio") return `Kết nối ${p.kind.toUpperCase()}`;
  const access = p.folderAccess;
  if (!access) return "Không giới hạn thư mục";
  if (!access.roots.length) return "Đã chặn truy cập file";
  return `${access.readOnly ? "Chỉ đọc" : "Đọc và ghi"} ${access.roots.length} thư mục${access.terminalApproval && !access.readOnly ? ", Terminal hỏi trước" : ""}`;
}
function CopyBtn({ value, label = "Sao chép", text }: { value: string; label?: string; text?: string }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try { await navigator.clipboard.writeText(value); setCopied(true); setTimeout(() => setCopied(false), 1200); }
    catch { notify.error("Không sao chép được. Hãy thử lại."); }
  };
  if (text) return <Button type="button" variant="secondary" className="btn btn-secondary btn-sm" title={value} aria-label={label} onClick={copy}>{copied ? <Check size={15}/> : <Copy size={15}/>} {copied ? "Đã chép" : text}</Button>;
  return <Button type="button" variant="ghost" size="icon" className="icon-button" title={label} aria-label={label} onClick={copy}>{copied ? <Check size={15} /> : <Copy size={15}/>}</Button>;
}

export default function App() {
  const [section, setSection] = useState<Section>("dashboard");
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("tunnel");
  const [tourIndex, setTourIndex] = useState<number | null>(null);
  const tourOrigin = useRef<Section>("dashboard");
  const autoTourStarted = useRef(false);
  const goTour = (index: number) => {
    setSection(TOUR_STEPS[index].section);
    if (TOUR_STEPS[index].section === "settings") setSettingsTab(TOUR_STEPS[index].target === "ai-client" ? "ai" : "tunnel");
    setTourIndex(index);
    saveTourProgress("active", index);
  };
  const startTour = () => {
    autoTourStarted.current = true;
    tourOrigin.current = section;
    goTour(0);
  };
  const closeTour = (completed: boolean) => {
    saveTourProgress(completed ? "completed" : "skipped", tourIndex ?? 0);
    setTourIndex(null);
    setSection(tourOrigin.current);
  };
  const [theme, setTheme] = useState<"dark" | "light">(() => window.localStorage.getItem("mcp-theme") === "light" ? "light" : "dark");
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [busy, setBusy] = useState("");
  const [toast, setToast] = useState("");
  const [logs, setLogs] = useState<LogLine[]>([]);
  const [logFilter, setLogFilter] = useState("all");
  const visibleLogs = logs.filter(l => logFilter === "all" || (logFilter === "oauth-http" ? ["OAuth", "HTTP"].includes(l.source) : l.source === logFilter));
  const [editing, setEditing] = useState<Profile | null>(null);
  const [installDir, setInstallDir] = useState("");
  const [dirDrafts, setDirDrafts] = useState<Record<string, string>>({});
  const [probes, setProbes] = useState<Record<string, Probe>>({});
  const [checkingAll, setCheckingAll] = useState(false);
  const batchInFlight = useRef(false);
  const probesInFlight = useRef(new Set<string>());
  const probeEpoch = useRef(0);
  const [probeRefresh, setProbeRefresh] = useState(0);
  const autoAttempted = useRef(new Set<string>());
  const readyRef = useRef(false);
  const refreshInFlight = useRef<Promise<void> | null>(null);
  const refreshSequence = useRef(0);
  const [port, setPort] = useState("8000");
  const [domain, setDomain] = useState("");
  useEffect(() => {
    document.documentElement.classList.toggle("dark", theme === "dark");
    window.localStorage.setItem("mcp-theme", theme);
  }, [theme]);
  useEffect(() => { if (toast) (/^(Lỗi|Không)/.test(toast) ? notify.error : notify.success)(toast); }, [toast]);
  const logEndRef = useRef<HTMLDivElement>(null);
  const initialRef = useRef(false);

  const refresh = (force = false): Promise<void> => {
    if (!force && refreshInFlight.current) return refreshInFlight.current;
    const sequence = ++refreshSequence.current;
    const task = (async () => {
      try {
        const data = await invoke<Snapshot>("get_snapshot");
        if (sequence !== refreshSequence.current) return;
        setSnap(data);
        if (!initialRef.current) {
          initialRef.current = true;
          setInstallDir(data.config.installDir);
          setPort(String(data.config.gatewayPort));
          setDomain(data.config.ngrokDomain ?? "");
        }
      } catch (error) {
        if (sequence === refreshSequence.current) setToast(`Không đọc được trạng thái: ${String(error)}`);
      } finally {
        if (sequence === refreshSequence.current) refreshInFlight.current = null;
      }
    })();
    refreshInFlight.current = task;
    return task;
  };
  /** What the tray panel asked for; replaced on every render so it always sees the current state. */
  const onTray = useRef<(request: TrayRequest) => void>(() => {});
  const [tunnelAsked, setTunnelAsked] = useState(false);
  useEffect(() => {
    void refresh();
    const interval = setInterval(() => { void refresh(); }, 3500);
    let unlisten: (() => void) | undefined;
    void listen<{ source: string; line: string }>("process-log", event => {
      setLogs(old => [...old, { ...event.payload, time: new Date().toLocaleTimeString("vi-VN") }].slice(-600));
    }).then(fn => { unlisten = fn; });
    let unlistenOauth: (() => void) | undefined;
    void listen("oauth-request", () => { void refresh(); }).then(fn => { unlistenOauth = fn; });
    let unlistenTray: (() => void) | undefined;
    void listen<TrayRequest>("tray-request", event => onTray.current(event.payload)).then(fn => { unlistenTray = fn; });
    return () => { clearInterval(interval); unlisten?.(); unlistenOauth?.(); unlistenTray?.(); };
  }, []);
  useEffect(() => { if (section === "logs" && tourIndex === null) logEndRef.current?.scrollIntoView({ behavior: "smooth" }); }, [logs, logFilter, section, tourIndex]);
  const mainRef = useRef<HTMLElement>(null);
  /** Server whose row should already be open when the MCP Servers page appears; used once. */
  const serverToOpen = useRef<string | null>(null);
  useEffect(() => { mainRef.current?.scrollTo({ top: 0 }); serverToOpen.current = null; }, [section]);
  const showServer = (id: string) => { serverToOpen.current = id; setSection("servers"); };
  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(""), 5500);
    return () => clearTimeout(t);
  }, [toast]);

  const action = async (name: string, fn: () => Promise<unknown>, success: string) => {
    setBusy(name);
    try { await fn(); setToast(success); await refresh(true); return true; }
    catch (error) { setToast(`Lỗi: ${String(error)}`); return false; }
    finally { setBusy(""); }
  };
  const isBusy = Boolean(busy);
  const config = snap?.config;
  const tools = snap?.tools ?? [];
  const installed = (name: string) => tools.some(t => t.name === name && t.installed);
  const running = Boolean(snap?.gatewayRunning);
  const gatewayReady = Boolean(snap?.gatewayReady);
  const tunneling = Boolean(snap?.tunnelRunning);
  const tunnelReady = tunneling && Boolean(snap?.publicBase);
  const provider = config?.tunnelProvider ?? "ngrok";
  const isCloudflare = provider === "cloudflare";
  const providerName = isCloudflare ? "Cloudflare" : "ngrok";
  const cfView = snap?.cloudflare;
  const cfSetup=Boolean(cfView?.setupRunning);
  const configuredHost = isCloudflare ? cfView?.domain : config?.ngrokDomain;
  const tunnelError = isCloudflare ? (cfView?.connectionError || cfView?.error) : snap?.ngrokError;
  const selectProvider = (next:TunnelProvider) => {
    if (tunneling || cfSetup || isBusy || next===provider || !cfView) return;
    void action("tunnel-provider",()=>invoke("set_tunnel_provider",{provider:next}),"Đã chọn "+(next==="cloudflare"?"Cloudflare":"ngrok"));
  };
  const ngrokProfiles = snap?.ngrokProfiles ?? [];
  const activeNgrokId = config?.ngrokProfileId ?? null;
  const activeNgrokProfile = ngrokProfiles.find(p=>p.id===activeNgrokId);
  const quotaMonitor = useNgrokQuotaMonitor(ngrokProfiles,activeNgrokId,tunneling&&!isCloudflare);
  const selectNgrokProfile = (id:string|null) => {
    if (tunneling || isBusy || id===activeNgrokId) return;
    void action("ngrok-profile-select",()=>invoke("ngrok_profile_select",{id}),"Đã chọn cấu hình ngrok cho lần mở Tunnel tiếp theo.");
  };
  useEffect(()=>{setDomain(config?.ngrokDomain??"");},[activeNgrokId,activeNgrokProfile?.revision,provider,cfView?.domain]);
  const gatewayStatus = gatewayReady ? "Đang chạy" : running ? "Khởi động…" : "Đã dừng";
  const tunnelStatus = tunnelReady ? "Đang mở" : tunneling ? "Kết nối…" : "Đã đóng";
  const anyChecking = checkingAll || Object.values(probes).some(p => p.state === "checking");
  const oauthPending = Boolean(snap?.oauth?.pending.length);
  const terminalApproval=useTerminalApproval(Boolean(snap?.gatewayRunning));
  const securityPending=oauthPending||!!terminalApproval.pending;
  useEffect(() => {
    if (!snap || isBusy || anyChecking || editing || oauthPending || autoTourStarted.current) return;
    autoTourStarted.current = true;
    const savedStep = readTourProgress();
    if (savedStep === null) return;
    tourOrigin.current = section;
    goTour(savedStep);
  }, [snap, isBusy, anyChecking, editing, oauthPending, section]);
  useEffect(() => {
    readyRef.current = gatewayReady;
    probeEpoch.current++;
    autoAttempted.current.clear();
    setProbes({});
  }, [running, gatewayReady]);
  const active = config?.profiles.filter(p => p.enabled) ?? [];
  const activeKey = active.map(p => p.id).join("|");
  const remainingChecks = active.filter(p => !probePassed(probes[p.id]));
  const allChecked = active.length > 0 && remainingChecks.length === 0;
  const endpoint = (p: Profile, publicUrl = false) => {
    const base = publicUrl ? snap?.publicBase : snap?.localBase;
    return `${base ?? "https://YOUR-TUNNEL"}/${p.slug}/mcp`;
  };
  const testProfile = async (id: string, requireGateway = false) => {
    if (probesInFlight.current.has(id)) return null;
    const epoch = probeEpoch.current;
    probesInFlight.current.add(id);
    setProbes(old => ({ ...old, [id]: { state: "checking" } }));
    try {
      const result = await invoke<ProbeResult>("test_profile", { id, requireGateway });
      if (epoch === probeEpoch.current) setProbes(old => ({ ...old, [id]: { state: "done", ...result } }));
      return epoch === probeEpoch.current ? result : null;
    } catch (error) {
      const result: ProbeResult = { ok: false, connected: false, enabled: false, disabled: false, via: "-", server: "", tools: [], warnings: [], error: String(error), elapsedMs: 0 };
      if (epoch === probeEpoch.current) setProbes(old => ({ ...old, [id]: { state: "done", ...result } }));
      return epoch === probeEpoch.current ? result : null;
    } finally { probesInFlight.current.delete(id); if (epoch !== probeEpoch.current) setProbeRefresh(n => n + 1); }
  };
  const testAndNotify = async (p: Pick<Profile, "id" | "name">) => {
    if (batchInFlight.current || probesInFlight.current.size || probePassed(probes[p.id])) return;
    const viaGateway = gatewayReady && active.some(x => x.id === p.id);
    if (viaGateway) autoAttempted.current.add(p.id);
    const r = await testProfile(p.id, viaGateway);
    if (!r) return;
    setToast(r.connected
      ? `${p.name}: ${r.tools.length} tools${r.warnings.length ? " · Có cảnh báo" : " · Kết nối OK"}`
      : `${p.name}: không kết nối được — ${r.error ?? "Xem nhật ký"}`);
  };
  /** Switching on always goes through the backend test; it stays off unless connected. */
  const enableProfile = async (p: Pick<Profile, "id" | "name">) => {
    setBusy("toggle-" + p.id);
    setProbes(old => ({ ...old, [p.id]: { state: "checking" } }));
    try {
      const r = await invoke<ProbeResult>("enable_profile", { id: p.id });
      setProbes(old => ({ ...old, [p.id]: { state: "done", ...r } }));
      setToast(r.connected ? `Đã bật ${p.name} · ${r.tools.length} tools` : `Không bật ${p.name}: chưa kết nối được — ${r.error}`);
    } catch (error) {
      setProbes(old => { const next = { ...old }; delete next[p.id]; return next; });
      setToast(`Lỗi: ${String(error)}`);
    } finally { setBusy(""); await refresh(true); }
  };
  const testEnabled = async (automatic = false) => {
    if (batchInFlight.current || probesInFlight.current.size || isBusy || !active.length || (running && !gatewayReady) || (automatic && !gatewayReady)) return;
    const candidates = automatic ? active.filter(p => !autoAttempted.current.has(p.id)) : remainingChecks;
    if (!candidates.length) return;
    const epoch = probeEpoch.current;
    const viaGateway = gatewayReady;
    batchInFlight.current = true;
    setCheckingAll(true);
    let passed = 0, warned = 0, checked = 0;
    try {
      for (const p of candidates) {
        if (epoch !== probeEpoch.current || (viaGateway && !readyRef.current)) break;
        if (viaGateway) autoAttempted.current.add(p.id);
        const r = await testProfile(p.id, viaGateway);
        if (!r) continue;
        checked++;
        if (r.connected && r.tools.length > 0) { passed++; if (r.warnings.length) warned++; }
      }
      if (!automatic && epoch === probeEpoch.current) setToast(`Kiểm tra ${checked} MCP: ${passed} kết nối OK, ${checked - passed} cần kiểm tra lại${warned ? `, ${warned} có cảnh báo` : ""}`);
    } finally {
      batchInFlight.current = false;
      setCheckingAll(false);
    }
  };
  // Check once per Gateway-ready session. A failed probe stays manually retryable.
  useEffect(() => {
    if (!gatewayReady || isBusy || anyChecking || editing || oauthPending || !active.length) return;
    if (active.some(p => !autoAttempted.current.has(p.id))) void testEnabled(true);
  }, [gatewayReady, activeKey, isBusy, anyChecking, editing, oauthPending, probeRefresh]);
  const resetEndpointChecks = async () => {
    if (isBusy || anyChecking || probesInFlight.current.size) return;
    autoAttempted.current.clear();
    probeEpoch.current++;
    setProbes(old => { const next = {...old}; for (const p of active) delete next[p.id]; return next; });
    await refresh(true);
    setProbeRefresh(n => n + 1);
  };
  const changeEnabled = (p: Profile) => !p.enabled ? enableProfile(p) : action("toggle-" + p.id,
    () => invoke("save_profile", { profile: { ...p, enabled: !p.enabled } }),
    `Đã ${p.enabled ? "tắt" : "bật"} ${p.name}`)
    .then(ok => { if (ok) setProbes(old => { const next = { ...old }; delete next[p.id]; return next; }); });
  const openEdit = (p?: Profile) => { const copy = p ? { ...p, args: [...p.args] } : blank(); setEditing(copy); autoFilled.current = { name: "", slug: "" }; };
  const slugify = (v: string) => v.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/đ/g, "d").replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "").replace(/-mcp$/, "");
  // Name/slug filled by a preset or import may be replaced by the next one; anything the user typed is kept.
  const autoFilled = useRef({ name: "", slug: "" });
  const fillIdentity = (e: Profile, name: string, slug: string): Pick<Profile, "name" | "slug"> => {
    const keepName = e.name && e.name !== autoFilled.current.name;
    const keepSlug = e.slug && e.slug !== autoFilled.current.slug;
    const next = { name: keepName ? e.name : name, slug: keepSlug ? e.slug : slug };
    autoFilled.current = { name: keepName ? autoFilled.current.name : name, slug: keepSlug ? autoFilled.current.slug : slug };
    return next;
  };
  const titleCase = (v: string) => v.replace(/[-_]+/g, " ").replace(/\b\w/g, c => c.toUpperCase());
  const applyImport = (m: ImportedMcp) => setEditing(e => {
    if (!e) return e;
    const base = m.name ?? m.args?.find(x => !x.startsWith("-")) ?? m.command ?? "";
    return { ...e, kind: m.kind ?? e.kind, command: m.command ?? e.command, args: m.args ?? e.args, url: m.url ?? e.url,
      ...fillIdentity(e, titleCase(slugify(base)), slugify(base)) };
  });
  const applyPreset = (pr: typeof MCP_PRESETS[number]) => setEditing(e => e && ({
    ...e, kind: "stdio", command: pr.command, args: [...pr.args], ...fillIdentity(e, pr.name, pr.slug) }));
  const saveProfile = () => {
    if (!editing) return;
    const payload = { ...editing, command: editing.command.trim(), args: editing.args.map(v => v.trim()).filter(Boolean) };
    let savedId = "";
    void action("save-profile", async () => { savedId = await invoke<string>("save_profile", { profile: payload }); }, "Đã lưu MCP").then(async ok => {
      if (!ok) return;
      setEditing(null);
      autoAttempted.current.delete(savedId);
      setProbes(old => { const next = {...old}; delete next[savedId]; return next; });
      if (!payload.enabled) return;
      const current = await invoke<Snapshot>("get_snapshot");
      const saved = current.config.profiles.find(x => x.id === savedId);
      if (saved && !saved.enabled) await enableProfile(saved);
    });
  };
  const deleteProfile = async (p: Profile) => {
    if (!await confirmAction(`Xóa MCP “${p.name}”?`,{title:"Xóa MCP",confirmLabel:"Xóa",danger:true})) return;
    void action("delete-profile", () => invoke("delete_profile", { id: p.id }), "Đã xóa MCP");
  };
  const openTunnelSettings = () => { setSettingsTab("tunnel"); setSection("settings"); };
  const openLink = (url: string) => { invoke("open_external", { url }).catch(error => setToast(`Lỗi: ${String(error)}`)); };
  const saveDomain = (value: string) => action("domain",
    async () => setDomain(await invoke<string>("set_ngrok_domain", { domain: value })),
    value.trim() ? "Đã lưu domain ngrok cố định" : "Đã bỏ domain cố định, ngrok sẽ tự chọn");
  const currentHost = snap?.publicBase?.replace(/^https:\/\//, "") ?? "";
  const saveSettings = () => action("save-settings", () => invoke("save_settings", { installDir, gatewayPort: Number(port) }), "Đã lưu thiết lập");
  const saveToolDir = (tool: ToolStatus, dir: string) => action("dir-" + tool.id,
    () => invoke("set_tool_dir", { tool: tool.id, dir }),
    dir ? `Đã đổi thư mục ${tool.name}` : `Đã đặt lại thư mục mặc định cho ${tool.name}`)
    .then(() => setDirDrafts(d => { const next = { ...d }; delete next[tool.id]; return next; }));
  const pickToolDir = async (tool: ToolStatus) => {
    const selection = await open({ directory: true, multiple: false, title: `Chọn thư mục cho ${tool.name}` });
    if (typeof selection === "string") setDirDrafts(d => ({ ...d, [tool.id]: selection }));
  };
  const install = (tool: string) => action("install-" + tool, () => invoke("install_tool", { tool }), `Đã cài ${tool}. Xem Logs để kiểm tra.`);
  const installAll = () => action("install-all", async () => {
    for (const tool of ["node", "supergateway", isCloudflare ? "cloudflared" : "ngrok"]) {
      const current = await invoke<Snapshot>("get_snapshot");
      if (!current.tools.some(t => t.id === tool && t.installed)) {
        await invoke("install_tool", { tool });
      }
    }
  }, "Đã kiểm tra và cài các công cụ còn thiếu. Xem Logs để biết chi tiết.");

  const navItems: { id: Section; name: string; icon: React.ComponentType<{size?: number}> }[] = [
    { id: "dashboard", name: "Tổng quan", icon: LayoutDashboard },
    { id: "servers", name: "MCP Servers", icon: Server },
    { id: "packages", name: "Kho MCP", icon: Store },
    { id: "environment", name: "Công cụ", icon: Wrench },
    { id: "logs", name: "Nhật ký", icon: TerminalSquare },
    { id: "settings", name: "Cài đặt", icon: Settings2 },
  ];

  const requiredTools = ["node", "supergateway", isCloudflare ? "cloudflared" : "ngrok"];
  const missingTools = tools.filter(t => requiredTools.includes(t.id) && !t.installed);
  const failing = active.filter(p => { const r = probes[p.id]; return r?.state === "done" && probeLevel(r) === "error"; });
  const tunnelCli = isCloudflare ? "cloudflared" : "ngrok";
  /** Why the tunnel cannot be opened right now; empty when it can. Shown next to the button instead of a silent disabled state. */
  const tunnelBlocker = tunneling ? "" : cfSetup ? "Đang kiểm tra kết nối Cloudflare." : !gatewayReady ? "Chạy Gateway trước."
    : !installed(tunnelCli) ? `Chưa cài ${tunnelCli}.`
    : isCloudflare ? (cfView?.error ? "Cấu hình Cloudflare đang lỗi." : !cfView?.hasToken || !cfView.domain ? "Chưa nhập token hoặc domain Cloudflare." : !config?.oauthEnabled ? "Cloudflare cần bật OAuth." : "")
    : activeNgrokId && !activeNgrokProfile ? "Cấu hình ngrok đã chọn không còn tồn tại." : "";
  const gatewayLocked = isBusy || anyChecking || (!running && (cfSetup || !installed("Supergateway")));
  const toggleGateway = () => void action("gateway", () => invoke(running ? "stop_gateway" : "start_gateway"), running ? "Gateway đã dừng" : "Đã yêu cầu khởi động Gateway");
  const toggleTunnel = async () => {
    if (!tunneling && !await confirmAction(isCloudflare
      ? "Tôi xác nhận Tunnel Cloudflare chỉ route đến OAuth Proxy, không trỏ Gateway trực tiếp; đã kiểm tra quyền MCP."
      : "Endpoint public có thể cho phép AI từ Internet thao tác với công cụ MCP trên máy. Tôi đã kiểm tra quyền truy cập và chỉ mở cho MCP đáng tin cậy.",
      { title: "Mở Tunnel ra Internet?", confirmLabel: "Tôi hiểu, mở Tunnel" })) return;
    void action("tunnel", () => invoke(tunneling ? "stop_tunnel" : "start_tunnel", tunneling ? {} : { consent: true }), tunneling ? "Tunnel đã dừng" : "Đang kết nối " + providerName);
  };
  const openSettings = (tab: SettingsTab) => { setSettingsTab(tab); setSection("settings"); };
  onTray.current = ({ section: page, openTunnel }) => {
    if (tourIndex === null) {
      if (page === "tunnel-settings") openSettings("tunnel");
      else if (navItems.some(item => item.id === page)) setSection(page as Section);
    }
    // The tray may have just started the Gateway, so read the state again before asking about the tunnel.
    void refresh(true).then(() => { if (openTunnel) setTunnelAsked(true); });
  };
  // Still behind the same confirmation as the button here; when it cannot open, the dashboard already says why.
  useEffect(() => {
    if (!tunnelAsked) return;
    setTunnelAsked(false);
    if (!tunneling && !tunnelBlocker && !isBusy && tourIndex === null) void toggleTunnel();
  }, [tunnelAsked]);
  const stopToEdit = running && <div className="lock-note"><LockKeyhole size={17}/><span>{tunneling ? "Gateway và Tunnel" : "Gateway"} đang chạy nên phần chỉnh sửa tạm khóa.</span><Button variant="secondary" className="btn btn-danger-soft btn-sm" disabled={gatewayLocked} onClick={toggleGateway}><Square size={14}/> Dừng để chỉnh sửa</Button></div>;

  // One guide drives the mascot everywhere: what is happening and the single next step.
  type Guide = { mood: MascotMood; short: string; title: string; text: string; action?: React.ReactNode };
  const step = (label: string, icon: React.ReactNode, run: () => void, disabled = false) =>
    <Button className="btn btn-primary btn-lg" disabled={disabled} onClick={run}>{icon} {label}</Button>;
  const guide: Guide = tunnelReady
      ? { mood: "cheer", short: "Hầm đã thông!", title: "Đường hầm đã thông!", text: failing.length ? `AI dùng được ${active.length - failing.length}/${active.length} MCP. Có ${failing.length} MCP đang lỗi, xem ở danh sách bên dưới.` : `AI có thể dùng ${active.length} MCP của bạn. Sao chép địa chỉ bên dưới để kết nối.`,
          action: step("Xem cách kết nối AI", <PlugZap size={18}/>, () => openSettings("ai")) }
    : tunnelError && (tunneling || gatewayReady)
      ? { mood: "worry", short: "Hầm bị tắc", title: "Ôi, đường hầm bị tắc", text: tunnelError, action: step("Kiểm tra cấu hình", <Settings2 size={18}/>, openTunnelSettings) }
    : tunneling
      ? { mood: "work", short: "Đang đào hầm…", title: "Chũi đang đào hầm…", text: `${providerName} đang kết nối. Địa chỉ HTTPS sẽ tự hiện khi sẵn sàng.` }
    : gatewayReady
      ? { mood: "happy", short: "Gateway đã chạy", title: "Gateway đã chạy!", text: tunnelBlocker || "MCP đang dùng được trên máy này. Mở Tunnel nếu muốn AI trên Internet dùng được.",
          action: !installed(tunnelCli) ? step("Cài công cụ", <Download size={18}/>, () => setSection("environment")) : tunnelBlocker ? step("Thiết lập Tunnel", <Settings2 size={18}/>, openTunnelSettings) : step("Mở Tunnel", busy === "tunnel" ? <LoaderCircle className="spin" size={18}/> : <Globe2 size={18}/>, () => void toggleTunnel(), isBusy) }
    : running
      ? { mood: "work", short: "Đang khởi động…", title: "Chũi đang đào tới Gateway…", text: "Gateway đang khởi động, chờ một chút nhé." }
    : cfSetup
      ? { mood: "work", short: "Đang thiết lập", title: "Đang kiểm tra Cloudflare…", text: cfView?.setupStatus === "connected" ? "Cloudflare Edge đã kết nối. Hãy thêm route rồi dừng thiết lập." : "Đang kiểm tra connector Cloudflare.", action: step("Mở thiết lập", <Settings2 size={18}/>, openTunnelSettings) }
    : missingTools.length
      ? { mood: "worry", short: "Thiếu công cụ", title: `Chũi còn thiếu ${missingTools.length} công cụ`, text: `Cần ${missingTools.map(t => t.name).join(", ")} để đào hầm. Ứng dụng cài giúp bạn được.`, action: step("Cài công cụ", <Download size={18}/>, () => setSection("environment")) }
    : !active.length
      ? { mood: "happy", short: "Chưa bật MCP", title: "Chưa có MCP nào được bật", text: config?.profiles.length ? "Bật ít nhất một MCP để Chũi có việc làm." : "Thêm MCP đầu tiên để bắt đầu.", action: step(config?.profiles.length ? "Chọn MCP để bật" : "Thêm MCP", <Server size={18}/>, () => setSection("servers")) }
      : { mood: "sleep", short: "Chũi đang ngủ", title: "Chũi đang ngủ", text: `Mọi thứ đã sẵn sàng. Chạy Gateway để đánh thức Chũi và mở ${active.length} MCP.`,
          action: step("Chạy Gateway", busy === "gateway" ? <LoaderCircle className="spin" size={18}/> : <Play size={18}/>, toggleGateway, gatewayLocked) };
  const lampState = (on: boolean, wait: boolean) => `lamp ${on ? "on" : wait ? "wait" : ""}`;
  const routeState = (on: boolean, wait = false) => on ? "on" : wait ? "wait" : "";
  const oauthOn = Boolean(snap?.oauth?.enabled);
  // How far the route to the Internet is really connected: Gateway, then OAuth, then a public address.
  const openingGateway = !gatewayReady && (running || busy === "gateway");
  const openingTunnel = gatewayReady && !tunnelReady && (tunneling ? !tunnelError : busy === "tunnel");
  const tunnelBlocked = gatewayReady && !tunnelReady && !openingTunnel && Boolean(tunnelError);
  const digging = openingGateway || openingTunnel;
  const oauthPassed = (tunneling || tunnelBlocked) && (!oauthOn || Boolean(snap?.oauth?.proxyRunning));
  const reached = !gatewayReady ? 0 : tunnelReady ? 3 : oauthPassed ? 2 : 1;
  // Follow the start-up closely so Chũi is not late. Each read starts several programs, so only for a short while.
  useEffect(() => {
    if (!digging) return;
    let live = true;
    const until = Date.now() + 30000;
    void (async () => { while (live && Date.now() < until) { await new Promise(r => setTimeout(r, 1000)); if (live) await refresh(); } })();
    return () => { live = false; };
  }, [digging]);
  const pageHasMascot = section === "dashboard" || (section === "servers" && config?.profiles.length === 0) || (section === "logs" && !visibleLogs.length);

  return <div className="app-shell">
    <aside className="sidebar">
      <div className="brand">
        <img className="brand-icon" src={appIcon} alt="" />
        <div className="brand-text"><b>MCP Tunnel</b><span>Manager {version}</span></div>
      </div>
      <nav className="sidebar-nav" aria-label="Trang">{navItems.map(item => {
        const selected = section === item.id;
        const badge = item.id === "servers" ? (config?.profiles.length ?? 0) : item.id === "environment" ? missingTools.length : 0;
        return <button key={item.id} type="button" aria-current={selected ? "page" : undefined} className={`nav-item ${selected ? "selected" : ""}`} onClick={() => setSection(item.id)}>
          <span className="nav-icon"><item.icon size={19}/></span>
          <span className="nav-text">{item.name}</span>
          {badge > 0 && <span className={`nav-badge ${item.id === "environment" ? "warn" : ""}`} title={item.id === "environment" ? `Thiếu ${badge} công cụ` : `${badge} MCP`}>{badge}</span>}
        </button>;
      })}</nav>
      <div className="sidebar-spacer"/>
      <section className="buddy" aria-label="Trạng thái hệ thống">
        <div className={`buddy-reveal${pageHasMascot ? "" : " is-in"}`} inert={pageHasMascot}><div><div className="buddy-face"><Mascot mood={guide.mood} lit={running} size={62}/><b>{guide.short}</b></div></div></div>
        <div className="buddy-stat"><span className={lampState(gatewayReady, running)}/><span>Gateway</span><strong>{gatewayStatus}</strong></div>
        <div className="buddy-stat"><span className={lampState(tunnelReady, tunneling)}/><span>{providerName}</span><strong>{tunnelStatus}</strong></div>
        <button type="button" className={`buddy-stat buddy-link${snap && !oauthOn ? " is-bad" : ""}`} title="Mở cài đặt bảo mật Tunnel" onClick={() => openSettings("tunnel")}><span className={`lamp${!snap ? "" : oauthOn ? " on" : " bad"}`}/><span>OAuth</span><strong>{!snap ? "…" : oauthOn ? "Đang bật" : "Đang tắt"}</strong></button>
        <div className={`buddy-reveal${section === "dashboard" ? "" : " is-in"}`} inert={section === "dashboard"}><div><Button variant="secondary" className={`btn btn-sm ${running ? "btn-danger-soft" : "btn-primary"}`} disabled={gatewayLocked} onClick={toggleGateway}>{busy === "gateway" ? <LoaderCircle className="spin" size={14}/> : running ? <Square size={14}/> : <Play size={14}/>} {running ? tunneling ? "Dừng tất cả" : "Dừng Gateway" : "Chạy Gateway"}</Button></div></div>
      </section>
      <div className="sidebar-tools">
        <Button type="button" variant="ghost" size="icon" className="icon-button" title="Hướng dẫn sử dụng" aria-label="Mở hướng dẫn sử dụng" disabled={!snap || isBusy || anyChecking || oauthPending || !!editing} onClick={startTour}><BookOpen size={18}/></Button>
        <Button type="button" variant="ghost" size="icon" className="icon-button" aria-label={theme === "dark" ? "Bật chế độ sáng" : "Bật chế độ tối"} title={theme === "dark" ? "Chế độ sáng" : "Chế độ tối"} onClick={() => setTheme(theme === "dark" ? "light" : "dark")}>{theme === "dark" ? <Sun size={18}/> : <Moon size={18}/>}</Button>
        <Button variant="ghost" size="icon" className="icon-button" title="Làm mới trạng thái" aria-label="Làm mới trạng thái" onClick={() => void refresh()}><RefreshCw size={18}/></Button>
      </div>
    </aside>

    <main className="main" ref={mainRef}>
      <div className="page">
        <PackageCenter active={section === "packages"} busy={busy} action={action} profiles={config?.profiles ?? []} probes={probes} running={running} checking={anyChecking} onServers={()=>setSection("servers")} onEnvironment={()=>setSection("environment")} onLogs={()=>setSection("logs")} onManual={p=>{if(running||isBusy)return;setSection("servers");openEdit(p);}} onCheck={p=>void testAndNotify(p)} onInvalidate={id=>{autoAttempted.current.delete(id);setProbes(old=>{const next={...old};delete next[id];return next;});}}/>
        {section === "dashboard" && <>
          <DigHero ready={Boolean(snap)} mood={guide.mood} lit={running} reached={reached} digging={digging} blocked={tunnelBlocked} stations={[
            { icon: <Server size={17}/>, name: `${active.length} MCP`, note: "đang bật", state: routeState(active.length > 0) },
            { icon: <RadioTower size={17}/>, name: "Gateway", note: `cổng ${config?.gatewayPort ?? 8000}`, state: routeState(gatewayReady, running) },
            { icon: oauthOn ? <LockKeyhole size={17}/> : <ShieldAlert size={17}/>, name: "OAuth", note: oauthOn ? "có khóa bảo vệ" : "không khóa", state: oauthOn ? routeState(reached > 1, tunneling) : "bad" },
            { icon: <Globe2 size={17}/>, name: "Internet", note: currentHost || configuredHost || `qua ${providerName}`, state: routeState(tunnelReady, tunneling), title: currentHost || configuredHost || undefined },
          ]}>
            <h1>{guide.title}</h1>
            <p>{guide.text}</p>
            {guide.action && <div className="hero-actions">{guide.action}</div>}
          </DigHero>
          <div className="dash-grid">
            <section className="panel">
              <div className="step" data-tour="gateway">
                <span className={`step-num ${gatewayReady ? "on" : ""}`}>{gatewayReady ? <Check size={17} strokeWidth={3}/> : 1}</span>
                <div className="step-title"><b>Gateway</b><span>Gom các MCP vào một cổng</span></div>
                <Button variant="secondary" className={`btn ${running ? "btn-danger-soft" : "btn-secondary"}`} disabled={gatewayLocked} onClick={toggleGateway}>{busy === "gateway" ? <LoaderCircle className="spin" size={16}/> : running ? <Square size={16}/> : <Play size={16}/>} {running ? "Dừng" : "Chạy"}</Button>
              </div>
              <div className="step" data-tour="tunnel">
                <span className={`step-num ${tunnelReady ? "on" : ""}`}>{tunnelReady ? <Check size={17} strokeWidth={3}/> : 2}</span>
                <div className="step-title"><b>Tunnel</b><span>{tunneling ? `Đang dùng ${providerName}${activeNgrokProfile && !isCloudflare ? ` · ${activeNgrokProfile.name}` : ""}` : gatewayReady ? "Cho AI trên Internet dùng MCP của bạn" : "Mở được sau khi Gateway chạy"}</span></div>
                <Button variant="secondary" className={`btn ${tunneling ? "btn-danger-soft" : "btn-secondary"}`} disabled={isBusy || Boolean(tunnelBlocker)} onClick={() => void toggleTunnel()}>{busy === "tunnel" ? <LoaderCircle className="spin" size={16}/> : tunneling ? <Square size={16}/> : <Globe2 size={16}/>} {tunneling ? "Dừng" : "Mở"}</Button>
                <div className="step-more">
                  {!tunneling && <TunnelProviderSelect value={provider} onChange={selectProvider} disabled={isBusy||cfSetup||!cfView}/>}
                  {!isCloudflare && !tunneling && <NgrokProfileSelect profiles={ngrokProfiles} activeId={activeNgrokId} tunneling={tunneling} busy={isBusy} select={selectNgrokProfile} error={snap?.ngrokProfilesError}/>}
                  {!isCloudflare && activeNgrokProfile && <div className="step-line"><QuotaStatus profile={activeNgrokProfile} monitor={quotaMonitor} compact/><Button variant="link" className="text-button" onClick={()=>void quotaMonitor.check(activeNgrokProfile)} disabled={!activeNgrokProfile.hasAccessToken||quotaMonitor.entry(activeNgrokProfile)?.pending}><Activity size={14}/> Kiểm tra quota</Button></div>}
                  {tunnelBlocker && gatewayReady && <div className="step-line bad"><span><AlertCircle size={15}/> {tunnelBlocker}</span></div>}
                  {tunnelError && !tunneling && !gatewayReady && <div className="pkg-alert error"><AlertCircle size={16}/><span>{tunnelError}</span></div>}
                  {isCloudflare && tunneling && <div className="step-line"><span>{cfView?.healthChecking ? "Đang kiểm tra HTTPS / OAuth…" : cfView?.healthStatus === "healthy" ? "Tự kiểm tra 60 giây/lần" : "Đang xác minh, 5 giây/lần"}</span><Button variant="link" className="text-button" disabled={isBusy||!!cfView?.healthChecking||cfView?.healthStatus==="stopped"} onClick={()=>void action("cloudflare-health",()=>invoke("check_cloudflare_health"),"Đã yêu cầu kiểm tra HTTPS / OAuth.")}>{cfView?.healthChecking?<LoaderCircle size={14} className="spin"/>:<ShieldCheck size={14}/>} Kiểm tra ngay</Button></div>}
                  {!isCloudflare && !activeNgrokId && tunneling && currentHost && currentHost !== config?.ngrokDomain && <div className="step-line"><span>Domain này do ngrok tự chọn</span><Button variant="link" className="text-button" disabled={isBusy} title="Tunnel phải dừng mới lưu được; bấm sẽ điền sẵn vào Cài đặt" onClick={() => { setDomain(currentHost); openSettings("tunnel"); }}><Pencil size={13}/> Ghim làm cố định</Button></div>}
                  <div className={`step-line ${oauthOn ? "good" : "bad"}`} title={oauthOn ? "Lần kết nối đầu, ứng dụng AI sẽ chờ bạn bấm Cho phép trong ứng dụng này (kèm mã 4 số)." : undefined}><span>{oauthOn ? <ShieldCheck size={15}/> : <ShieldAlert size={15}/>} {oauthOn ? "AI phải được bạn cho phép mới vào được" : "Không khóa: ai có URL đều gọi được MCP"}</span><Button variant="link" className="text-button" onClick={openTunnelSettings}>Cài đặt</Button></div>
                </div>
              </div>
            </section>
            <section className="panel endpoint-panel">
              <div className="panel-head" data-tour="endpoints">
                <h2>Địa chỉ MCP {active.length > 0 && <span className="count-pill">{active.length}</span>}</h2>
                <div className="endpoint-actions">
                  {!allChecked && active.length > 0 && <Button variant="secondary" className="btn btn-secondary btn-test" disabled={isBusy || anyChecking || (running && !gatewayReady)} onClick={() => void testEnabled()}>{checkingAll ? <LoaderCircle size={14} className="spin"/> : <Activity size={14}/>} {checkingAll ? "Đang kiểm tra" : remainingChecks.length < active.length ? "Kiểm tra còn lại" : "Kiểm tra tất cả"}</Button>}
                  <Button variant="ghost" size="icon" className="icon-button" title="Kiểm tra lại từ đầu" aria-label="Làm mới kết quả kiểm tra MCP" disabled={isBusy || anyChecking || !active.length} onClick={() => void resetEndpointChecks()}><RefreshCw size={16}/></Button>
                </div>
              </div>
              {active.length === 0
                ? <div className="empty mini"><Server size={34}/><p>Chưa có MCP nào được bật</p><Button variant="secondary" className="btn btn-secondary" onClick={() => setSection("servers")}>Mở danh sách MCP <ArrowRight size={15}/></Button></div>
                : <>
                  <div className={`base-url ${tunnelReady ? "public" : ""}`}>{tunnelReady ? <Globe2 size={15}/> : <Monitor size={15}/>}<code title={tunnelReady ? snap?.publicBase ?? "" : snap?.localBase}>{(tunnelReady ? snap?.publicBase : snap?.localBase) ?? ""}</code></div>
                  <div className="endpoint-list">{active.map(p => {
                    const url = endpoint(p, tunnelReady);
                    const probe = probes[p.id];
                    const passed = probePassed(probe);
                    const issue = passed ? null : probeIssue(probe);
                    const warnings = passed && probe?.state === "done" ? probe.warnings : [];
                    return <div className="endpoint" key={p.id}>
                      <Avatar name={p.name}/>
                      <div className="endpoint-info"><div className="endpoint-name"><b title={p.name}>{p.name}</b><ProbePill probe={probe}/></div><div className="endpoint-path"><code title={url}>/{p.slug}/mcp</code>{warnings.length > 0 && <button type="button" title={warnings.join("\n")} aria-label={`${warnings.length} cảnh báo của ${p.name}, xem chi tiết`} onClick={() => showServer(p.id)}>{warnings.length} cảnh báo</button>}</div></div>
                      <div className="endpoint-actions">
                        {!passed && <Button variant="ghost" size="icon" className="icon-button" disabled={isBusy || anyChecking || (running && !gatewayReady)} title={running ? "Kiểm tra qua Gateway" : "Kiểm tra trực tiếp"} aria-label={`Kiểm tra ${p.name}`} onClick={() => void testAndNotify(p)}>{probe?.state === "checking" ? <LoaderCircle size={16} className="spin"/> : <Activity size={16}/>}</Button>}
                        <CopyBtn value={url} label={`Sao chép địa chỉ ${p.name}`} text="Sao chép"/>
                      </div>
                      {issue && <p className={`endpoint-issue ${probe?.state === "done" ? probeLevel(probe) : ""}`}>{issue}</p>}
                    </div>;
                  })}</div>
                </>}
            </section>
          </div>
          <section className="panel log-peek"><TerminalSquare size={19}/><div>{logs.length ? logs.slice(-2).map((l,i) => <p key={i}><b>{l.source}</b><code>{l.line}</code></p>) : <p>Chưa có hoạt động nào.</p>}</div><Button variant="link" className="text-button" onClick={() => setSection("logs")}>Xem nhật ký <ArrowRight size={14}/></Button></section>
        </>}

        {section === "servers" && <><div className="page-heading"><div><h1>MCP Servers</h1><p>{config?.profiles.length ? `Đang bật ${active.length}/${config.profiles.length}. Chỉ MCP đang bật mới đi qua Gateway.` : "Bật những MCP bạn muốn đưa qua Gateway."}</p></div><div className="actions" data-tour="add-mcp"><Button variant="secondary" className="btn btn-secondary" disabled={isBusy} onClick={()=>setSection("packages")}><Store size={16}/> Tìm trong Kho</Button><Button className="btn btn-primary" disabled={running||isBusy} onClick={() => openEdit()}><Plus size={17}/> Thêm MCP</Button></div></div>
          {stopToEdit}
          {config && config.profiles.length > 0 && <div className="mcp-list">
            {config.profiles.map(p => {
              const probe = probes[p.id];
              const done = probe?.state === "done" ? probe : undefined;
              const passed = probePassed(probe);
              const issue = done && !passed ? (probeIssue(probe) ?? "Đã kết nối nhưng MCP không có tool nào.") : null;
              const invalidate = (id: string) => { autoAttempted.current.delete(id); setProbes(old => { const next = {...old}; delete next[id]; return next; }); };
              const roots = p.folderAccess?.roots ?? [];
              return <McpRow key={p.id} name={p.name} off={!p.enabled} defaultOpen={serverToOpen.current === p.id}
                meta={<><code>/{p.slug}/mcp</code><span className={p.folderAccess ? "is-scoped" : ""}>{p.folderAccess && <ShieldCheck size={14}/>}{accessSummary(p)}</span>{passed && done!.warnings.length > 0 && <span className="is-warn">{done!.warnings.length} cảnh báo</span>}</>}
                issue={issue && (done!.disabled ? `Đã tự tắt. ${issue}` : issue)}
                side={<>
                  {probe?.state === "checking" ? <span className="mcp-status"><LoaderCircle size={15} className="spin"/> Đang kiểm tra</span>
                    : passed ? <span className={`mcp-status ${probeLevel(done!)}`}><CheckCircle2 size={15}/> {done!.tools.length} tools</span>
                    : <Button variant="secondary" className="btn btn-secondary btn-sm" aria-label={`Kiểm tra ${p.name}`} title={running && p.enabled ? "Kiểm tra qua Gateway" : "Chạy thử MCP và kiểm tra kết nối"} disabled={isBusy || anyChecking || (running && p.enabled && !gatewayReady)} onClick={() => void testAndNotify(p)}>{done ? "Thử lại" : "Kiểm tra"}</Button>}
                  <Switch checked={p.enabled} disabled={running || isBusy || anyChecking} onCheckedChange={() => void changeEnabled(p)} aria-label={`Bật ${p.name}`} title={p.enabled ? "Đang bật" : "Đang tắt"}/>
                </>}>
                <McpDetail label={p.kind === "stdio" ? "Lệnh chạy" : "Địa chỉ gốc"}><code>{p.kind === "stdio" ? [p.command, ...p.args].join(" ") : p.url}</code></McpDetail>
                {p.kind === "stdio" && <McpDetail label="Thư mục" action={<FolderAccessControl profile={p} running={running||tunneling} locked={isBusy||anyChecking} action={action} onInvalidate={invalidate}/>}>
                  {p.folderAccess ? accessSummary(p) : "Chưa giới hạn, theo quyền của MCP gốc"}{roots.map(root => <code key={root}>{root}</code>)}
                </McpDetail>}
                <McpDetail label="Kiểm tra"><ProbeStatus probe={probe}/></McpDetail>
                <div className="mcp-detail-actions">
                  <Button variant="secondary" className="btn btn-secondary btn-sm" aria-label={`Sửa ${p.name}`} disabled={running || isBusy} onClick={() => openEdit(p)}><Pencil size={15}/> Sửa</Button>
                  <Button variant="ghost" className="btn btn-quiet-danger btn-sm" aria-label={`Xóa ${p.name}`} disabled={running || isBusy} onClick={() => deleteProfile(p)}><Trash2 size={15}/> Xóa</Button>
                </div>
              </McpRow>;
            })}
          </div>}
          {config?.profiles.length === 0 && <div className="empty"><Mascot mood="happy" size={150}/><h3>Chưa có MCP nào</h3><p>Tìm MCP có sẵn trong Kho, hoặc tự thêm lệnh của bạn.</p><div className="actions"><Button variant="secondary" className="btn btn-secondary" onClick={() => setSection("packages")}><Store size={16}/> Tìm trong Kho</Button><Button className="btn btn-primary" onClick={() => openEdit()}><Plus size={16}/> Thêm MCP</Button></div></div>}
        </>}

        {section === "environment" && <><div className="page-heading"><div><h1>Công cụ</h1><p>{missingTools.length ? `Còn thiếu ${missingTools.map(t => t.name).join(", ")}.` : "Đã đủ công cụ để chạy."} Không cần quyền Administrator.</p></div><div className="actions"><Button variant="secondary" className="btn btn-secondary" onClick={() => void refresh()}><RefreshCw size={16}/> Kiểm tra lại</Button><Button className="btn btn-primary" data-tour="install" disabled={isBusy || running || tunneling || !missingTools.length} onClick={() => void installAll()}>{busy === "install-all" ? <LoaderCircle size={16} className="spin"/> : missingTools.length ? <Download size={16}/> : <CheckCircle2 size={16}/>} {missingTools.length || !snap ? "Cài tất cả còn thiếu" : "Đã đủ công cụ"}</Button></div></div>
          {stopToEdit}
          <div className="tool-list">{tools.map(t => {
            const draft = dirDrafts[t.id] ?? t.dir;
            const dirty = draft.trim() !== t.dir;
            const locked = isBusy || running || tunneling;
            const needsNode = t.id === "supergateway" && !installed("Node.js");
            const installing = busy === "install-" + t.id;
            const optional = !t.installed && !requiredTools.includes(t.id);
            const purpose: Record<string, string> = { node: "Chạy các MCP viết bằng Node.js, kèm npm", supergateway: "Gom nhiều MCP vào một Gateway", ngrok: "Mở Tunnel qua ngrok", cloudflared: "Mở Tunnel qua Cloudflare" };
            return <section className={`tool ${t.installed ? "ok" : optional ? "optional" : "missing"}`} key={t.id} aria-label={t.name}>
              <div className="tool-main">
                <div className="tool-icon">{t.installed ? <CheckCircle2 size={22}/> : <Download size={22}/>}</div>
                <div className="tool-info">
                  <b>{t.name}{t.source && <span className={`source-tag ${t.source}`}>{t.source === "portable" ? "Portable" : "Hệ thống"}</span>}{optional && <span className="source-tag">Không bắt buộc</span>}</b>
                  <p title={t.installed ? t.path : undefined}>{t.installed ? [t.version, t.detail, t.path].filter(Boolean).join(" · ") : needsNode ? "Cần cài Node.js (kèm npm) trước." : [purpose[t.id], t.detail].filter(Boolean).join(" · ")}</p>
                </div>
                {!t.installed
                  ? <Button variant={optional ? "secondary" : "default"} className={`btn ${optional ? "btn-secondary" : "btn-primary"}`} disabled={locked || needsNode} onClick={() => void install(t.id)}>{installing ? <LoaderCircle className="spin" size={16}/> : <Download size={16}/>} Cài đặt</Button>
                  : t.id === "supergateway" && <Button variant="secondary" className="btn btn-secondary" disabled={locked || needsNode} onClick={() => void install(t.id)}>{installing ? <LoaderCircle className="spin" size={16}/> : <RefreshCw size={16}/>} Cập nhật</Button>}
              </div>
              <details open={dirty || undefined}><summary>Thư mục {t.id === "supergateway" ? "cài đặt (npm prefix)" : t.id === "node" ? "chứa node.exe" : `chứa ${t.id}.exe`}</summary>
                <div className="tool-dir folder-row">
                  <Input value={draft} onChange={e => setDirDrafts(d => ({ ...d, [t.id]: e.target.value }))} aria-label={`Thư mục ${t.name}`}/>
                  <Button variant="secondary" className="btn btn-secondary" disabled={locked} onClick={() => void pickToolDir(t)}><FolderOpen size={15}/> Chọn</Button>
                  {dirty && <Button className="btn btn-primary" disabled={locked || !draft.trim()} onClick={() => void saveToolDir(t, draft.trim())}><Save size={15}/> Lưu</Button>}
                  <Button variant="ghost" size="icon" className="icon-button" title="Dùng thư mục mặc định" aria-label="Dùng thư mục mặc định" disabled={locked} onClick={() => void saveToolDir(t, "")}><RotateCcw size={16}/></Button>
                </div>
              </details>
            </section>;
          })}</div>
          <section className="panel"><div className="panel-head"><div><h2><FolderOpen size={19}/> Thư mục gốc</h2><p>Công cụ chưa chọn thư mục riêng sẽ được cài vào <code>&lt;thư mục gốc&gt;\&lt;tên công cụ&gt;</code>.</p></div></div><div className="folder-row"><Input value={installDir} onChange={e => setInstallDir(e.target.value)} aria-label="Thư mục cài đặt"/><Button variant="secondary" className="btn btn-secondary" onClick={async () => { const selection = await open({ directory: true, multiple: false, title: "Chọn thư mục cài công cụ" }); if (typeof selection === "string") setInstallDir(selection); }}><FolderOpen size={16}/> Chọn</Button><Button className="btn btn-primary" disabled={isBusy || running || tunneling || installDir === config?.installDir} onClick={() => void saveSettings()}><Save size={16}/> Lưu</Button></div><p className="footnote">Node.js và cloudflared tải từ nguồn chính thức, có kiểm tra SHA256; Supergateway cài qua npm. Cần kết nối Internet.</p></section>
        </>}

        {section === "logs" && <><div className="page-heading"><div><h1>Nhật ký</h1><p>Hoạt động của Gateway, Tunnel và OAuth. Không ghi token.</p></div><div className="actions"><Button variant="secondary" className="btn btn-secondary" disabled={!logs.length} onClick={() => setLogs([])}><Trash2 size={16}/> Xóa màn hình</Button><Button variant="secondary" className="btn btn-secondary" disabled={!visibleLogs.length} onClick={() => void navigator.clipboard.writeText(visibleLogs.map(x => `[${x.time} ${x.source}] ${x.line}`).join("\n")).then(() => setToast(`Đã sao chép ${visibleLogs.length} dòng`), () => setToast("Lỗi: không sao chép được nhật ký."))}><Copy size={16}/> Sao chép</Button></div></div>
          <div className="chips" role="group" aria-label="Lọc nhật ký" data-tour="logs">{([["all","Tất cả"],["Gateway","Gateway"],["ngrok","ngrok"],["Cloudflare","Cloudflare"],["oauth-http","OAuth / HTTP"],["Health Check","Health Check"],["System","Hệ thống"],["Installer","Bộ cài"]] as const).map(([id, name]) => <button type="button" key={id} aria-pressed={logFilter === id} className={`chip ${logFilter === id ? "selected" : ""}`} onClick={() => setLogFilter(id)}>{name}</button>)}</div>
          <div className="terminal"><div className="terminal-body">{visibleLogs.map((l,i) => <div className="terminal-line" key={i}><time>{l.time}</time><span className={l.source === "Installer" ? "installer-text" : ["ngrok","Cloudflare","Health Check","OAuth","HTTP"].includes(l.source) ? "tunnel-text" : "gateway-text"}>{l.source}</span><span>{l.line}</span></div>)}{!visibleLogs.length && <div className="terminal-empty"><Mascot mood="sleep" size={120}/>{logs.length ? "Không có dòng nào khớp bộ lọc" : "Yên ắng quá, chưa có hoạt động nào"}</div>}<div ref={logEndRef}/></div></div></>}

        {section === "settings" && (() => {
          const gwPort = Number(port);
          const portError = !Number.isInteger(gwPort) || gwPort < 1024 || gwPort > 65535 ? "Port phải từ 1024 đến 65535" : "";
          const generalDirty = Boolean(config) && (port !== String(config!.gatewayPort) || installDir !== config!.installDir);
          const domainDirty = domain.trim() !== (config?.ngrokDomain ?? "");
          const locked = running || tunneling;
          return <>
          <div className="page-heading"><h1>Cài đặt</h1></div>
          <div className="tabs" role="tablist" aria-label="Nhóm cài đặt">{([["tunnel","Tunnel & bảo mật",Globe2],["ai","Kết nối AI",PlugZap],["general","Chung",Settings2]] as const).map(([id, name, Icon]) => <button type="button" role="tab" key={id} aria-selected={settingsTab === id} className={settingsTab === id ? "selected" : ""} onClick={() => setSettingsTab(id)}><Icon size={17}/> {name}</button>)}</div>
          {settingsTab !== "ai" && stopToEdit}
          {/* All tabs stay mounted so a half-typed token or port survives switching tabs. */}
          <div className="settings-grid" role="tabpanel" hidden={settingsTab !== "tunnel"}>
            <div className="settings-col">
              <div data-tour="tunnel-provider"><SettingCard icon={<RadioTower size={18}/>} title="Nhà cung cấp Tunnel"><SettingRow stack title={<span className="sr-only">Nhà cung cấp</span>}><TunnelProviderSelect value={provider} onChange={selectProvider} disabled={isBusy||tunneling||cfSetup||!cfView}/>{(tunneling||cfSetup)&&<p className="setting-help">Dừng Tunnel hoặc connector thiết lập để đổi nhà cung cấp.</p>}</SettingRow></SettingCard></div>
              <div data-tour="oauth"><OAuthSecurityCard required={isCloudflare||!!activeNgrokId||active.some(p=>p.folderAccess?.terminalApproval&&!p.folderAccess.readOnly&&p.folderAccess.roots.length>0)} oauth={snap?.oauth} enabledCfg={config?.oauthEnabled ?? true} portCfg={config?.oauthPort ?? 8001} gatewayPort={config?.gatewayPort ?? 8000} tunneling={tunneling||cfSetup} isBusy={isBusy} busy={busy} action={action}/></div>
            </div>
            <div className="settings-col">
              {isCloudflare?<CloudflareCard view={cfView} installed={installed("cloudflared")} version={tools.find(t=>t.id==="cloudflared")?.version??""} tunneling={tunneling} ready={tunnelReady} busy={isBusy} gatewayRunning={running} oauthPort={config?.oauthPort??8001} action={action} onInstall={()=>void install("cloudflared")} openLink={openLink}/>:<SettingCard className="ngrok-settings-compact" icon={<Globe2 size={18}/>} title="ngrok"
                aside={<button type="button" className="text-link link-button" title="https://dashboard.ngrok.com/domains" onClick={() => openLink("https://dashboard.ngrok.com/domains")}>Lấy domain <ExternalLink size={13}/></button>}>
                <NgrokProfileManager profiles={ngrokProfiles} activeId={activeNgrokId} tunneling={tunneling} busy={isBusy} select={selectNgrokProfile} monitor={quotaMonitor} action={action} openLink={openLink} error={snap?.ngrokProfilesError}/>
                {!activeNgrokId&&<><NgrokAuthPanel installed={installed("ngrok")} program={tools.find(t=>t.name==="ngrok")?.path??""} tunneling={tunneling} tunnelReady={tunnelReady} ngrokError={snap?.ngrokError} isBusy={isBusy} action={action} openLink={openLink} onEnvironment={()=>setSection("environment")}/>
                <SettingRow stack title="Domain" htmlFor="ngrok-domain">
                  <div className="folder-row"><Input id="ngrok-domain" title="Domain được cấp cho tài khoản Authtoken hiện tại. Để trống để ngrok tự chọn." placeholder="Dev domain (tùy chọn)" value={domain} disabled={tunneling} onChange={e => setDomain(e.target.value)}/><Button className="btn btn-primary" disabled={isBusy || tunneling || !domainDirty} onClick={() => void saveDomain(domain)}><Save size={15}/> Lưu</Button></div>
                  <p className="setting-help">{tunneling ? <>Dừng Tunnel để đổi domain. <code>{currentHost || "…"}</code></> : config?.ngrokDomain ? <>Endpoint: <code>https://{config.ngrokDomain}/&lt;slug&gt;/mcp</code></> : "Để trống: ngrok tự chọn domain."}</p>
                </SettingRow></>}
                {activeNgrokId&&<SettingRow stack title="Domain đang chọn"><p className="setting-help"><code>{config?.ngrokDomain?`https://${config.ngrokDomain}/<slug>/mcp`:"Chưa xác định được domain"}</code></p></SettingRow>}
              </SettingCard>}
            </div>
          </div>
          <div className="settings-grid" role="tabpanel" hidden={settingsTab !== "ai"}>
            <div data-tour="ai-client"><AIClientSetupCard oauth={snap?.oauth} isBusy={isBusy} busy={busy} action={action} publicHost={isCloudflare?(tunnelReady?currentHost:""):(config?.ngrokDomain || currentHost)} slug={active[0]?.slug ?? ""} copyBtn={v => <CopyBtn value={v}/>}/></div>
            <OAuthGrantsCard oauth={snap?.oauth} isBusy={isBusy} busy={busy} action={action}/>
          </div>
          <div className="settings-grid" role="tabpanel" hidden={settingsTab !== "general"}>
            <SettingCard icon={<Server size={18}/>} title="Gateway & lưu trữ" desc="Áp dụng ở lần chạy Gateway tiếp theo."
              footer={generalDirty ? <>
                <span className="footer-note">{locked ? "Dừng Gateway và Tunnel để lưu" : "Có thay đổi chưa lưu"}</span>
                <Button variant="secondary" className="btn btn-secondary" onClick={() => { setPort(String(config!.gatewayPort)); setInstallDir(config!.installDir); }}>Hoàn tác</Button>
                <Button className="btn btn-primary" disabled={isBusy || locked || Boolean(portError)} onClick={() => void saveSettings()}>{busy === "save-settings" ? <LoaderCircle className="spin" size={15}/> : <Save size={15}/>} Lưu</Button>
              </> : undefined}>
              <SettingRow title="Cổng Gateway" htmlFor="gw-port" desc="Độc lập với cổng của MCP nguồn.">
                <div className="field-with-error"><Input id="gw-port" className="input-port" type="number" min={1024} max={65535} value={port} disabled={locked} onChange={e => setPort(e.target.value)}/>{portError && <small>{portError}</small>}</div>
              </SettingRow>
              <SettingRow stack title="Thư mục Portable" htmlFor="install-dir" desc="Nơi lưu công cụ và cấu hình Gateway.">
                <div className="folder-row"><Input id="install-dir" value={installDir} disabled={locked} onChange={e => setInstallDir(e.target.value)}/><Button variant="secondary" className="btn btn-secondary" disabled={locked} onClick={async () => { const result = await open({ directory: true, multiple: false }); if (typeof result === "string") setInstallDir(result); }}><FolderOpen size={15}/> Chọn</Button></div>
              </SettingRow>
            </SettingCard>
            <div className="settings-col">
              <SettingCard icon={theme === "dark" ? <Moon size={18}/> : <Sun size={18}/>} title="Giao diện">
                <SettingRow title="Màu nền"><div className="segmented" role="group" aria-label="Màu nền"><button type="button" aria-pressed={theme === "light"} className={theme === "light" ? "active" : ""} onClick={() => setTheme("light")}><Sun size={15}/> Sáng</button><button type="button" aria-pressed={theme === "dark"} className={theme === "dark" ? "active" : ""} onClick={() => setTheme("dark")}><Moon size={15}/> Tối</button></div></SettingRow>
                <SettingRow title="Hướng dẫn sử dụng" desc="Để Chũi dẫn bạn đi một vòng."><Button type="button" variant="secondary" className="btn btn-secondary" disabled={isBusy || anyChecking || oauthPending} onClick={startTour}><BookOpen size={15}/> Xem lại</Button></SettingRow>
              </SettingCard>
              <div className="information"><AlertCircle size={18}/><span>Cấu hình lưu trong AppData của Windows và có thể chứa lệnh truy cập tài nguyên nội bộ. Đừng chia sẻ file này.</span></div>
            </div>
          </div>
        </>; })()}
      </div>
    </main>

    <Dialog open={editing !== null} onOpenChange={open => { if (!open && !isBusy) setEditing(null); }}>
      <DialogContent className="mcp-dialog">
        <div className="modal-head">
          <div>
            <DialogTitle>{editing?.id ? "Chỉnh sửa MCP" : "Thêm MCP Server"}</DialogTitle>
            <DialogDescription className="sr-only">Cấu hình máy chủ MCP, giao thức và đường dẫn.</DialogDescription>
          </div>
        </div>
        {editing && <>
          <div className="modal-body">
            <QuickFill onImport={applyImport} onPreset={applyPreset}/>
            <div className="mcp-grid">
              <div className="form-field"><label htmlFor="mcp-name">Tên hiển thị</label><Input id="mcp-name" placeholder="Blender MCP" value={editing.name} onChange={e => setEditing({ ...editing, name: e.target.value })}/></div>
              <div className="form-field"><label htmlFor="mcp-slug">Slug URL <span className="field-hint">/{editing.slug || "slug"}/mcp</span></label><Input id="mcp-slug" placeholder="blender" value={editing.slug} onChange={e => setEditing({ ...editing, slug: e.target.value.toLowerCase().replace(/[^a-z0-9_-]/g, "-") })}/></div>
              <div className="form-field"><label>Giao thức</label>
                <div className="protocol-picker compact">{(["stdio","http","sse"] as const).map(kind => <Button type="button" variant={editing.kind === kind ? "default" : "outline"} className={editing.kind === kind ? "selected" : ""} key={kind} title={kind === "stdio" ? "Chạy chương trình cục bộ" : kind === "http" ? "Streamable HTTP" : "HTTP + SSE"} onClick={() => setEditing({ ...editing, kind })}>{kind === "stdio" ? <TerminalSquare size={14}/> : kind === "http" ? <Globe2 size={14}/> : <RadioTower size={14}/>} {kind.toUpperCase()}</Button>)}</div>
              </div>
            </div>
            {editing.kind === "stdio" ? <>
              <div className="form-field"><label htmlFor="mcp-command">Chương trình thực thi</label><Input id="mcp-command" placeholder="uvx / npx / solidcraft-cli" value={editing.command} onChange={e => setEditing({ ...editing, command: e.target.value })}/></div>
              <div className="form-field last"><label>Tham số</label><ArgsEditor key={editing.id || "new"} command={editing.command} args={editing.args} onChange={args => setEditing(e => e && ({ ...e, args }))}/></div>
            </> : <div className="form-field last"><label htmlFor="mcp-url">URL MCP upstream</label><Input id="mcp-url" placeholder={editing.kind === "sse" ? "http://127.0.0.1:9000/sse" : "http://127.0.0.1:9001/mcp"} value={editing.url} onChange={e => setEditing({ ...editing, url: e.target.value })}/></div>}
          </div>
          <div className="modal-actions">
            <label className="checkbox-field footer-toggle" title="Chỉ bật nếu kiểm tra kết nối thành công"><Switch checked={editing.enabled} onCheckedChange={checked => setEditing({ ...editing, enabled: checked })}/>Bật sau khi lưu <span className="field-hint">(cần kết nối OK)</span></label>
            <Button variant="secondary" className="btn btn-secondary" onClick={() => setEditing(null)}>Hủy</Button><Button className="btn btn-primary" disabled={isBusy} onClick={saveProfile}>{busy === "save-profile" ? <LoaderCircle className="spin" size={16}/> : <Save size={16}/>} Lưu MCP</Button>
          </div>
        </>}
      </DialogContent>
    </Dialog>
    <OAuthConsentDialog pending={snap?.oauth?.pending ?? []} action={action}/>
    <TerminalApprovalDialog item={oauthPending?null:terminalApproval.pending} decide={terminalApproval.decide}/>
    <TooltipHost/>
    <ConfirmDialogHost securityPending={securityPending}/>
    {tourIndex !== null && !securityPending && <ProductTour index={tourIndex} onStep={goTour} onClose={closeTour}/>} 
    <Toaster theme={theme} />
    {!snap && <div className="loading-layer" role="status"><Mascot mood="work" size={170}/><span>Chũi đang chuẩn bị đồ nghề…</span></div>}
  </div>;
}