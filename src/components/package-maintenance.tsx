import { confirmAction } from "@/components/app-confirm";
import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Activity, AlertCircle, CheckCircle2, Download, History, KeyRound, LoaderCircle, RefreshCw, ShieldCheck, Upload, Wrench, ArrowRightLeft } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";
import { FolderAccessControl, type FolderAccess } from "@/components/folder-access";

export type Source = "npm"|"pypi"|"mcpb";
export type Recipe = {name:string;slug:string;source:Source;identifier:string;version:string;entrypoint:string;python:string;args:string[];requiredEnv?:string[]};
export type InstallHealth = {connected:boolean;tools:number;message:string};
export type Managed = {id:string;recipe:Recipe;installedVersion:string;command:string;args:string[];directory:string;notes:string[];health?:InstallHealth|null};
export type Profile = {id:string;name:string;slug:string;kind:"stdio"|"http"|"sse";command:string;args:string[];url:string;enabled:boolean;managedPackageId?:string;folderAccess?:FolderAccess|null};
export type Act = (name:string,fn:()=>Promise<unknown>,success:string)=>Promise<boolean>;
type Diagnostic={label:string;status:"ok"|"error"|"warning"|"info";detail:string};
type HistoryItem={time:number;action:string;package:string;version:string;status:string;detail:string};
type BackupProfile=Omit<Profile,"id"|"enabled"|"managedPackageId"|"folderAccess">&{envKeys:string[]};
type Backup={schema:number;recipes:Recipe[];profiles:BackupProfile[];omittedBundles:number;omittedProfiles:number;includesLaunchConfig:boolean};

