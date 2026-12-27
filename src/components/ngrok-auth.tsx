import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertCircle, CheckCircle2, CircleDashed, ExternalLink, KeyRound, LoaderCircle, LockKeyhole, RefreshCw, ShieldCheck } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

type AuthStatus={state:string;configured:boolean;source:string;message:string;code?:string|null};
type Act=(name:string,fn:()=>Promise<unknown>,success:string)=>Promise<boolean>;
const labels:Record<string,string>={
 not_installed:"Chưa cài ngrok",missing:"Chưa cấu hình",saved:"Đã lưu · chưa xác thực",
 verified:"Xác thực thành công",rejected:"Token bị từ chối",blocked:"Tài khoản / agent bị chặn",
 config_error:"Lỗi cấu hình",unknown:"Chưa xác định được",
};
export function NgrokAuthPanel({installed,program,tunneling,tunnelReady,ngrokError,isBusy,action,openLink,onEnvironment}:{
 installed:boolean;program:string;tunneling:boolean;tunnelReady:boolean;ngrokError?:string|null;
 isBusy:boolean;action:Act;openLink:(url:string)=>void;onEnvironment:()=>void;
}){
 const [token,setToken]=useState("");
 const [showDetails,setShowDetails]=useState(false);
 const [status,setStatus]=useState<AuthStatus|null>(null),[error,setError]=useState("");
 const [pending,setPending]=useState<"status"|"save"|"verify"|null>(null);
 const seq=useRef(0);
 const load=async()=>{
   const id=++seq.current;
   setPending("status");setError("");
   try{const s=await invoke<AuthStatus>("ngrok_auth_status");if(id===seq.current)setStatus(s);}
   catch(e){if(id===seq.current){setStatus(null);setError(String(e));}}
   finally{if(id===seq.current)setPending(null);}
 };
 useEffect(()=>{
   if(installed)void load();else{seq.current++;setStatus(null);setPending(null);}
   return ()=>{seq.current++;};
 },[installed,program]);
 const saveToken=async()=>{
   if(pending||isBusy||tunneling||!token.trim())return;
   setPending("save");setError("");
   try{
     const ok=await action("token",async()=>{
       try{setStatus(await invoke<AuthStatus>("save_ngrok_token",{token}));}
       catch(e){setError(String(e));throw e;}
     },"Đã lưu và đọc lại Authtoken. Hãy kiểm tra xác thực online.");
     if(ok)setToken("");
   }finally{setPending(null);}
 };
 const verify=async()=>{
   if(pending||isBusy||tunneling||!status?.configured)return;
   setPending("verify");setError("");
   try{
     const s=await invoke<AuthStatus>("verify_ngrok_auth");
     setStatus(s);
   }catch(e){setError(String(e));}
   finally{setPending(null);}
 };
 const busy=!!pending||isBusy;
 const current=status?.state;
 const good=current==="verified";
 const bad=current==="rejected"||current==="blocked"||current==="config_error";
 return <div className="setting-row stack ngrok-auth-setting">
   <div className="setting-text">
     <div className="ngrok-auth-heading"><label htmlFor="ngrok-authtoken"><KeyRound size={15}/> Authtoken</label><button type="button" className="text-link link-button" onClick={()=>openLink("https://dashboard.ngrok.com/get-started/your-authtoken")}>Lấy token <ExternalLink size={13}/></button></div>
  
   </div>
   <div className="setting-control">
   <div className={"ngrok-auth-status "+(good?"ngrok-auth-good":bad?"ngrok-auth-bad":"")}>
     {pending==="status"||pending==="verify"?<LoaderCircle size={16} className="spin"/>:good?<CheckCircle2 size={16}/>:bad?<AlertCircle size={16}/>:<CircleDashed size={16}/>}
     <div>
       <div className="ngrok-auth-status-line">
         <b>{pending==="status"?"Đang kiểm tra…":pending==="save"?"Đang lưu…":pending==="verify"?"Đang xác thực…":!installed?"Chưa cài ngrok":labels[current??"unknown"]??"Chưa xác định được"}</b>
         <button type="button" className="text-link link-button ngrok-detail-toggle" aria-expanded={showDetails} aria-controls="ngrok-auth-detail" onClick={()=>setShowDetails(v=>!v)}>{showDetails?"Thu gọn":"Chi tiết"}</button>
       </div>
       {bad&&<p>{status?.message} {status?.code&&<code>{status.code}</code>}</p>}
       {status?.source==="environment"&&<p>Token từ biến môi trường · không thể sửa tại đây.</p>}
       {showDetails&&<div id="ngrok-auth-detail" className="ngrok-detail-copy">
         {!bad&&<p>{status?.message??(installed?"Bấm Làm mới để kiểm tra token đã lưu.":"Cài ngrok ở trang Công cụ.")}</p>}
         {!bad&&status?.code&&<p><code>{status.code}</code></p>}
         {status?.source&&<p>Nguồn: {status.source==="environment"?"NGROK_AUTHTOKEN":"File cấu hình ngrok của Windows"}</p>}
         <p>Token đã lưu không hiển thị trong giao diện hay nhật ký. Xác thực online tạo phiên agent tạm thời, không mở endpoint public; giới hạn agent có thể làm kiểm tra thất bại.</p>
       </div>}
     </div>
   </div>
   {!installed&&<Button type="button" variant="link" className="text-button ngrok-auth-install-link" onClick={onEnvironment}>Cài ngrok <ExternalLink size={13}/></Button>}
   {error&&<div className="pkg-alert error" role="alert" style={{overflowWrap:"anywhere"}}><AlertCircle size={16}/>{error}</div>}
   {tunnelReady&&<div className="pkg-alert success" title="Phiên agent đang hoạt động; token lưu trên đĩa có thể khác nếu bạn sửa cấu hình ngoài ứng dụng."><CheckCircle2 size={16}/> Tunnel đang kết nối HTTPS.</div>}
   {ngrokError&&<div className="pkg-alert error"><AlertCircle size={16}/>{ngrokError}</div>}
   <div className="folder-row ngrok-auth-input">
     <Input id="ngrok-authtoken" type="password" autoComplete="off" placeholder={status?.configured?"Nhập Authtoken mới":"Nhập Authtoken"} value={token} disabled={busy||tunneling||!installed||status?.source==="environment"} onChange={e=>{setToken(e.target.value);setError("");}}/>
     <Button className="btn btn-primary" disabled={busy||tunneling||!installed||!token.trim()||status?.source==="environment"} onClick={()=>void saveToken()}>{pending==="save"?<LoaderCircle size={15} className="spin"/>:<LockKeyhole size={15}/>} Lưu</Button>
   </div>
   <div className="pkg-actions ngrok-auth-actions">
     <Button variant="secondary" className="btn btn-secondary" disabled={busy||!installed} onClick={()=>void load()}><RefreshCw size={15}/> Làm mới</Button>
     <Button variant="secondary" className="btn btn-secondary" disabled={busy||tunneling||!status?.configured||!installed||!!token.trim()} title="Kiểm tra xác thực online (phiên agent tạm thời)" onClick={()=>void verify()}>{pending==="verify"?<LoaderCircle size={15} className="spin"/>:<ShieldCheck size={15}/>} Xác thực</Button>
   </div>
   {(tunneling||token.trim())&&<p className="footnote">{tunneling?"Dừng Tunnel để sửa token.":"Lưu token trước khi xác thực."}</p>}
   </div>
 </div>;
}