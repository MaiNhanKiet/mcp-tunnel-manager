import { useState } from "react";
import { confirmAction } from "@/components/app-confirm";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen, FolderLock, Plus, ShieldCheck, Trash2, AlertTriangle, LoaderCircle, Terminal } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";

export type FolderAccess = {roots:string[];readOnly:boolean;terminalApproval?:boolean};
export type ScopedProfile = {id:string;name:string;kind:string;folderAccess?:FolderAccess|null};
type Act=(name:string,fn:()=>Promise<unknown>,success:string)=>Promise<boolean>;

export function FolderAccessControl({profile,running,locked,action,onInvalidate,onChanged}:{profile:ScopedProfile;running:boolean;locked:boolean;action:Act;onInvalidate:(id:string)=>void;onChanged?:()=>void}){
 const [show,setShow]=useState(false),[enabled,setEnabled]=useState(false),[roots,setRoots]=useState<string[]>([]),[readOnly,setReadOnly]=useState(true),[terminalApproval,setTerminalApproval]=useState(false),[pending,setPending]=useState(false),[error,setError]=useState("");
 if(profile.kind!=="stdio")return null;
 const blocked=locked||pending;
 const denyAll=enabled&&roots.length===0;
 const allowTerminal=enabled&&!readOnly&&roots.length>0&&terminalApproval;
 const openDialog=()=>{setEnabled(!!profile.folderAccess);setRoots(profile.folderAccess?.roots??[]);setReadOnly(profile.folderAccess?.readOnly??true);setTerminalApproval(Boolean(profile.folderAccess?.terminalApproval&&!profile.folderAccess.readOnly&&profile.folderAccess.roots.length));setError("");setShow(true);};
 const pick=async()=>{setPending(true);setError("");try{const paths=await open({directory:true,multiple:true,title:"Chọn thư mục MCP được phép truy cập"});const items=typeof paths==="string"?[paths]:Array.isArray(paths)?paths:[];setRoots(old=>Array.from(new Set([...old,...items])).slice(0,32));}catch(e){setError(String(e));}finally{setPending(false);}};
 const save=async()=>{
   if(blocked||running||(!enabled&&!profile.folderAccess))return;
   const question=denyAll?"Lưu danh sách rỗng và chặn toàn bộ truy cập file? MCP vẫn ở chế độ giới hạn; không khôi phục server gốc. Profile sẽ tắt để kiểm tra lại." :enabled?(allowTerminal?"Bật Terminal phê duyệt từng lệnh? Lệnh đã duyệt chạy với quyền Windows hiện tại, có thể truy cập ngoài thư mục đã chọn và mạng. Không phải sandbox. Profile sẽ tắt để kiểm tra lại.":"Lưu chế độ file-only? Profile sẽ tắt để kiểm tra lại."):"Tắt giới hạn? Server gốc sẽ được sử dụng lại và có thể có quyền truy cập rộng hơn. Profile sẽ tắt để kiểm tra lại.";
   if(!await confirmAction(question,{title:"Lưu quyền truy cập",confirmLabel:"Lưu quyền",danger:!enabled||allowTerminal}))return;
   setPending(true);setError("");
   try{
     const ok=await action("folder-access",async()=>{try{await invoke("set_folder_access",{id:profile.id,access:enabled?{roots,readOnly,terminalApproval:allowTerminal}:null,consent:true});}catch(e){setError(String(e));throw e;}},denyAll?"Đã lưu quyền: chặn toàn bộ truy cập file.":!enabled?"Đã gỡ giới hạn. Kiểm tra và bật lại MCP.":"Đã lưu quyền thư mục. Hãy kiểm tra và bật lại MCP.");
     if(ok){onInvalidate(profile.id);onChanged?.();setShow(false);}
   }finally{setPending(false);}
 };
 return <>
   <Button variant="secondary" className="btn btn-secondary" disabled={blocked||running} title={running?"Dừng Gateway/Tunnel để sửa quyền thư mục":"Chọn thư mục được phép"} onClick={openDialog}><FolderLock size={14}/>{profile.folderAccess?(profile.folderAccess.roots.length?"Thư mục ("+profile.folderAccess.roots.length+")":"Đã chặn file"):"Giới hạn thư mục"}</Button>
   <Dialog open={show} onOpenChange={v=>{if(!blocked)setShow(v);}}>
     <DialogContent className="mcp-dialog" onInteractOutside={e=>{if(blocked)e.preventDefault();}} onEscapeKeyDown={e=>{if(blocked)e.preventDefault();}}>
       <div className="modal-head"><div><DialogTitle>Giới hạn thư mục</DialogTitle><DialogDescription>{profile.name}</DialogDescription></div></div>
       <div className="modal-body maintenance-body">
         {error&&<div className="pkg-alert error" role="alert">{error}</div>}
         <div className="pkg-hints"><b><ShieldCheck size={15}/> Quyền truy cập</b><p>Restricted Directory chỉ cho phép các tool file trong thư mục đã chọn, không chạy server gốc. Hỗ trợ đọc văn bản UTF-8; không đọc URL, PDF, ảnh hoặc file Office nhị phân. Terminal mặc định tắt.</p></div>
         <label className="consent"><input type="checkbox" checked={enabled} disabled={blocked||running} onChange={e=>{setEnabled(e.target.checked);if(!e.target.checked)setTerminalApproval(false);}}/><span>Giới hạn công cụ file theo thư mục</span></label>
         {enabled?<>
           <div className="maintenance-checks">{roots.length?roots.map(root=><div key={root} className="maintenance-check"><FolderOpen size={18}/><div><b>{root}</b></div><Button variant="ghost" size="sm" disabled={blocked||running} title="Bỏ quyền thư mục (không xóa dữ liệu)" aria-label={`Bỏ quyền ${root}`} onClick={()=>{setRoots(old=>old.filter(x=>x!==root));if(roots.length===1)setTerminalApproval(false);setError("");}}><Trash2 size={14}/></Button></div>):<div className="pkg-alert"><ShieldCheck size={16}/><span><b>Chặn toàn bộ truy cập file</b><br/>Danh sách rỗng vẫn lưu được. MCP không đọc, ghi hoặc tạo thư mục nào. Bỏ quyền không xóa dữ liệu trên ổ đĩa.</span></div>}</div>
           <Button variant="secondary" className="btn btn-secondary" disabled={blocked||running||roots.length>=32} onClick={()=>void pick()}><Plus size={15}/> Thêm thư mục</Button>
           <p className="setting-help">Sau khi lưu, kiểm tra và bật lại MCP, chạy Gateway rồi làm mới danh sách tools hoặc kết nối lại từ ứng dụng AI để nhận quyền mới.</p>
           {roots.length>0&&<label className="consent"><input type="checkbox" checked={readOnly} disabled={blocked||running} onChange={e=>{setReadOnly(e.target.checked);if(e.target.checked)setTerminalApproval(false);}}/><span>Chỉ đọc (khuyến nghị). Tắt để cho phép tạo thư mục và ghi đè/thêm nội dung file UTF-8.</span></label>}
           {roots.length>0&&!readOnly&&<div className="pkg-alert"><AlertTriangle size={16}/> Cho phép sửa file trong các thư mục đã chọn.</div>}
           <div className="terminal-permission-panel"><div className="terminal-permission-heading"><Terminal size={16}/><b>Terminal / PowerShell</b></div>
             <label className="consent"><input type="radio" name={`terminal-mode-${profile.id}`} checked={!allowTerminal} disabled={blocked||running} onChange={()=>setTerminalApproval(false)}/><span>Tắt Terminal</span></label>
             <label className="consent"><input type="radio" name={`terminal-mode-${profile.id}`} checked={allowTerminal} disabled={blocked||running||readOnly||!roots.length} onChange={()=>setTerminalApproval(true)}/><span>Hỏi trước mỗi lệnh</span></label>
             {readOnly||!roots.length?<p className="footnote">Cần quyền đọc/ghi và ít nhất một thư mục.</p>:allowTerminal?<div className="pkg-alert"><AlertTriangle size={16}/><span>Duyệt trong app · hết hạn sau 60 giây. Lệnh đã duyệt có quyền Windows hiện tại, không bị sandbox thư mục. OAuth bắt buộc khi public.</span></div>:null}
           </div>
         </>:<div className="pkg-alert"><AlertTriangle size={16}/> Tắt giới hạn sẽ khôi phục MCP gốc, có thể truy cập rộng hơn. Bấm Lưu quyền và xác nhận nếu bạn thực sự muốn gỡ giới hạn.</div>}
       </div>
       <div className="modal-actions"><Button variant="secondary" className="btn btn-secondary" disabled={blocked} onClick={()=>setShow(false)}>Hủy</Button><Button className="btn btn-primary" disabled={blocked||running||(!enabled&&!profile.folderAccess)} onClick={()=>void save()}>{pending?<LoaderCircle size={15} className="spin"/>:<ShieldCheck size={15}/>} Lưu quyền</Button></div>
     </DialogContent>
   </Dialog>
 </>;
}