export function PackageMaintenance({item,profile,alternatives=[],running,locked,action,onChanged,onInvalidate,onRepair,onUpdate}:{
 item?:Managed;profile?:Profile;alternatives?:Managed[];running:boolean;locked:boolean;action:Act;
 onChanged:()=>void;onInvalidate:(id:string)=>void;onRepair?:()=>void;onUpdate?:()=>void;
}){
 const [mode,setMode]=useState<"doctor"|"env"|"versions"|null>(null);
 const [checks,setChecks]=useState<Diagnostic[]>([]);
 const [keys,setKeys]=useState<string[]>([]);
 const [key,setKey]=useState(""),[value,setValue]=useState("");
 const [pending,setPending]=useState(false),[error,setError]=useState("");
 const [target,setTarget]=useState("");
 const blocked=locked||pending;
 const close=()=>{if(!blocked){setMode(null);setValue("");setKey("");setError("");}};
 const doctor=async()=>{setChecks([]);setError("");setMode("doctor");setPending(true);
   try{setChecks(await invoke<Diagnostic[]>("managed_doctor",{id:item?.id??profile!.id,isPackage:!!item}));}
   catch(e){setError(String(e));}finally{setPending(false);}
 };
 const envOpen=async()=>{if(!profile)return;setMode("env");setError("");setKeys([]);setValue("");setKey("");setPending(true);
   try{setKeys(await invoke<string[]>("managed_env_keys",{id:profile.id}));}catch(e){setError(String(e));}finally{setPending(false);}
 };
 const envChange=async(remove?:string)=>{
   if(!profile||blocked||running)return;
   if(remove&&!await confirmAction("Xóa ENV "+remove+"? Profile sẽ được tắt để kiểm tra lại."))return;
   if(!remove&&(!/^[A-Za-z_][A-Za-z0-9_]{0,127}$/.test(key)||!value)){setError("Nhập tên ENV hợp lệ và giá trị.");return;}
   if(!remove&&!await confirmAction("Lưu giá trị bằng DPAPI? Profile sẽ được tắt để kiểm tra lại."))return;
   setError("");setPending(true);
   try{
     const ok=await action("managed-env",async()=>{try{setKeys(await invoke<string[]>("managed_set_env",{id:profile.id,edits:remove?[]:[{key,value}],removeKeys:remove?[remove]:[],consent:true}));}catch(e){setError(String(e));throw e;}},"Đã lưu ENV; hãy kiểm tra và bật MCP lại.");
     onInvalidate(profile.id);onChanged();
     if(ok){setKey("");setValue("");}
   }finally{setPending(false);}
 };
 const switchVersion=async()=>{
   if(!profile||!target||blocked||running)return;
   if(!await confirmAction("Chạy thử bản đích với ENV của profile hiện tại? Chỉ chuyển nếu health check OK; bản cũ được giữ lại. Profile sau khi chuyển sẽ ở trạng thái tắt."))return;
   setError("");setPending(true);
   try{
     const ok=await action("managed-switch",async()=>{try{await invoke<string>("managed_switch_version",{profileId:profile.id,targetId:target,consent:true});}catch(e){setError(String(e));throw e;}},"Đã chuyển phiên bản. Hãy kiểm tra và bật lại.");
     if(ok){onInvalidate(profile.id);onChanged();setMode(null);}
   }finally{setPending(false);}
 };
 return <>
   <div className="pkg-actions end maintenance-actions">
     {profile&&<FolderAccessControl profile={profile} running={running} locked={blocked} action={action} onInvalidate={onInvalidate} onChanged={onChanged}/>}
     <Button variant="secondary" className="btn btn-secondary" disabled={blocked} onClick={()=>void doctor()}><Activity size={14}/> Doctor</Button>
     {profile?.kind==="stdio"&&!profile.folderAccess&&<Button variant="secondary" className="btn btn-secondary" disabled={blocked||running} title={running?"Dừng Gateway để sửa ENV":"Quản lý biến môi trường mã hóa"} onClick={()=>void envOpen()}><KeyRound size={14}/> ENV</Button>}
     {item&&onRepair&&<Button variant="secondary" className="btn btn-secondary" disabled={blocked} onClick={onRepair}><Wrench size={14}/> Repair</Button>}
     {item&&onUpdate&&<Button variant="secondary" className="btn btn-secondary" disabled={blocked} onClick={onUpdate}><RefreshCw size={14}/> Update</Button>}
     {item&&profile&&<Button variant="secondary" className="btn btn-secondary" disabled={blocked||running||!!profile.folderAccess||!alternatives.length} title={alternatives.length?"Chuyển sang bản đã cài":"Cài bản khác trước"} onClick={()=>{setTarget(alternatives[0]?.id??"");setError("");setMode("versions");}}><ArrowRightLeft size={14}/> Phiên bản / Rollback</Button>}
   </div>
   <Dialog open={mode!==null} onOpenChange={v=>{if(!v)close();}}>
     <DialogContent className="mcp-dialog" onInteractOutside={e=>{if(blocked)e.preventDefault();}} onEscapeKeyDown={e=>{if(blocked)e.preventDefault();}}>
       <div className="modal-head"><div><DialogTitle>{mode==="doctor"?"MCP Doctor":mode==="env"?"Environment Variables":"Chuyển phiên bản / Rollback"}</DialogTitle><DialogDescription>{item?.recipe.name??profile?.name}</DialogDescription></div></div>
       <div className="modal-body maintenance-body">
         {error&&<div className="pkg-alert error" role="alert" style={{whiteSpace:"pre-wrap",overflowWrap:"anywhere"}}><AlertCircle size={16}/>{error}</div>}
         {pending&&<div className="subtle-hint"><LoaderCircle size={16} className="spin"/> Đang xử lý…</div>}
         {mode==="doctor"&&<><p className="footnote">Chẩn đoán file và runtime local; không tự chạy MCP, không tự cài phụ thuộc. Dùng nút Kiểm tra để xác nhận handshake.</p><div className="maintenance-checks">{checks.map((c,i)=><div className="maintenance-check" key={i}>{c.status==="ok"?<CheckCircle2 size={18} className="green-text"/>:c.status==="info"?<ShieldCheck size={18}/>:<AlertCircle size={18} className="pkg-error-text"/>}<div><b>{c.label}</b><p>{c.detail}</p></div><span className={"badge "+(c.status==="ok"?"ok":"muted")}>{c.status==="ok"?"OK":c.status==="error"?"Lỗi":c.status==="warning"?"Lưu ý":"Thông tin"}</span></div>)}</div></>}
         {mode==="env"&&<><div className="pkg-hints"><b><ShieldCheck size={15}/> Windows DPAPI</b><p>Giá trị được mã hóa theo tài khoản Windows, chỉ giải mã để chạy MCP. Không hiển thị lại giá trị, không lưu vào backup; đổi ENV sẽ tắt profile.</p><p>Chỉ dùng cho MCP STDIO; không nhập PATH hoặc biến hệ thống.</p></div>
           {item?.recipe.requiredEnv?.length?<div className="pkg-hints"><b>ENV bắt buộc theo Registry</b><p>{item.recipe.requiredEnv.join(", ")}</p></div>:null}
           <div className="maintenance-checks">{keys.length?keys.map(k=><div className="maintenance-check" key={k}><KeyRound size={16}/><div><b>{k}</b><p>•••••••• (đã lưu)</p></div><Button variant="ghost" size="sm" disabled={blocked||running} onClick={()=>{setKey(k);setValue("");}}>Đổi</Button><Button variant="ghost" size="sm" disabled={blocked||running} onClick={()=>void envChange(k)}>Xóa</Button></div>):<p className="footnote">Chưa lưu biến môi trường nào.</p>}</div>
           <div className="pkg-form-grid"><label>Tên ENV<Input value={key} disabled={blocked||running} placeholder="API_KEY" onChange={e=>setKey(e.target.value)}/></label><label>Giá trị mới<Input type="password" autoComplete="off" value={value} disabled={blocked||running} placeholder="Nhập giá trị" onChange={e=>setValue(e.target.value)}/></label></div>
           <Button className="btn btn-primary" disabled={blocked||running||!key||!value} onClick={()=>void envChange()}><KeyRound size={14}/> Lưu biến</Button>
         </>}
         {mode==="versions"&&<><div className="pkg-hints"><b>Đang dùng v{item?.installedVersion}</b><p>Giữ nguyên URL, ID profile và ENV. Kiểm tra bản đích trước khi chuyển; nếu lỗi, giữ nguyên bản hiện tại. Các phiên bản không tự bị xóa.</p></div><label>Phiên bản đích<select value={target} disabled={blocked||running} onChange={e=>setTarget(e.target.value)}>{alternatives.map(a=><option value={a.id} key={a.id}>v{a.installedVersion} · {a.id.slice(0,8)}{a.health?.connected?" · đã kiểm tra":""}</option>)}</select></label><Button className="btn btn-primary" disabled={blocked||running||!target} onClick={()=>void switchVersion()}><ArrowRightLeft size={15}/> Kiểm tra và chuyển</Button></>}
       </div>
       <div className="modal-actions"><Button variant="secondary" className="btn btn-secondary" disabled={blocked} onClick={close}>Đóng</Button></div>
     </DialogContent>
   </Dialog>
 </>;
}

