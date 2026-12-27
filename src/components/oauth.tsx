import { confirmAction } from "@/components/app-confirm";
import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";
import { Eye, EyeOff, History, KeyRound, LoaderCircle, PlugZap, Save, ShieldAlert, ShieldCheck, Trash2 } from "lucide-react";
import { SettingCard, SettingRow } from "@/components/settings";

export type OAuthPending = { id: string; clientName: string; redirectHost: string; matchCode: string; created: number };
export type OAuthGrant = { id: string; clientId: string; clientName: string; created: number; lastUsed: number };
export type OAuthInfo = {
  enabled: boolean; port: number; proxyRunning: boolean;
  manualClientId: string; manualClientSecret: string;
  grants: OAuthGrant[]; pending: OAuthPending[];
};
type Act = (name: string, fn: () => Promise<unknown>, success: string) => Promise<boolean>;
const EXPIRES_SECS = 300;

function relTime(sec: number, now: number) {
  if (!sec) return "chưa dùng";
  const d = Math.max(0, now - sec);
  if (d < 60) return "vừa xong";
  if (d < 3600) return `${Math.floor(d / 60)} phút trước`;
  if (d < 86400) return `${Math.floor(d / 3600)} giờ trước`;
  return `${Math.floor(d / 86400)} ngày trước`;
}

export function OAuthConsentDialog({ pending, action }: { pending: OAuthPending[]; action: Act }) {
  const [now, setNow] = useState(() => Date.now() / 1000);
  const [deciding, setDeciding] = useState(false);
  useEffect(() => {
    if (!pending.length) return;
    const t = setInterval(() => setNow(Date.now() / 1000), 1000);
    return () => clearInterval(t);
  }, [pending.length]);
  const item = [...pending].sort((a, b) => a.created - b.created)[0];
  const left = item ? Math.max(0, Math.ceil(item.created + EXPIRES_SECS - now)) : 0;
  // Arm the buttons only after the request has been on screen briefly: the window is pulled to the front
  // when a request arrives, and a click already in flight (or a request swapping in) must not approve it.
  const [armedFor, setArmedFor] = useState("");
  useEffect(() => {
    if (!item) return;
    setArmedFor("");
    const t = setTimeout(() => setArmedFor(item.id), 1500);
    return () => clearTimeout(t);
  }, [item?.id]);
  const armed = Boolean(item) && armedFor === item?.id;
  const decide = async (allow: boolean) => {
    if (!item || deciding || !armed) return;
    setDeciding(true);
    try { await action("oauth-decide", () => invoke("oauth_decide", { id: item.id, allow }), allow ? "Đã cho phép truy cập" : "Đã từ chối yêu cầu"); }
    finally { setDeciding(false); }
  };
  return <Dialog open={Boolean(item)} onOpenChange={() => { /* closing without a decision is blocked */ }}>
    <DialogContent className="oauth-dialog" onInteractOutside={e => e.preventDefault()} onEscapeKeyDown={e => e.preventDefault()}>
      {item && <>
        <div className="modal-head"><div>
          <DialogTitle>Yêu cầu truy cập MCP</DialogTitle>
          <DialogDescription className="sr-only">Phê duyệt hoặc từ chối ứng dụng muốn truy cập MCP qua tunnel.</DialogDescription>
        </div></div>
        <div className="modal-body">
          <div className="oauth-meta"><span>Ứng dụng</span><b>{item.clientName || "(không tên)"}</b></div>
          <div className="oauth-meta"><span>Chuyển hướng về</span><b>{item.redirectHost}</b></div>
          <div className="oauth-code" aria-label="Mã xác nhận">{item.matchCode}</div>
          <p className="oauth-text">Chỉ bấm Cho phép nếu bạn vừa kết nối ứng dụng AI này và mã xác nhận trùng với mã trên trang trình duyệt. Ứng dụng sẽ được dùng mọi MCP đang bật qua tunnel.</p>
          <div className="oauth-foot"><span>{left > 0 ? `Hết hạn sau ${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}` : "Yêu cầu đã hết hạn"}</span>{pending.length > 1 && <span>+{pending.length - 1} yêu cầu khác</span>}</div>
        </div>
        <div className="modal-actions">
          <Button className="btn btn-danger-soft" disabled={deciding || !armed} onClick={() => void decide(false)}>Từ chối</Button>
          <Button className="btn btn-primary" disabled={deciding || !armed || left === 0} onClick={() => void decide(true)}>{deciding ? <LoaderCircle className="spin" size={16}/> : <ShieldCheck size={16}/>} Cho phép</Button>
        </div>
      </>}
    </DialogContent>
  </Dialog>;
}

