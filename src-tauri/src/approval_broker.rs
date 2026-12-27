//! Private, local request channel from scoped MCP workers to the desktop UI.
//! Only the trusted main webview can decide a request. The socket accepts requests, not decisions.
use super::*;
use std::io::Read;
use std::net::{Ipv4Addr,SocketAddrV4};
const MAX_PACKET:u64=16*1024;
const APPROVAL_TTL:Duration=Duration::from_secs(60);
const ARM_DELAY:Duration=Duration::from_millis(1500);
const KEY_ENV:&str="MCP_TM_APPROVAL_KEY";
const PORT_ENV:&str="MCP_TM_APPROVAL_PORT";

#[derive(Clone,Serialize,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct Request { key:String,id:String,command:String,workdir:String,timeout_ms:u64 }

#[derive(Clone,Serialize)]
#[serde(rename_all="camelCase")]
pub(super) struct PendingView {
    id:String,profile:String,command:String,workdir:String,timeout_ms:u64,remaining_ms:u64,
}
struct Pending {
    view:PendingView,
    since:Instant,
    socket:TcpStream,
}
impl Pending {
    fn reply(mut self,allow:bool)->AppResult<()> {
        writeln!(self.socket,"{}",json!({"id":self.view.id,"allow":allow})).map_err(|_|"Phiên MCP đã đóng".to_string())
    }
}
#[derive(Default)]
struct Inner { stopped:bool,pending:Option<Pending> }

