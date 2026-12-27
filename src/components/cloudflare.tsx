import {useEffect,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {AlertCircle,CheckCircle2,Cloud,Download,ExternalLink,Globe2,KeyRound,LoaderCircle,Save,ShieldCheck} from "lucide-react";
import {Button} from "@/components/ui/button";
import {confirmAction} from "@/components/app-confirm";
import {Input} from "@/components/ui/input";
import {SettingCard,SettingRow} from "@/components/settings";

export type TunnelProvider="ngrok"|"cloudflare";
export type CloudflareView={domain:string;hasToken:boolean;error?:string|null;connectionError?:string|null;healthStatus?:string;healthChecking?:boolean;healthCheckedSeconds?:number|null;healthNextCheckSeconds?:number|null;setupRunning?:boolean;setupStatus?:string;setupVerified?:boolean;setupRemainingSeconds?:number;setupError?:string|null};
type Act=(name:string,fn:()=>Promise<unknown>,success:string)=>Promise<boolean>;

export function TunnelProviderSelect({value,onChange,disabled=false}:{value:TunnelProvider;onChange:(provider:TunnelProvider)=>void;disabled?:boolean}){
 return <div className="tunnel-provider-picker" role="group" aria-label="Tunnel provider">
  <Button type="button" variant="secondary" className={"btn btn-secondary provider-choice "+(value==="ngrok"?"selected":"")} aria-pressed={value==="ngrok"} disabled={disabled} onClick={()=>onChange("ngrok")}><Globe2 size={16}/> ngrok {value==="ngrok"&&<CheckCircle2 size={14}/>}</Button>
  <Button type="button" variant="secondary" className={"btn btn-secondary provider-choice "+(value==="cloudflare"?"selected":"")} aria-pressed={value==="cloudflare"} disabled={disabled} onClick={()=>onChange("cloudflare")}><Cloud size={16}/> Cloudflare {value==="cloudflare"&&<CheckCircle2 size={14}/>}</Button>
 </div>;
}

export function CloudflareCard({view,installed,version,tunneling,ready,busy,gatewayRunning,oauthPort,action,onInstall,openLink}:{view?:CloudflareView;installed:boolean;version:string;tunneling:boolean;ready:boolean;busy:boolean;gatewayRunning:boolean;oauthPort:number;action:Act;onInstall:()=>void;openLink:(url:string)=>void}){
 const [host,setHost]=useState(view?.domain??"");
 const [token,setToken]=useState("");
 const [saving,setSaving]=useState(false);
 useEffect(()=>{setHost(view?.domain??"");setToken("");},[view?.domain]);
 const setupRunning=!!view?.setupRunning;
 const locked=busy||tunneling||saving||setupRunning;
 const dirty=host.trim()!==(view?.domain??"")||!!token.trim();
 const save=async()=>{
  if(locked||!host.trim()||(!view?.hasToken&&!token.trim())||!dirty)return;
  setSaving(true);
  try{
   const ok=await action("cloudflare-save",()=>invoke("save_cloudflare",{hostname:host,tunnelToken:token}),"Đã lưu cấu hình Cloudflare.");
   if(ok)setToken("");
  }finally{setSaving(false);}
 };
 const setup=async()=>{
  if(setupRunning){await action("cloudflare-setup-stop",()=>invoke("stop_cloudflare_setup"),"Đã dừng thiết lập.");return;}
  if(locked||gatewayRunning||dirty||!installed||!view?.hasToken||view.error)return;
  const ok=await confirmAction("Chỉ dùng Tunnel riêng dành cho MCP. Tôi xác nhận chưa thêm route tới dịch vụ khác; Gateway và Tunnel đang dừng. Connector sẽ tự dừng sau 10 phút.",{title:"Kết nối thiết lập Cloudflare",confirmLabel:"Kết nối"});
  if(ok)await action("cloudflare-setup-start",()=>invoke("start_cloudflare_setup",{consent:true}),"Đang kết nối Cloudflare Edge.");
 };
 const setupConnected=setupRunning&&view?.setupStatus==="connected";
 const setupLeft=Math.max(0,view?.setupRemainingSeconds??0);
 return <SettingCard className="ngrok-settings-compact cloudflare-settings" icon={<Cloud size={18}/>} title="Cloudflare"
 aside={<button type="button" className="text-link link-button" onClick={()=>openLink("https://dash.cloudflare.com/")}>Dashboard <ExternalLink size={13}/></button>}>
  <SettingRow title="cloudflared">
   <span className={installed?"green-text":"orange-text"} title={version}>{installed?"Đã cài":"Chưa cài"}</span>
   {!installed&&<Button variant="secondary" className="btn btn-secondary" disabled={locked||gatewayRunning} onClick={onInstall}><Download size={14}/> Cài đặt</Button>}
  </SettingRow>
  {view?.error&&<div className="pkg-alert error"><AlertCircle size={16}/>{view.error}</div>}
  <SettingRow stack title="Tunnel Token" htmlFor="cf-token">
   <div className="cf-token-status" role="status">{view?.hasToken?<><CheckCircle2 size={15} className="green-text"/> {ready?"Đã xác minh HTTPS / OAuth":setupConnected?"Đã kết nối Edge":view.setupVerified?"Đã kiểm tra token":"Đã lưu · Chưa kiểm tra"}</>:<><KeyRound size={15}/> Chưa cấu hình</>}<button type="button" className="text-link link-button" onClick={()=>openLink("https://dash.cloudflare.com/")}>Lấy token <ExternalLink size={12}/></button></div>
   <Input id="cf-token" type="password" autoComplete="off" value={token} disabled={locked} onChange={e=>setToken(e.target.value)} placeholder={view?.hasToken?"Nhập token mới nếu muốn thay":"Nhập Tunnel Token"}/>
  </SettingRow>
  <SettingRow stack title="Domain" htmlFor="cf-domain">
   <div className="folder-row"><Input id="cf-domain" value={host} disabled={locked} onChange={e=>setHost(e.target.value)} placeholder="mcp.example.com"/><Button className="btn btn-primary" disabled={locked||!dirty||!host.trim()||(!view?.hasToken&&!token.trim())} onClick={()=>void save()}>{saving?<LoaderCircle className="spin" size={15}/>:<Save size={15}/>} Lưu</Button></div>
   {view?.domain&&<p className="setting-help"><code>https://{view.domain}/&lt;slug&gt;/mcp</code></p>}
  </SettingRow>
  <SettingRow stack title="Kết nối thiết lập">
   <div className="cf-setup-actions">
    <div className={"cf-connection-status "+(setupConnected?"green-text":"")}>{setupConnected?<><CheckCircle2 size={15}/> Edge đã kết nối</>:setupRunning?<><LoaderCircle size={15} className="spin"/> {view?.setupStatus==="disconnected"?"Đang kết nối lại…":"Đang xác thực…"}</>:view?.setupStatus==="expired"?"Đã hết thời gian thiết lập":view?.setupVerified?"Đã kiểm tra · Đã dừng":view?.setupStatus==="failed"?"Kiểm tra chưa thành công":"Chưa kiểm tra"}</div>
    <Button type="button" variant="secondary" className={"btn "+(setupRunning?"btn-danger-soft":"btn-secondary")} disabled={busy||(!setupRunning&&(locked||gatewayRunning||dirty||!installed||!view?.hasToken||!!view.error))} onClick={()=>void setup()}>{setupRunning?"Dừng thiết lập":"Kiểm tra kết nối"}</Button>
   </div>
   {setupConnected&&<div className="pkg-alert success"><CheckCircle2 size={16}/><span>Bấm Continue trên Dashboard, thêm route HTTP 127.0.0.1:{oauthPort}, rồi dừng thiết lập.</span></div>}
   {setupRunning&&<p className="setting-help">Tự dừng sau {Math.floor(setupLeft/60)}:{String(setupLeft%60).padStart(2,"0")} · Gateway chưa chạy.</p>}
   {!setupRunning&&!tunneling&&(gatewayRunning||dirty)&&<p className="setting-help">{gatewayRunning?"Dừng Gateway trước khi kiểm tra.":"Lưu cấu hình trước khi kiểm tra."}</p>}
   {view?.setupError&&<div className="pkg-alert error"><AlertCircle size={16}/>{view.setupError}</div>}
  </SettingRow>
  <SettingRow stack title="Local Origin">
   <div className="cf-origin"><code>http://127.0.0.1:{oauthPort}</code><span className="cf-oauth-note"><ShieldCheck size={14}/> OAuth bắt buộc</span></div>
   <div className={"cf-connection-status "+(ready?"green-text":"")}>{ready?<><CheckCircle2 size={15}/> HTTPS + OAuth đã xác minh</>:tunneling?<><LoaderCircle className="spin" size={15}/> Đang kiểm tra route…</>:setupRunning?"Chưa mở MCP · Chờ thiết lập route":"Tunnel chưa chạy"}</div>
   {tunneling&&<div className="cf-setup-actions">
    <div className="setting-help">{view?.healthChecking?"Đang kiểm tra HTTPS / OAuth…":view?.healthStatus==="healthy"?<>Kiểm tra thích ứng · 60 giây/lần{view.healthCheckedSeconds!=null?<> · Lần cuối {view.healthCheckedSeconds}s trước</>:null}</>:<>Đang khôi phục · 5 giây/lần</>}</div>
    <Button type="button" variant="secondary" className="btn btn-secondary" disabled={busy||!!view?.healthChecking||view?.healthStatus==="stopped"} onClick={()=>void action("cloudflare-health",()=>invoke("check_cloudflare_health"),"Đã yêu cầu kiểm tra HTTPS / OAuth.")}>{view?.healthChecking?<LoaderCircle size={14} className="spin"/>:<ShieldCheck size={14}/>} Kiểm tra ngay</Button>
   </div>}
   {view?.connectionError&&<div className="pkg-alert error"><AlertCircle size={16}/>{view.connectionError}</div>}
   <details className="ngrok-profile-help"><summary>Hướng dẫn thiết lập</summary><p>Trong Cloudflare Dashboard → Networking → Tunnels, tạo Tunnel riêng chỉ dành cho MCP và Published application route với hostname trên. Service HTTP: 127.0.0.1:{oauthPort}, Path để trống. Giữ HTTP Host Header mặc định. Không trỏ Gateway trực tiếp hoặc thêm route đến dịch vụ local khác. Dùng domain riêng đã quản lý trên Cloudflare, không dùng Quick Tunnel. Đảm bảo chính sách Access/WAF cho phép luồng OAuth của ứng dụng AI; không tắt OAuth trong app.</p><p>Lưu token → Kiểm tra kết nối (Gateway dừng) → Continue trên Dashboard → thêm route → Dừng thiết lập → Chạy Gateway và Mở Tunnel. App không cài Windows Service, không tự tạo route/DNS. Thay domain cần kết nối lại MCP.</p></details>
  </SettingRow>
 </SettingCard>;
}