type CardProps = { oauth?: OAuthInfo; isBusy: boolean; busy: string; action: Act };

/** OAuth on/off + proxy port. */
export function OAuthSecurityCard({ oauth, enabledCfg, portCfg, gatewayPort, tunneling, isBusy, busy, action, required = false }: CardProps & {
  enabledCfg: boolean; portCfg: number; gatewayPort: number; tunneling: boolean; required?: boolean;
}) {
  const curEnabled = oauth?.enabled ?? enabledCfg;
  const curPort = oauth?.port ?? portCfg;
  const [enabled, setEnabled] = useState(curEnabled);
  const [port, setPort] = useState(String(curPort));
  useEffect(() => { setEnabled(curEnabled); setPort(String(curPort)); }, [curEnabled, curPort]);
  const portNum = Number(port);
  const portError = !Number.isInteger(portNum) || portNum < 1024 || portNum > 65535 ? "Port phải từ 1024 đến 65535"
    : portNum === gatewayPort ? "Phải khác Gateway port" : "";
  const dirty = enabled !== curEnabled || portNum !== curPort;
  const save = () => void action("oauth-config", () => invoke("oauth_configure", { enabled, port: portNum }), "Đã lưu cấu hình OAuth");
  return <SettingCard icon={<ShieldCheck size={18}/>} title="Bảo mật Tunnel"
    desc="Chỉ ứng dụng được bạn phê duyệt trong app mới gọi được MCP qua tunnel."
    aside={<span className={`state-pill ${curEnabled ? "on" : "off"}`}>{curEnabled ? "OAuth bật" : "Không xác thực"}</span>}
    footer={dirty ? <>
      <span className="footer-note">{tunneling ? "Dừng Tunnel để áp dụng thay đổi" : "Có thay đổi chưa lưu"}</span>
      <Button variant="secondary" className="btn btn-secondary" onClick={() => { setEnabled(curEnabled); setPort(String(curPort)); }}>Hoàn tác</Button>
      <Button className="btn btn-primary" disabled={isBusy || tunneling || Boolean(portError) || (required&&!enabled)} onClick={save}>{busy === "oauth-config" ? <LoaderCircle className="spin" size={15}/> : <Save size={15}/>} Lưu</Button>
    </> : undefined}>
    <SettingRow title="Bắt buộc OAuth" desc={required?"Bắt buộc với cấu hình Tunnel hiện tại.":"Khuyến nghị bật. Tắt thì ai có URL tunnel cũng gọi được MCP."}>
      <Switch checked={enabled} disabled={tunneling||(required&&enabled)} onCheckedChange={setEnabled} aria-label="Bắt buộc OAuth cho tunnel"/>
    </SettingRow>
    <SettingRow title="Cổng OAuth proxy" htmlFor="oauth-port" desc={<>Tunnel → OAuth → Gateway :{gatewayPort}</>}>
      <div className="field-with-error">
        <Input id="oauth-port" className="input-port" type="number" min={1024} max={65535} value={port} disabled={tunneling || !enabled} onChange={e => setPort(e.target.value)}/>
        {portError && enabled && <small>{portError}</small>}
      </div>
    </SettingRow>
    {!enabled && <div className="warning compact"><ShieldAlert size={16}/><p>Tunnel không có xác thực — ai có URL đều gọi được MCP.</p></div>}
  </SettingCard>;
}