export function PackageHistory({locked}:{locked:boolean}){
 const [items,setItems]=useState<HistoryItem[]|null>(null),[loading,setLoading]=useState(false),[error,setError]=useState("");
 const load=async()=>{setLoading(true);setError("");try{setItems(await invoke<HistoryItem[]>("managed_history"));}catch(e){setError(String(e));}finally{setLoading(false);}};
 return <section className="panel"><div className="panel-head"><div><h2><History size={19}/> Lịch sử cài đặt</h2><p>Lưu tối đa 200 sự kiện gần nhất để chẩn đoán; không ghi ENV hoặc log thô.</p></div><Button variant="secondary" className="btn btn-secondary" disabled={locked||loading} onClick={()=>void load()}><RefreshCw size={15}/> {items===null?"Đọc lịch sử":"Làm mới"}</Button></div>
   {error&&<div className="pkg-alert error">{error}</div>}{loading&&<p>Đang đọc…</p>}{items?.length===0&&<p className="footnote">Chưa có lịch sử cài đặt.</p>}
   {items?.map((item,i)=><div className="maintenance-check" key={i}><History size={16}/><div><b>{item.package} {item.version?"v"+item.version:""}</b><p>{new Date(item.time*1000).toLocaleString()} · {item.action==="switch"?"Chuyển bản":"Cài đặt"} · {item.detail}</p></div><span className={"badge "+(item.status==="success"?"ok":"muted")}>{item.status==="success"?"OK":item.status==="warning"?"Lưu ý":"Lỗi"}</span></div>)}
 </section>;
}

