import {useLayoutEffect,useRef,useSyncExternalStore} from "react";
import {Mascot} from "@/components/mascot";
import {Button} from "@/components/ui/button";
import {Dialog,DialogContent,DialogTitle,DialogDescription} from "@/components/ui/dialog";

type Options={title?:string;confirmLabel?:string;danger?:boolean};
type Request={message:string;options:Options;resolve:(allow:boolean)=>void;focus:HTMLElement|null};
let current:Request|null=null;
let mounted=false,blocked=false;
const subscribers=new Set<()=>void>();
const publish=()=>subscribers.forEach(fn=>fn());
const subscribe=(fn:()=>void)=>{subscribers.add(fn);return ()=>{subscribers.delete(fn);};};
const snapshot=()=>current;

function settle(request:Request|null,allow:boolean){
 if(!request||current!==request)return;
 current=null;publish();
 request.resolve(allow&&!blocked&&mounted);
}
export function confirmAction(message:string,options:Options={}):Promise<boolean>{
 // No native fallback. Concurrent or unavailable prompts fail closed.
 if(!mounted||blocked||current)return Promise.resolve(false);
 return new Promise(resolve=>{
  current={message,options,resolve,focus:document.activeElement instanceof HTMLElement?document.activeElement:null};
  publish();
 });
}
export function ConfirmDialogHost({securityPending=false}:{securityPending?:boolean}){
 const request=useSyncExternalStore(subscribe,snapshot,snapshot);
 const cancel=useRef<HTMLButtonElement>(null);
 useLayoutEffect(()=>{mounted=true;return ()=>{mounted=false;settle(current,false);};},[]);
 useLayoutEffect(()=>{blocked=securityPending;if(blocked)settle(current,false);},[securityPending]);
 return <Dialog open={!!request&&!securityPending} onOpenChange={open=>{if(!open)settle(request,false);}}>
  <DialogContent className="app-confirm-dialog" overlayClassName="app-confirm-overlay"
   onOpenAutoFocus={e=>{e.preventDefault();cancel.current?.focus();}}
   onInteractOutside={e=>{e.preventDefault();settle(request,false);}}
   onEscapeKeyDown={e=>{e.preventDefault();settle(request,false);}}
   onCloseAutoFocus={e=>{e.preventDefault();if(!blocked&&!current&&request?.focus?.isConnected)request.focus.focus();}}>
    {request&&<>
     <div className="modal-head"><div className="app-confirm-heading"><Mascot mood={request.options.danger?"worry":"happy"} size={72}/><div><DialogTitle>{request.options.title??"Xác nhận thao tác"}</DialogTitle><DialogDescription className="sr-only">Kiểm tra nội dung trước khi tiếp tục.</DialogDescription></div></div></div>
     <div className="modal-body"><p className="app-confirm-message">{request.message}</p></div>
     <div className="modal-actions"><Button ref={cancel} type="button" variant="secondary" className="btn btn-secondary" onClick={()=>settle(request,false)}>Hủy</Button><Button type="button" className={"btn "+(request.options.danger?"btn-danger-soft":"btn-primary")} onClick={()=>settle(request,true)}>{request.options.confirmLabel??"Xác nhận"}</Button></div>
    </>}
  </DialogContent>
 </Dialog>;
}
