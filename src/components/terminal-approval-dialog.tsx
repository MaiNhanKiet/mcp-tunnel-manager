import {useCallback,useEffect,useRef,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {listen} from "@tauri-apps/api/event";
import {AlertTriangle,Clock3,FolderOpen,LoaderCircle,ShieldCheck,Terminal} from "lucide-react";
import {toast} from "sonner";
import {Button} from "@/components/ui/button";
import {Dialog,DialogContent,DialogTitle,DialogDescription} from "@/components/ui/dialog";
type Pending={id:string;profile:string;command:string;workdir:string;timeoutMs:number;remainingMs:number};

export function useTerminalApproval(running:boolean){
 const [pending,setPending]=useState<Pending|null>(null);
 const generation=useRef(0);
 const refresh=useCallback(async()=>{
  const version=++generation.current;
  try{const next=await invoke<Pending|null>("terminal_pending");if(version===generation.current)setPending(next);}
  catch{if(version===generation.current)setPending(null);}
 },[]);
 useEffect(()=>{
  let dead=false;let unsubscribe:(()=>void)|undefined;
  void listen("terminal-request",()=>{if(!dead)void refresh();}).then(fn=>{if(dead)fn();else unsubscribe=fn;}).catch(()=>{});
  return ()=>{dead=true;unsubscribe?.();generation.current++;};
 },[refresh]);
 useEffect(()=>{
  void refresh();
  if(!running)return;
  const timer=setInterval(()=>void refresh(),1000);
  return ()=>clearInterval(timer);
 },[running,refresh]);
 const decide=useCallback(async(id:string,allow:boolean)=>{
  try{
   await invoke("terminal_decide",{id,allow});
   setPending(old=>old?.id===id?null:old);
   toast(allow?"Đã duyệt lệnh":"Đã từ chối lệnh");
  }catch(e){toast.error(String(e));}
  finally{void refresh();}
 },[refresh]);
 return {pending,decide};
}
export function TerminalApprovalDialog({item,decide}:{item:Pending|null;decide:(id:string,allow:boolean)=>Promise<void>}){
 const [armedFor,setArmedFor]=useState("");
 const [busy,setBusy]=useState(false);
 const deny=useRef<HTMLButtonElement>(null);
 const deciding=useRef(false);
 useEffect(()=>{
  setArmedFor("");
  if(!item)return;
  const id=item.id;const timer=setTimeout(()=>setArmedFor(id),1500);
  return ()=>clearTimeout(timer);
 },[item?.id]);
 const respond=async(allow:boolean)=>{
  if(!item||deciding.current||allow&&(armedFor!==item.id||item.remainingMs<=0))return;
  deciding.current=true;setBusy(true);
  try{await decide(item.id,allow);}finally{deciding.current=false;setBusy(false);}
 };
 return <Dialog open={!!item} onOpenChange={open=>{if(!open)void respond(false);}}>
  <DialogContent className="terminal-approval-dialog" overlayClassName="terminal-approval-overlay" hideClose
   onOpenAutoFocus={e=>{e.preventDefault();deny.current?.focus();}}
   onInteractOutside={e=>e.preventDefault()} onEscapeKeyDown={e=>{e.preventDefault();void respond(false);}}>
   {item&&<>
    <div className="modal-head"><div><DialogTitle>Phê duyệt câu lệnh</DialogTitle><DialogDescription>{item.profile||"MCP"} · PowerShell</DialogDescription></div><div className="terminal-countdown"><Clock3 size={15}/>{Math.ceil(item.remainingMs/1000)}s</div></div>
    <div className="modal-body terminal-approval-body">
     <div className="terminal-approval-field"><span><FolderOpen size={15}/> Thư mục làm việc</span><code>{item.workdir}</code></div>
     <div className="terminal-approval-field"><span><Terminal size={15}/> Câu lệnh · {Math.ceil(item.timeoutMs/1000)} giây</span><pre tabIndex={0}>{item.command}</pre></div>
     <div className="pkg-alert"><AlertTriangle size={17}/><span>Chỉ duyệt lệnh bạn tin cậy. Lệnh đã duyệt chạy với quyền Windows hiện tại, có thể truy cập ngoài thư mục đã chọn.</span></div>
    </div>
    <div className="modal-actions"><Button ref={deny} type="button" variant="secondary" className="btn btn-secondary" disabled={busy} onClick={()=>void respond(false)}>Từ chối</Button><Button type="button" className="btn btn-primary" disabled={busy||armedFor!==item.id||item.remainingMs<=0} onClick={()=>void respond(true)}>{busy?<LoaderCircle size={15} className="spin"/>:<ShieldCheck size={15}/>} Cho phép lần này</Button></div>
   </>}
  </DialogContent>
 </Dialog>;
}