export function PackageBackup({locked,running,onRecipe,onManual}:{locked:boolean;running:boolean;onRecipe:(r:Recipe)=>void;onManual:(p:Profile)=>void}){
 const [include,setInclude]=useState(false),[backup,setBackup]=useState<Backup|null>(null),[pending,setPending]=useState(false),[status,setStatus]=useState(""),[error,setError]=useState("");
 const exportFile=async()=>{
   setPending(true);setError("");setStatus("");
   try{
     if(include&&!await confirmAction("Lệnh, tham số và URL có thể chứa token hoặc đường dẫn riêng tư. Chỉ xuất khi đã kiểm tra và giữ file an toàn. Tiếp tục?"))return;
     const path=await save({defaultPath:"mcp-packages-backup.json",filters:[{name:"JSON",extensions:["json"]}]});
     if(typeof path!=="string")return;
     const b=await invoke<Backup>("managed_export_backup",{path,includeLaunchConfig:include,consent:true});
     setStatus("Đã xuất "+b.recipes.length+" recipe và "+b.profiles.length+" profile. Bỏ qua "+b.omittedBundles+" bundle và "+b.omittedProfiles+" profile.");
   }catch(e){setError(String(e));}finally{setPending(false);}
 };
 const importFile=async()=>{
   setPending(true);setError("");setStatus("");setBackup(null);
   try{const path=await open({multiple:false,directory:false,filters:[{name:"JSON",extensions:["json"]}]});if(typeof path==="string"){setBackup(await invoke<Backup>("managed_import_backup",{path}));}}
   catch(e){setError(String(e));}finally{setPending(false);}
 };
 return <section className="panel"><div className="panel-head"><div><h2><ShieldCheck size={19}/> Backup & Restore</h2><p>Sao lưu recipe npm/PyPI, phiên bản và tên ENV. Khôi phục từng MCP sau khi kiểm tra nguồn.</p></div></div>
   <div className="pkg-hints"><b>Không bao gồm giá trị ENV/DPAPI, ngrok token hay OAuth.</b><p>Mặc định bỏ tham số chạy và profile bên ngoài để tránh lộ bí mật. File MCPB/DXT và package binary không được sao lưu.</p></div>
   <label className="consent"><input type="checkbox" disabled={locked||pending} checked={include} onChange={e=>setInclude(e.target.checked)}/><span>Bao gồm tham số, command và URL (có thể chứa bí mật hoặc đường dẫn chỉ hợp lệ trên máy cũ).</span></label>
   <div className="pkg-actions"><Button className="btn btn-primary" disabled={locked||pending} onClick={()=>void exportFile()}><Download size={15}/> Xuất JSON</Button><Button variant="secondary" className="btn btn-secondary" disabled={locked||pending} onClick={()=>void importFile()}><Upload size={15}/> Đọc backup</Button></div>
   {error&&<div className="pkg-alert error">{error}</div>}{status&&<div className="pkg-alert success">{status}</div>}
   {backup&&<div className="maintenance-checks"><p className="footnote">File chỉ được đọc. Kiểm tra từng recipe/profile trước khi cài hoặc lưu; không tự chạy, tự mở tunnel hay ghi đè.</p>
     {backup.recipes.map((r,i)=><div className="maintenance-check" key={"r"+i}><div><b>{r.name} · v{r.version}</b><p>{r.source}: {r.identifier}</p></div><Button variant="secondary" className="btn btn-secondary" disabled={locked||pending} onClick={()=>onRecipe(r)}>Xem và cài</Button></div>)}
     {backup.profiles.map((p,i)=><div className="maintenance-check" key={"p"+i}><div><b>{p.name}</b><p>{p.kind} · {p.slug}{p.envKeys.length?" · ENV: "+p.envKeys.join(", "):""}</p></div><Button variant="secondary" className="btn btn-secondary" disabled={locked||pending||running} onClick={()=>{const {envKeys,...fields}=p;onManual({...fields,id:"",enabled:false});}}>Xem profile</Button></div>)}
     {!backup.recipes.length&&!backup.profiles.length&&<p>Backup không có mục để khôi phục.</p>}</div>}
 </section>;
}