/** Connection parameters for AI clients supporting remote MCP and OAuth. */
export function AIClientSetupCard({ oauth, isBusy, action, publicHost, slug, copyBtn }: CardProps & {
  publicHost: string; slug: string; copyBtn: (value: string) => ReactNode;
}) {
  const [mode, setMode] = useState<"dcr" | "manual">("dcr");
  const [show, setShow] = useState(false);
  const url = `https://${publicHost || "YOUR-TUNNEL"}/${slug || "<slug>"}/mcp`;
  const secret = oauth?.manualClientSecret ?? "";
  const field = (label: string, value: ReactNode, copy?: string, extra?: ReactNode) =>
    <div className="kv-row"><span>{label}</span><div className="endpoint-url"><code>{value}</code>{extra}{copy ? copyBtn(copy) : null}</div></div>;
  return <SettingCard icon={<PlugZap size={18}/>} title="Kết nối ứng dụng AI" desc="Dùng thông tin này để thêm máy chủ MCP từ xa trong ứng dụng AI có hỗ trợ OAuth.">
    {field("URL server", url, url)}
    <div className="kv-row"><span>Xác thực</span><b className="kv-plain">OAuth</b></div>
    <div className="segmented" role="tablist">
      <button type="button" role="tab" aria-selected={mode === "dcr"} className={mode === "dcr" ? "active" : ""} onClick={() => setMode("dcr")}>Đăng ký động</button>
      <button type="button" role="tab" aria-selected={mode === "manual"} className={mode === "manual" ? "active" : ""} onClick={() => setMode("manual")}>Client thủ công</button>
    </div>
    {mode === "dcr"
      ? <p className="setting-help">Nếu ứng dụng AI hỗ trợ đăng ký client động (DCR), không cần nhập Client ID hoặc Secret. MCP Tunnel Manager sẽ hỏi bạn <b>Cho phép</b> kèm mã 4 số.</p>
      : <>
        <p className="setting-help">Client thủ công hiện chỉ hỗ trợ callback của ChatGPT. Với ứng dụng AI khác, dùng Đăng ký động nếu client hỗ trợ DCR.</p>
        {field("Client ID", oauth?.manualClientId || "—", oauth?.manualClientId || undefined)}
        {field("Client Secret", secret ? (show ? secret : "•".repeat(24)) : "—", secret || undefined,
          secret ? <Button variant="ghost" className="icon-button" title={show ? "Ẩn" : "Hiện"} aria-label={show ? "Ẩn secret" : "Hiện secret"} onClick={() => setShow(v => !v)}>{show ? <EyeOff size={14}/> : <Eye size={14}/>}</Button> : null)}
        <div className="kv-row"><span>Token endpoint auth</span><b className="kv-plain"><code>client_secret_post</code> <span className="field-hint">hoặc none</span></b></div>
        <div className="setting-inline-actions">
          <Button variant="secondary" className="btn btn-secondary" disabled={isBusy} onClick={async () => { if (await confirmAction("Tạo secret mới sẽ ngắt các phiên AI đang dùng client này. Tiếp tục?")) void action("oauth-reset", () => invoke("oauth_reset_secret"), "Đã tạo secret mới"); }}><KeyRound size={15}/> Tạo secret mới</Button>
        </div>
      </>}
  </SettingCard>;
}

/** Approved sessions with revoke. */
export function OAuthGrantsCard({ oauth, isBusy, action }: CardProps) {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => { const t = setInterval(() => setNow(Date.now() / 1000), 30000); return () => clearInterval(t); }, []);
  const grants = oauth?.grants ?? [];
  return <SettingCard icon={<History size={18}/>} title="Phiên đã cấp quyền"
    desc="Ứng dụng đang giữ token truy cập. Thu hồi để buộc phê duyệt lại."
    aside={grants.length > 0 ? <Button className="btn btn-danger-soft btn-sm" disabled={isBusy} onClick={async () => { if (await confirmAction("Thu hồi tất cả phiên đã cấp quyền?")) void action("oauth-revoke", () => invoke("oauth_revoke", { grantId: null }), "Đã thu hồi tất cả phiên"); }}>Thu hồi tất cả</Button> : undefined}>
    {grants.length === 0
      ? <div className="setting-empty"><ShieldCheck size={22}/><span>Chưa có phiên nào. Khi ứng dụng AI kết nối và bạn bấm Cho phép, phiên sẽ hiện ở đây.</span></div>
      : <div className="grant-list">{grants.map(g => <div className="grant-row" key={g.id}>
          <div className="grant-avatar">{(g.clientName || "?").trim().charAt(0).toUpperCase()}</div>
          <div className="grant-info"><b>{g.clientName || g.clientId}</b><span>Cấp {relTime(g.created, now)} · dùng {relTime(g.lastUsed, now)}</span></div>
          <Button variant="ghost" className="icon-button danger" title="Thu hồi" aria-label={`Thu hồi ${g.clientName}`} disabled={isBusy} onClick={async () => { if (await confirmAction(`Thu hồi quyền của "${g.clientName || g.clientId}"?`)) void action("oauth-revoke", () => invoke("oauth_revoke", { grantId: g.id }), "Đã thu hồi phiên"); }}><Trash2 size={14}/></Button>
        </div>)}</div>}
  </SettingCard>;
}