pub(super) struct Broker {
    state:Arc<Mutex<Inner>>,
    port:u16,
    credentials:HashMap<String,String>, // profile id -> ephemeral request capability
}
impl Broker {
    pub(super) fn start(app:AppHandle,profiles:Vec<(String,String)>)->AppResult<Self>{
        let listener=TcpListener::bind((Ipv4Addr::LOCALHOST,0)).map_err(|_|"Không mở được kênh phê duyệt cục bộ")?;
        listener.set_nonblocking(true).map_err(|_|"Không thiết lập được kênh phê duyệt")?;
        let port=listener.local_addr().map_err(|_|"Không đọc được cổng phê duyệt")?.port();
        let mut credentials=HashMap::new();
        let mut names=HashMap::new();
        for (id,name) in profiles {
            let key=format!("{}{}",uuid::Uuid::new_v4().simple(),uuid::Uuid::new_v4().simple());
            let safe_name:String=name.chars().filter(|c|folder_access::terminal_approval::safe_display(&c.to_string())&&!c.is_control()).take(80).collect();
            credentials.insert(id,key.clone());names.insert(key,safe_name);
        }
        let state=Arc::new(Mutex::new(Inner::default()));
        let shared=Arc::clone(&state);
        thread::Builder::new().name("terminal-approval-ui".into()).spawn(move||{
            loop {
                {
                    let Ok(mut st)=shared.lock()else{break;};
                    if st.stopped{break;}
                    if st.pending.as_ref().is_some_and(|p|p.since.elapsed()>=APPROVAL_TTL){
                        if let Some(p)=st.pending.take(){let _=p.reply(false);}
                    }
                }
                match listener.accept(){
                    Ok((mut socket,_))=>{
                        if socket.set_nonblocking(false).is_err(){continue;}
                        let _=socket.set_read_timeout(Some(Duration::from_secs(2)));
                        let _=socket.set_write_timeout(Some(Duration::from_secs(1)));
                        let req=read_request(&mut socket);
                        let Ok(req)=req else{continue;};
                        let Some(profile)=names.get(&req.key)else{continue;};
                        if uuid::Uuid::parse_str(&req.id).is_err()||!(1000..=120_000).contains(&req.timeout_ms)||
                            folder_access::terminal_approval::validate_command(&req.command).is_err()||
                            req.workdir.is_empty()||req.workdir.encode_utf16().count()>500||req.workdir.contains('\n')||
                            !folder_access::terminal_approval::safe_display(&req.workdir){
                            continue;
                        }
                        let pending=Pending{view:PendingView{id:req.id,profile:profile.clone(),command:req.command,workdir:req.workdir,timeout_ms:req.timeout_ms,remaining_ms:60_000},since:Instant::now(),socket};
                        let accepted=if let Ok(mut st)=shared.lock(){
                            if st.stopped||st.pending.is_some(){let _=pending.reply(false);false}
                            else{st.pending=Some(pending);true}
                        }else{false};
                        if accepted{
                            // Never put command text, capability or decision in an event or log.
                            let _=app.emit("terminal-request",());
                            if let Some(w)=app.get_webview_window("main"){
                                let _=w.unminimize();let _=w.show();let _=w.set_focus();
                                let _=w.request_user_attention(Some(tauri::UserAttentionType::Critical));
                            }
                        }
                    }
                    Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>thread::sleep(Duration::from_millis(75)),
                    Err(_)=>break,
                }
            }
            if let Ok(mut st)=shared.lock(){st.stopped=true;if let Some(p)=st.pending.take(){let _=p.reply(false);}}
        }).map_err(|_|"Không mở được worker phê duyệt".to_string())?;
        Ok(Self{state,port,credentials})
    }
    pub(super) fn environment(&self,id:&str)->AppResult<(Value,String)>{
        let key=self.credentials.get(id).ok_or("Không có quyền gửi yêu cầu Terminal")?.clone();
        let mut env=Map::new();env.insert(KEY_ENV.into(),json!(&key));env.insert(PORT_ENV.into(),json!(self.port.to_string()));
        Ok((Value::Object(env),key))
    }
    /// Only that something waits; the request itself is for the main window.
    pub(super) fn waiting(&self)->bool{self.pending().is_some()}
    fn pending(&self)->Option<PendingView>{
        let state=self.state.lock().ok()?;
        if state.stopped{return None;}
        let p=state.pending.as_ref()?;
        let left=APPROVAL_TTL.saturating_sub(p.since.elapsed()).as_millis() as u64;
        if left==0{return None;}
        let mut view=p.view.clone();view.remaining_ms=left;Some(view)
    }
    fn decide(&self,id:&str,allow:bool)->AppResult<()>{
        let mut state=self.state.lock().map_err(|_|"Không đọc được yêu cầu phê duyệt")?;
        if state.stopped{return Err("Kênh phê duyệt đã đóng.".into());}
        let p=state.pending.as_ref().filter(|p|p.view.id==id).ok_or("Yêu cầu đã hết hạn hoặc không tồn tại.")?;
        if p.since.elapsed()>=APPROVAL_TTL{if let Some(p)=state.pending.take(){let _=p.reply(false);}return Err("Yêu cầu đã hết hạn.".into());}
        if allow&&p.since.elapsed()<ARM_DELAY{return Err("Hãy đọc toàn bộ câu lệnh trước khi duyệt.".into());}
        state.pending.take().ok_or("Yêu cầu đã kết thúc")?.reply(allow)
    }
    pub(super) fn cancel_pending(&self){
        if let Ok(mut state)=self.state.lock(){if let Some(p)=state.pending.take(){let _=p.reply(false);}}
    }
}
impl Drop for Broker{
    fn drop(&mut self){
        if let Ok(mut state)=self.state.lock(){state.stopped=true;if let Some(p)=state.pending.take(){let _=p.reply(false);}}
    }
}
fn read_request(socket:&mut TcpStream)->AppResult<Request>{
    let mut line=Vec::new();
    BufReader::new(socket.take(MAX_PACKET+1)).read_until(b'\n',&mut line).map_err(|_|"Không đọc được yêu cầu")?;
    if line.len() as u64>MAX_PACKET||line.last()!=Some(&b'\n'){return Err("Yêu cầu không hợp lệ".into());}
    serde_json::from_slice(&line).map_err(|_|"Yêu cầu không hợp lệ".into())
}
#[derive(Clone)]
pub(super) struct Client { key:String,port:u16 }
impl Client {
    pub(super) fn from_env()->Option<Self>{
        let key=std::env::var(KEY_ENV).ok();
        let port=std::env::var(PORT_ENV).ok().and_then(|p|p.parse::<u16>().ok());
        // Scoped worker reads its capability once; never pass it to approved child shells.
        std::env::remove_var(KEY_ENV);std::env::remove_var(PORT_ENV);
        let key=key.filter(|k|k.len()==64&&k.bytes().all(|b|b.is_ascii_hexdigit()))?;
        Some(Self{key,port:port.filter(|p|*p!=0)?})
    }
    pub(super) fn approve(&self,id:&str,dir:&str,command:&str,timeout_ms:u64)->bool{
        let started=Instant::now();
        let result=(||->AppResult<bool>{
            let addr=SocketAddrV4::new(Ipv4Addr::LOCALHOST,self.port);
            let mut socket=TcpStream::connect_timeout(&addr.into(),Duration::from_secs(2)).map_err(|_|"Không kết nối được ứng dụng")?;
            socket.set_write_timeout(Some(Duration::from_secs(2))).map_err(|_|"Không thiết lập được kênh phê duyệt")?;
            socket.set_read_timeout(Some(APPROVAL_TTL)).map_err(|_|"Không thiết lập được thời hạn")?;
            let req=Request{key:self.key.clone(),id:id.into(),command:command.into(),workdir:dir.into(),timeout_ms};
            let line=serde_json::to_string(&req).map_err(|_|"Không tạo được yêu cầu")?;
            if line.len() as u64>=MAX_PACKET{return Ok(false);}
            writeln!(socket,"{line}").map_err(|_|"Không gửi được yêu cầu")?;
            let mut response=Vec::new();
            BufReader::new(socket.take(1024)).read_until(b'\n',&mut response).map_err(|_|"Không nhận được quyết định")?;
            if response.last()!=Some(&b'\n'){return Ok(false);}
            let v:Value=serde_json::from_slice(&response).map_err(|_|"Quyết định không hợp lệ")?;
            Ok(v["id"].as_str()==Some(id)&&v["allow"].as_bool()==Some(true)&&started.elapsed()<APPROVAL_TTL)
        })();
        result.unwrap_or(false)
    }
}

#[tauri::command]
pub(super) fn terminal_pending(window:tauri::WebviewWindow,state:State<'_,AppState>)->AppResult<Option<PendingView>>{
    if window.label()!="main"{return Err("Chỉ cửa sổ chính được xem yêu cầu.".into());}
    let mut processes=state.processes.lock().map_err(|_|"Không đọc được Gateway")?;
    if !is_alive(&mut processes.gateway){processes.approval.take();return Ok(None);}
    Ok(processes.approval.as_ref().and_then(Broker::pending))
}
#[tauri::command]
pub(super) fn terminal_decide(window:tauri::WebviewWindow,state:State<'_,AppState>,id:String,allow:bool)->AppResult<()>{
    if window.label()!="main"{return Err("Chỉ cửa sổ chính được phê duyệt.".into());}
    let mut processes=state.processes.lock().map_err(|_|"Không đọc được Gateway")?;
    if !is_alive(&mut processes.gateway){processes.approval.take();return Err("Gateway đã dừng.".into());}
    processes.approval.as_ref().ok_or("Kênh phê duyệt chưa hoạt động")?.decide(&id,allow)
}
