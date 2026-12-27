import { confirmAction } from "@/components/app-confirm";
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { Activity, AlertCircle, CheckCircle2, ExternalLink, KeyRound, Pencil, Plus, Trash2, LoaderCircle, ShieldCheck } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";

export type NgrokProfile={id:string;name:string;domain:string;hasAccessToken:boolean;revision:string};
type Metric={name:string;used:number;limit:number;percent:number;unit:string};
type Quota={revision:string;checkedAtMs:number;metrics:Metric[];details:string};
type Entry={revision:string;pending?:boolean;data?:Quota;error?:string};
type Action=(name:string,fn:()=>Promise<unknown>,success:string)=>Promise<boolean>;
const fmt=(n:number)=>new Intl.NumberFormat("vi-VN",{maximumFractionDigits:2}).format(n);
const level=(p:number)=>p>=100?4:p>=95?3:p>=85?2:p>=70?1:0;
const worst=(data?:Quota)=>data?.metrics.length?Math.max(...data.metrics.map(m=>m.percent)):null;
export function useNgrokQuotaMonitor(profiles:NgrokProfile[],activeId:string|null,tunneling:boolean){
  const [entries,setEntries]=useState<Record<string,Entry>>({});
  const pending=useRef(new Set<string>());
  const notified=useRef(new Map<string,number>());
  const check=useCallback(async(profile:NgrokProfile)=>{
    if(!profile.hasAccessToken)return;
    const key=profile.id+":"+profile.revision;
    if(pending.current.has(key))return;
    pending.current.add(key);
    setEntries(old=>({...old,[profile.id]:{revision:profile.revision,pending:true}}));
    try{
      const data=await invoke<Quota>("ngrok_profile_quota",{id:profile.id});
      if(data.revision!==profile.revision)return;
      setEntries(old=>({...old,[profile.id]:{revision:profile.revision,data}}));
      const pct=worst(data);
      if(pct!==null){
        const l=level(pct),old=notified.current.get(key)??0;
        if(l>old)toast.warning(profile.name+": mức sử dụng "+fmt(pct)+"% hạn mức ngrok trả về.",{description:"Xem Usage của tài khoản. Hạn mức gói trả phí có thể khác mức chặn thực tế."});
        notified.current.set(key,l);
      }
    }catch(e){
      setEntries(old=>({...old,[profile.id]:{revision:profile.revision,error:String(e)}}));
    }finally{
      pending.current.delete(key);
      setEntries(old=>old[profile.id]?.revision===profile.revision&&old[profile.id].pending
        ?{...old,[profile.id]:{revision:profile.revision,error:"Chưa nhận được dữ liệu quota."}}:old);
    }
  },[]);
  const active=profiles.find(p=>p.id===activeId);
  const revision=active?.revision;
  // Only monitor the selected, running profile. Never search for alternate
  // accounts or switch automatically based on quota.
  useEffect(()=>{
    if(!active||!active.hasAccessToken||!tunneling)return;
    void check(active);
    const timer=setInterval(()=>void check(active),5*60*1000);
    return ()=>clearInterval(timer);
  },[activeId,revision,tunneling,check]);
  const entry=(p:NgrokProfile)=>entries[p.id]?.revision===p.revision?entries[p.id]:undefined;
  return {entry,check};
}
type Monitor=ReturnType<typeof useNgrokQuotaMonitor>;
export function QuotaStatus({profile,monitor,compact=false}:{profile:NgrokProfile;monitor:Monitor;compact?:boolean}){
 const e=monitor.entry(profile);
 const pct=worst(e?.data),stale=Boolean(e?.data&&Date.now()-e.data.checkedAtMs>10*60*1000);
 if(!profile.hasAccessToken)return <span className="ngrok-quota-muted">Chưa có Access Token</span>;
 if(e?.pending)return <span className="ngrok-quota-muted"><LoaderCircle className="spin" size={14}/> Đang kiểm tra…</span>;
 if(e?.error)return <span className="ngrok-quota-error" title={e.error}><AlertCircle size={14}/> {e.error}</span>;
 if(!e?.data)return <span className="ngrok-quota-muted">Chưa kiểm tra quota</span>;
 const data=e.data;
 return <div className="ngrok-quota">
  <div className="ngrok-quota-head"><span className={stale?"ngrok-quota-muted":pct!==null&&pct>=95?"ngrok-quota-error":pct!==null&&pct>=70?"ngrok-quota-warn":"ngrok-quota-muted"}>
   {stale?"Dữ liệu đã cũ":pct===null?"Chưa có số liệu quota":pct>=100?"Đạt hạn mức hiển thị":pct>=95?"Gần hạn mức":pct>=85?"Cảnh báo quota":pct>=70?"Cảnh báo sớm":"Dưới ngưỡng cảnh báo"}
  </span>{pct!==null&&<b>{fmt(pct)}%</b>}</div>
  {!compact&&data.metrics.map(m=><div className="ngrok-quota-meter" key={m.name}>
   <div><span>{m.name}</span><span>{fmt(m.used)} / {fmt(m.limit)} {m.unit}</span></div>
   <div className="ngrok-quota-track" role="meter" aria-label={m.name} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.min(100,m.percent)}><span className={m.percent>=95?"danger":m.percent>=70?"warn":""} style={{width:Math.min(100,m.percent)+"%"}}/></div>
  </div>)}
  {!compact&&<><small>{new Date(data.checkedAtMs).toLocaleString("vi-VN")} · Access Token</small><details><summary>Chi tiết quota</summary><pre>{data.details}</pre></details></>}
 </div>;
}
export function NgrokProfileSelect({profiles,activeId,tunneling,busy,select,error}:{profiles:NgrokProfile[];activeId:string|null;tunneling:boolean;busy:boolean;select:(id:string|null)=>void;error?:string|null}){
 if(!profiles.length&&!activeId&&!error)return null;
 return <div className="ngrok-profile-select">
  <label htmlFor="ngrok-dashboard-profile">URL Tunnel</label>
  <select id="ngrok-dashboard-profile" value={activeId??""} disabled={tunneling||busy} onChange={e=>select(e.target.value||null)}>
   <option value="">Cấu hình ngrok mặc định</option>
   {activeId&&!profiles.some(p=>p.id===activeId)&&<option value={activeId} disabled>Cấu hình không tồn tại</option>}
   {profiles.map(p=><option key={p.id} value={p.id}>{p.name} · {p.domain}</option>)}
  </select>
  <small>{tunneling?"Dừng Tunnel để đổi URL.":"Đổi URL cần kết nối lại MCP."}</small>
  {error&&<span className="ngrok-quota-error">{error}</span>}
 </div>;
}
export function NgrokProfileManager({profiles,activeId,tunneling,busy,select,monitor,action,openLink,error}:{profiles:NgrokProfile[];activeId:string|null;tunneling:boolean;busy:boolean;select:(id:string|null)=>void;monitor:Monitor;action:Action;openLink:(url:string)=>void;error?:string|null}){
 const [form,setForm]=useState<{id?:string;name:string;domain:string;authtoken:string;accessToken:string;clearAccessToken:boolean;hasAccessToken:boolean}|null>(null);
 const [saving,setSaving]=useState(false);
 const locked=tunneling||busy||saving;
 const openForm=(p?:NgrokProfile)=>setForm({id:p?.id,name:p?.name??"",domain:p?.domain??"",authtoken:"",accessToken:"",clearAccessToken:false,hasAccessToken:p?.hasAccessToken??false});
 const update=(v:Partial<NonNullable<typeof form>>)=>setForm(old=>old?{...old,...v}:old);
 const save=async()=>{
   if(!form||locked||!form.name.trim()||!form.domain.trim()||!form.id&&!form.authtoken.trim())return;
   setSaving(true);
   try{
    const {id,name,domain,authtoken,accessToken,clearAccessToken}=form;
    const ok=await action("ngrok-profile-save",()=>invoke("ngrok_profile_save",{id:id??null,name,domain,authtoken,accessToken,clearAccessToken}),"Đã lưu cấu hình ngrok.");
    if(ok)setForm(null);
   }finally{setSaving(false);}
 };
 const remove=async(p:NgrokProfile)=>{
   if(!locked&&p.id!==activeId&&await confirmAction("Xóa cấu hình "+p.name+" khỏi ứng dụng? Token trên ngrok không bị thu hồi.",{title:"Xóa cấu hình",confirmLabel:"Xóa",danger:true}))void action("ngrok-profile-delete",()=>invoke("ngrok_profile_delete",{id:p.id}),"Đã xóa cấu hình ngrok.");
 };
 return <div className="setting-row stack ngrok-profile-manager" data-tour="ngrok-token">
  <div className="setting-text">
   <div className="ngrok-profile-title"><span className="setting-title">Cấu hình</span><Button type="button" aria-label="Thêm cấu hình" variant="secondary" className="btn btn-secondary" disabled={locked||profiles.length>=32||Boolean(error)} onClick={()=>openForm()}><Plus size={15}/> Thêm</Button></div>
   {tunneling&&<p>Dừng Tunnel để đổi cấu hình.</p>}
  </div>
  <div className="setting-control">
   {error&&<div className="pkg-alert error"><AlertCircle size={16}/><span>{error}</span></div>}
   <div className="ngrok-profile-list">
    <div className={"ngrok-profile-card"+(!activeId?" selected":"")}>
     <div className="ngrok-profile-main"><div title="Authtoken hệ thống và domain mặc định"><b>Mặc định</b></div>
      {!activeId?<span className="ngrok-profile-chosen"><CheckCircle2 size={14}/> Đã chọn</span>:<Button variant="secondary" className="btn btn-secondary" disabled={locked} onClick={()=>select(null)}>Chọn</Button>}</div>
    </div>
    {profiles.map(p=><div className={"ngrok-profile-card"+(activeId===p.id?" selected":"")} key={p.id}>
     <div className="ngrok-profile-main"><div><b>{p.name}</b><code>https://{p.domain}</code></div>
      {activeId===p.id?<span className="ngrok-profile-chosen"><CheckCircle2 size={14}/> Đã chọn</span>:<Button variant="secondary" className="btn btn-secondary" disabled={locked} onClick={()=>select(p.id)}>Chọn URL</Button>}</div>
     <QuotaStatus profile={p} monitor={monitor}/>
     <div className="pkg-actions ngrok-profile-actions">
      <Button variant="secondary" className="btn btn-secondary" disabled={!p.hasAccessToken||monitor.entry(p)?.pending} onClick={()=>void monitor.check(p)}><Activity size={15}/> Kiểm tra quota</Button>
      <Button variant="secondary" className="btn btn-secondary" disabled={locked} onClick={()=>openForm(p)}><Pencil size={14}/> Sửa</Button>
      <Button variant="ghost" size="icon" className="icon-button danger" title={activeId===p.id?"Chọn cấu hình khác trước khi xóa":"Xóa cấu hình"} disabled={locked||activeId===p.id} onClick={()=>remove(p)}><Trash2 size={15}/></Button>
     </div>
    </div>)}
   </div>
   <div className="ngrok-profile-links">
     <button type="button" className="text-link link-button ngrok-usage-link" onClick={()=>openLink("https://dashboard.ngrok.com/usage")}>Xem quota <ExternalLink size={13}/></button>
     <details className="ngrok-profile-help"><summary>Hướng dẫn</summary><p>Chỉ dùng cấu hình được cấp quyền. Chọn một domain, không tự đổi tài khoản khi đạt quota. Authtoken chạy agent; Access Token đọc limits của tài khoản tương ứng, không xác minh domain. Cảnh báo 70/85/95/100%. Thiếu dữ liệu thì quota chưa rõ.</p></details>
   </div>
  </div>
  <Dialog open={!!form} onOpenChange={v=>{if(!v&&!saving)setForm(null);}}>
   <DialogContent className="mcp-dialog">
    <div className="modal-head"><div><DialogTitle>{form?.id?"Chỉnh sửa cấu hình":"Thêm cấu hình ngrok"}</DialogTitle><DialogDescription>Token được bảo vệ bằng Windows DPAPI trong AppData.</DialogDescription></div></div>
    {form&&<><div className="modal-body">
     <div className="form-field"><label htmlFor="ngrok-pname">Tên cấu hình</label><Input id="ngrok-pname" value={form.name} maxLength={80} disabled={saving} onChange={e=>update({name:e.target.value})} placeholder="Ví dụ: Workspace của nhóm"/></div>
     <div className="form-field"><label htmlFor="ngrok-phost">Domain đã được cấp</label><Input id="ngrok-phost" value={form.domain} disabled={saving} onChange={e=>update({domain:e.target.value})} placeholder="ten-cua-ban.ngrok-free.app"/><button type="button" className="text-link link-button" onClick={()=>openLink("https://dashboard.ngrok.com/domains")}>Lấy domain <ExternalLink size={13}/></button></div>
     <div className="form-field"><label htmlFor="ngrok-pauth">Authtoken</label><Input id="ngrok-pauth" type="password" autoComplete="off" value={form.authtoken} disabled={saving} onChange={e=>update({authtoken:e.target.value})} placeholder={form.id?"Để trống giữ token hiện tại":"Dán Authtoken"}/><button type="button" className="text-link link-button" onClick={()=>openLink("https://dashboard.ngrok.com/get-started/your-authtoken")}>Lấy Authtoken <ExternalLink size={13}/></button></div>
     <div className="form-field"><label htmlFor="ngrok-ppat">Access Token (tùy chọn)</label><p>Token cùng tài khoản · quyền ngrok:limits:read. Không dùng API Key hoặc Authtoken.</p><Input id="ngrok-ppat" type="password" autoComplete="off" value={form.accessToken} disabled={saving||form.clearAccessToken} onChange={e=>update({accessToken:e.target.value})} placeholder={form.hasAccessToken?"Để trống giữ token hiện tại":"ngrok_pat_…"}/><button type="button" className="text-link link-button" onClick={()=>openLink("https://dashboard.ngrok.com/")}>Mở Dashboard · Access Tokens <ExternalLink size={13}/></button>{form.hasAccessToken&&<label className="checkbox-field"><input type="checkbox" checked={form.clearAccessToken} disabled={saving} onChange={e=>update({clearAccessToken:e.target.checked,accessToken:""})}/> Bỏ Access Token đã lưu</label>}</div>
     <div className="pkg-alert"><ShieldCheck size={16}/><span>Đổi Authtoken sẽ xóa Access Token cũ nếu không nhập token mới. Giữ OAuth bật. Đổi domain cần kết nối lại các ứng dụng AI.</span></div>
    </div><div className="modal-actions"><Button variant="secondary" className="btn btn-secondary" disabled={saving} onClick={()=>setForm(null)}>Hủy</Button><Button className="btn btn-primary" disabled={locked||!form.name.trim()||!form.domain.trim()||!form.id&&!form.authtoken.trim()} onClick={()=>void save()}>{saving?<LoaderCircle size={15} className="spin"/>:<KeyRound size={15}/>} Lưu cấu hình</Button></div></>}
   </DialogContent>
  </Dialog>
 </div>;
}
