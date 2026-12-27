//! Remotely-managed Cloudflare Tunnel; explicit provider selection and consent.
//! The token is stored using current-user DPAPI. No token in config, IPC or logs.
use super::*;
use std::io::Read;
use super::cloudflare_health::{Health, Phase, Outcome, Transition};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="lowercase")]
pub(super) enum TunnelProvider { #[default] Ngrok, Cloudflare }

#[derive(Serialize, Deserialize)]
pub(super) struct Credentials {
    pub(super) domain: String,
    pub(super) token: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all="camelCase")]
pub(super) struct View {
    domain: String,
    has_token: bool,
    error: Option<String>,
    connection_error: Option<String>,
    health_status: String,
    health_checking: bool,
    health_checked_seconds: Option<u64>,
    health_next_check_seconds: Option<u64>,
    setup_running:bool,
    setup_status:String,
    setup_verified:bool,
    setup_remaining_seconds:u64,
    setup_error:Option<String>,
}

pub(super) struct Run {
    pid: u32,
    instance: String,
    base: String,
    health: Health,
    error: Option<String>,
}

fn path(state:&AppState)->PathBuf{state.config_path.with_file_name("cloudflare.dpapi")}

fn domain(raw:&str)->AppResult<String>{
    let host=normalize_domain(raw).map_err(|_|"Nhập hostname Cloudflare hợp lệ, không gồm port/path.".to_string())?;
    let valid=!host.is_empty()&&host.len()<=253&&host.split('.').all(|s|!s.is_empty()&&s.len()<=63&&!s.starts_with('-')&&!s.ends_with('-'))
        &&host.rsplit('.').next().is_some_and(|s|s.bytes().any(|b|b.is_ascii_alphabetic()))
        &&!host.ends_with(".localhost")&&!host.ends_with(".local")&&!host.ends_with(".internal")
        &&!host.ends_with(".trycloudflare.com")&&host!="trycloudflare.com";
    if !valid{return Err("Dùng hostname đã được cấp trên Cloudflare, không dùng Quick Tunnel hoặc IP.".into());}
    Ok(host)
}

fn token(raw:&str)->AppResult<String>{
    let t=raw.trim();
    if t.len()<32||t.len()>8192||!t.bytes().all(|b|b.is_ascii_alphanumeric()||b"+/=_-.".contains(&b)){
        return Err("Tunnel Token không hợp lệ. Chỉ dán token, không dán câu lệnh.".into());
    }
    Ok(t.to_owned())
}

fn read_at(path:&Path)->AppResult<Option<Credentials>>{
    let raw=match fs::File::open(path){
        Ok(f)=>{let mut b=Vec::new();f.take(65537).read_to_end(&mut b).map_err(|_|"Không đọc được cấu hình Cloudflare")?;b},
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
        Err(_)=>return Err("Không đọc được cấu hình Cloudflare".into()),
    };
    if raw.len()>65536{return Err("Cấu hình Cloudflare quá lớn".into());}
    #[cfg(windows)] {
        let mut clear=secret_env::dpapi::convert(&raw,false).map_err(|_|"Không giải mã được Tunnel Token bằng DPAPI")?;
        let result=serde_json::from_slice::<Credentials>(&clear).map_err(|_|"Cấu hình Cloudflare không hợp lệ".to_string());
        clear.fill(0);
        let c=result?;
        if domain(&c.domain)?!=c.domain||token(&c.token)?!=c.token{return Err("Cấu hình Cloudflare không hợp lệ".into());}
        Ok(Some(c))
    }
    #[cfg(not(windows))] {let _=raw;Err("Cloudflare credential store chỉ hỗ trợ Windows".into())}
}

fn write_at(path:&Path,c:&Credentials)->AppResult<()>{
    #[cfg(windows)] {
        let mut clear=serde_json::to_vec(c).map_err(|_|"Không ghi được cấu hình Cloudflare")?;
        let raw=secret_env::dpapi::convert(&clear,true);clear.fill(0);
        let raw=raw.map_err(|_|"DPAPI không bảo vệ được Tunnel Token")?;
        let parent=path.parent().ok_or("Đường dẫn cấu hình không hợp lệ")?;
        fs::create_dir_all(parent).map_err(|_|"Không tạo được thư mục cấu hình")?;
        let tmp=parent.join(format!("cloudflare-{}.tmp",uuid::Uuid::new_v4()));
        let result=(||->AppResult<()>{
            let mut f=fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|_|"Không tạo được file tạm")?;
            f.write_all(&raw).and_then(|_|f.sync_all()).map_err(|_|"Không lưu được Tunnel Token")?;
            drop(f);secret_env::dpapi::replace_file(&tmp,path).map_err(|_|"Không thay thế được file cấu hình".into())
        })();
        let _=fs::remove_file(tmp);
        result
    }
    #[cfg(not(windows))] {let _=(path,c);Err("Cloudflare credential store chỉ hỗ trợ Windows".into())}
}

fn unlocked(state:&AppState)->AppResult<()>{
    let mut p=state.processes.lock().map_err(|_|"Không đọc được trạng thái Tunnel")?;
    if is_alive(&mut p.tunnel)||is_alive(&mut p.cloudflare_setup){return Err("Dừng Tunnel và connector thiết lập trước khi đổi cấu hình.".into());}
    Ok(())
}

#[tauri::command]
pub(super) fn set_tunnel_provider(state:State<'_,AppState>,provider:TunnelProvider)->AppResult<()>{
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    unlocked(&state)?;
    let mut cfg=state.config.lock().map_err(|_|"Không đọc được cấu hình")?;
    if provider==TunnelProvider::Cloudflare&&!cfg.oauth_enabled{return Err("Bật OAuth trước khi chọn Cloudflare.".into());}
    let mut next=cfg.clone();next.tunnel_provider=provider;
    persist(&state,&next)?;*cfg=next;
    if let Ok(mut e)=state.ngrok_error.lock(){*e=None;}
    reset(&state);
    clear_setup(&state);
    Ok(())
}

#[tauri::command]
pub(super) fn save_cloudflare(state:State<'_,AppState>,hostname:String,tunnel_token:String)->AppResult<()>{
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    unlocked(&state)?;
    let domain=domain(&hostname)?;
    let token=if tunnel_token.trim().is_empty(){read_at(&path(&state))?.map(|c|c.token).ok_or("Nhập Tunnel Token.")?}
        else{token(&tunnel_token)?};
    write_at(&path(&state),&Credentials{domain,token})?;
    reset(&state);clear_setup(&state);Ok(())
}

pub(super) fn credentials(state:&AppState)->AppResult<Credentials>{
    read_at(&path(state))?.ok_or_else(||"Chưa cấu hình domain và Tunnel Token Cloudflare.".into())
}
pub(super) fn local(cfg:&AppConfig)->PathBuf{tool_dir(cfg,"cloudflared").join("cloudflared.exe")}
pub(super) fn program(cfg:&AppConfig)->String{
    let p=local(cfg);if p.is_file(){return path_string(p);}
    which("cloudflared").map(path_string).unwrap_or_else(||"cloudflared".into())
}
pub(super) fn tool(cfg:&AppConfig)->ToolStatus{
    let exe=program(cfg);
    let ver=version(&exe,"--version");
    ToolStatus{name:"cloudflared".into(),id:"cloudflared".into(),installed:ver.is_some(),source:if ver.is_none(){""}else if local(cfg).is_file(){"portable"}else{"system"}.into(),detail:String::new(),version:ver.unwrap_or_default(),path:exe,dir:path_string(tool_dir(cfg,"cloudflared"))}
}
pub(super) fn view(state:&AppState)->View{
    let mut v=match read_at(&path(state)){
        Ok(Some(c))=>View{domain:c.domain,has_token:true,..View::default()},
        Ok(None)=>View::default(),
        Err(e)=>View{error:Some(e),..View::default()},
    };
    v.health_status="idle".into();
    if let Ok(run)=state.cloudflare_run.lock(){
        if let Some(r)=run.as_ref(){
            let now=Instant::now();
            v.connection_error=r.error.clone();
            v.health_status=r.health.phase.label().into();
            v.health_checking=r.health.checking||r.health.queued;
            v.health_checked_seconds=r.health.checked.map(|t|now.saturating_duration_since(t).as_secs());
            if r.health.phase!=Phase::Stopped&&!v.health_checking{
                v.health_next_check_seconds=Some(r.health.next.saturating_duration_since(now).as_secs());
            }
        }
    }
    if let Ok(setup)=state.cloudflare_setup.lock(){
        if let Some(r)=setup.as_ref(){
            v.setup_running=r.active;
            v.setup_status=r.status.into();
            v.setup_verified=r.verified;
            v.setup_remaining_seconds=if r.active{SETUP_TTL.saturating_sub(r.started.elapsed()).as_secs()}else{0};
            v.setup_error=r.error.clone();
        }
    }
    v
}
pub(super) fn reset(state:&AppState){
    if let Ok(mut run)=state.cloudflare_run.lock(){*run=None;}
}
/// Why the tunnel is not reachable, or why its saved settings cannot be used.
pub(super) fn problem(state:&AppState)->Option<String>{let v=view(state);v.connection_error.or(v.error)}
pub(super) fn public_base(state:&AppState)->Option<String>{
    state.cloudflare_run.lock().ok()?.as_ref().filter(|r|r.health.fresh(Instant::now())).map(|r|r.base.clone())
}

/// Prepare a remotely managed connector, ignoring any default local ingress config.
/// No public endpoint is started by this function.
pub(super) fn command(state:&AppState,cfg:&AppConfig,c:&Credentials)->AppResult<Command>{
    let config=state.config_path.with_file_name("cloudflare-agent.yml");
    fs::write(&config,"{}\n").map_err(|_|"Không tạo được cấu hình agent Cloudflare")?;
    let mut cmd=windows_command(&program(cfg));
    cmd.arg("tunnel").arg("--config").arg(config)
        .args(["--loglevel","info","--metrics","127.0.0.1:0","run"])
        .env_remove("TUNNEL_TOKEN_FILE").env_remove("TUNNEL_CONFIG")
        .env_remove("TUNNEL_URL").env_remove("TUNNEL_HOSTNAME").env_remove("TUNNEL_ORIGIN_CERT")
        .env_remove("TUNNEL_METRICS").env_remove("TUNNEL_LOGLEVEL")
        .env_remove("TUNNEL_LOGFILE").env_remove("TUNNEL_LOG_DIRECTORY").env_remove("TUNNEL_PIDFILE")
        .env("TUNNEL_TOKEN",&c.token);
    Ok(cmd)
}

/// No raw connector logs: cloudflared can emit tokens, headers or other routing details.
pub(super) fn stream<R:Read+Send+'static>(app:AppHandle,reader:R){
    thread::spawn(move||{
        for line in BufReader::new(reader).lines().map_while(Result::ok){
            if line.contains("Registered tunnel connection"){emit_log(&app,"Cloudflare","Đã kết nối Cloudflare edge.");}
            else if line.contains("Updated to new configuration"){emit_log(&app,"Cloudflare","Đã nhận cấu hình route từ Cloudflare.");}
            else if line.contains("ERR")||line.contains("FTL"){
                emit_log(&app,"Cloudflare","Agent báo lỗi. Kiểm tra token, mạng và Cloudflare Dashboard.");
            }
        }
    });
}

/// Confirm the public hostname reaches this particular OAuth proxy, then
/// confirm the real MCP path challenges unauthenticated clients. No tool calls.
fn probe(base:&str,instance:&str,slug:&str,marker:&oauth::HealthProbe)->Result<(),(String,bool)>{
    let agent=ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(5)).build();
    let metadata=format!("{base}/.well-known/oauth-authorization-server");
    let response=agent.get(&metadata).set("Cache-Control","no-cache").set(oauth::HEALTH_PROBE_HEADER,marker.header_value()).call()
        .map_err(|_|("Chưa truy cập được OAuth qua HTTPS. Kiểm tra DNS, route và Cloudflare Access.".into(),false))?;
    if response.header("X-MCP-Tunnel-Instance")!=Some(instance){return Err(("Domain chưa trỏ đúng OAuth Proxy của ứng dụng.".into(),true));}
    let v:Value=serde_json::from_reader(response.into_reader().take(65536)).map_err(|_|("OAuth metadata không hợp lệ.".into(),true))?;
    let token_endpoint=format!("{base}/oauth/token");
    if v["issuer"].as_str()!=Some(base)||v["token_endpoint"].as_str()!=Some(token_endpoint.as_str()){
        return Err(("OAuth issuer không khớp domain Cloudflare.".into(),true));
    }
    let resource=format!("{base}/{slug}/mcp");
    let expected=format!("{base}/.well-known/oauth-protected-resource/{slug}/mcp");
    match agent.get(&resource).set("Accept","application/json, text/event-stream").set("Cache-Control","no-cache").set(oauth::HEALTH_PROBE_HEADER,marker.header_value()).call(){
        Err(ureq::Error::Status(401,res)) if res.header("WWW-Authenticate").is_some_and(|h|h.starts_with("Bearer ")&&h.contains(&format!("resource_metadata=\"{expected}\"")))=>Ok(()),
        Ok(_)=>Err(("Endpoint MCP không yêu cầu OAuth. Kiểm tra route trước khi mở lại Tunnel.".into(),true)),
        Err(ureq::Error::Status(401,_))=>Err(("OAuth challenge không khớp domain.".into(),true)),
        _=>Err(("Endpoint MCP chưa trả về OAuth challenge đúng. Kiểm tra route, Access hoặc cache.".into(),false)),
    }
}

#[tauri::command]
pub(super) fn check_cloudflare_health(state:State<'_,AppState>)->AppResult<()>{
    let mut p=state.processes.lock().map_err(|_|"Không đọc được trạng thái Tunnel")?;
    if !is_alive(&mut p.tunnel){return Err("Cloudflare Tunnel chưa chạy.".into());}
    let pid=p.tunnel.as_ref().map(|c|c.id()).ok_or("Cloudflare Tunnel chưa chạy.")?;
    let mut run=state.cloudflare_run.lock().map_err(|_|"Không đọc được Health Check")?;
    let r=run.as_mut().filter(|r|r.pid==pid&&r.health.phase!=Phase::Stopped).ok_or("Cloudflare Tunnel chưa sẵn sàng.")?;
    if !r.health.request(Instant::now()){return Err("Đang có một lượt Health Check.".into());}
    Ok(())
}

pub(super) fn monitor(app:AppHandle,pid:u32,instance:String,base:String,slug:String,marker:oauth::HealthProbe){
    let state=app.state::<AppState>();
    if let Ok(mut run)=state.cloudflare_run.lock(){
        *run=Some(Run{pid,instance:instance.clone(),base:base.clone(),health:Health::new(Instant::now()),error:None});
    }else{return;}
    drop(state);
    thread::spawn(move||{
        loop{
            // Check local process liveness without a public HTTP request. Always use
            // processes -> run lock ordering; never hold either lock during HTTPS.
            let Some(state)=app.try_state::<AppState>()else{return;};
            let due={
                let Ok(mut p)=state.processes.lock()else{return;};
                let Ok(mut run)=state.cloudflare_run.lock()else{return;};
                let Some(r)=run.as_mut().filter(|r|r.pid==pid&&r.instance==instance)else{return;};
                if r.health.phase==Phase::Stopped{return;}
                let alive=p.tunnel.as_ref().is_some_and(|c|c.id()==pid)&&is_alive(&mut p.tunnel);
                if !alive{
                    r.health.stop();
                    r.error=Some("Cloudflared đã dừng. Kiểm tra token và nhật ký.".into());
                    emit_log(&app,"Health Check","Cloudflare connector đã dừng.");
                    return;
                }
                r.health.begin(Instant::now())
            };
            if !due{
                drop(state);
                thread::sleep(Duration::from_secs(1));
                continue;
            }
            let result=probe(&base,&instance,&slug,&marker);
            let outcome=match &result{Ok(())=>Outcome::Healthy,Err((_,true))=>Outcome::Unsafe,Err(_)=>Outcome::Retry};
            let message=result.err().map(|(m,_)|m);
            let Ok(mut p)=state.processes.lock()else{return;};
            let Ok(mut run)=state.cloudflare_run.lock()else{return;};
            let Some(r)=run.as_mut().filter(|r|r.pid==pid&&r.instance==instance)else{return;};
            if r.health.phase==Phase::Stopped{return;}
            if !p.tunnel.as_ref().is_some_and(|c|c.id()==pid)||!is_alive(&mut p.tunnel){
                r.health.stop();
                r.error=Some("Cloudflared đã dừng.".into());
                emit_log(&app,"Health Check","Cloudflare connector đã dừng.");
                return;
            }
            let transition=r.health.finish(Instant::now(),outcome);
            r.error=message.clone();
            match transition{
                Transition::Ready=>emit_log(&app,"Health Check","Cloudflare Online · HTTPS / OAuth Protection OK. Kiểm tra mỗi 60 giây."),
                Transition::Restored=>emit_log(&app,"Health Check","Cloudflare đã khôi phục · OAuth Protection OK."),
                Transition::Lost=>emit_log(&app,"Health Check",format!("Mất kết nối Cloudflare. Thử lại mỗi 5 giây. {}",message.as_deref().unwrap_or(""))),
                Transition::InitialFailure=>emit_log(&app,"Health Check",format!("Đang chờ xác minh Cloudflare. Thử lại mỗi 5 giây. {}",message.as_deref().unwrap_or(""))),
                Transition::Stopped=>{
                    r.error=Some(format!("Đã dừng Tunnel vì chưa xác minh được OAuth. {}",message.as_deref().unwrap_or("")));
                    // Retain the previous fail-closed policy and stop only our run.
                    drop(run);
                    kill_child(&mut p.tunnel);
                    stop_proxy(&state);
                    emit_log(&app,"Health Check","Đã dừng Cloudflare: kiểm tra bảo mật không đạt hoặc đã hết số lần thử.");
                    return;
                }
                Transition::Unchanged=>{}
            }
            drop(run);drop(p);drop(state);
            thread::sleep(Duration::from_secs(1));
        }
    });
}

// A separate, bounded connector session for Dashboard's "Install and run"
// step. This does not start Gateway/OAuth or make a public MCP URL ready.
const SETUP_TTL:Duration=Duration::from_secs(600);
const SETUP_CONNECT_TIMEOUT:Duration=Duration::from_secs(90);

pub(super) struct SetupRun {
    instance:String,
    pid:u32,
    started:Instant,
    active:bool,
    connected:bool,
    verified:bool,
    status:&'static str,
    error:Option<String>,
}

enum SetupEvent { Metrics(u16), CredentialRejected }

fn metrics_port(line:&str)->Option<u16>{
    let tail=line.split_once("Starting metrics server on 127.0.0.1:")?.1;
    let (port,_)=tail.split_once("/metrics")?;
    port.parse::<u16>().ok().filter(|p|*p!=0)
}
fn ready_body(body:&Value)->bool{
    body["status"].as_u64()==Some(200)&&
        body["readyConnections"].as_u64().is_some_and(|n|n>0)&&
        body["connectorId"].as_str().is_some_and(|id|uuid::Uuid::parse_str(id).is_ok())
}
fn connector_ready(port:u16)->bool{
    let agent=ureq::AgentBuilder::new().redirects(0).try_proxy_from_env(false).timeout(Duration::from_secs(2)).build();
    let url=format!("http://127.0.0.1:{port}/ready");
    agent.get(&url).call().ok().filter(|r|r.status()==200)
        .and_then(|r|serde_json::from_reader::<_,Value>(r.into_reader().take(4096)).ok())
        .is_some_and(|v|ready_body(&v))
}
fn setup_stream<R:Read+Send+'static>(app:AppHandle,reader:R,tx:mpsc::Sender<SetupEvent>){
    thread::spawn(move||{
        for line in BufReader::new(reader).lines().map_while(Result::ok){
            if let Some(port)=metrics_port(&line){let _=tx.send(SetupEvent::Metrics(port));}
            let lower=line.to_ascii_lowercase();
            if lower.contains("invalid tunnel token")||lower.contains("failed to parse token")||
                lower.contains("invalid token")||lower.contains("unauthorized")||
                lower.contains("authentication failed"){
                let _=tx.send(SetupEvent::CredentialRejected);
            }
            // Never publish the raw connector output, token or metrics address.
            if line.contains("Registered tunnel connection"){emit_log(&app,"Cloudflare","Connector thiết lập đã đăng ký kết nối Edge.");}
            else if line.contains("ERR")||line.contains("FTL"){emit_log(&app,"Cloudflare","Connector thiết lập báo lỗi. Kiểm tra token và mạng.");}
        }
    });
}

pub(super) fn stop_setup_locked(state:&AppState,processes:&mut Processes){
    kill_child(&mut processes.cloudflare_setup);
    if let Ok(mut setup)=state.cloudflare_setup.lock(){
        if let Some(r)=setup.as_mut().filter(|r|r.active){
            r.active=false;r.connected=false;r.status="stopped";r.error=None;
        }
    }
}
fn clear_setup(state:&AppState){
    if let Ok(mut setup)=state.cloudflare_setup.lock(){*setup=None;}
}

#[tauri::command]
pub(super) async fn start_cloudflare_setup(app:AppHandle,consent:bool)->AppResult<()>{
    tauri::async_runtime::spawn_blocking(move||start_setup_sync(app.clone(),app.state::<AppState>(),consent))
        .await.map_err(|_|"Không khởi động được kiểm tra Cloudflare".to_string())?
}
fn start_setup_sync(app:AppHandle,state:State<'_,AppState>,consent:bool)->AppResult<()>{
    if !consent{return Err("Cần xác nhận Tunnel riêng chỉ dành cho MCP.".into());}
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    let cfg=state.config.lock().map_err(|_|"Không đọc được cấu hình")?.clone();
    if cfg.tunnel_provider!=TunnelProvider::Cloudflare||!cfg.oauth_enabled{
        return Err("Chọn Cloudflare và bật OAuth trước.".into());
    }
    let mut p=state.processes.lock().map_err(|_|"Không đọc được trạng thái Tunnel")?;
    if is_alive(&mut p.gateway)||is_alive(&mut p.tunnel){
        return Err("Dừng Gateway và Tunnel trước khi kết nối thiết lập.".into());
    }
    if is_alive(&mut p.cloudflare_setup){return Err("Connector thiết lập đang chạy.".into());}
    if state.proxy.lock().map_err(|_|"Không đọc được OAuth Proxy")?.is_some()||
        gateway_port_ready(cfg.gateway_port)||gateway_port_ready(cfg.oauth_port){
        return Err("Gateway hoặc OAuth port còn được sử dụng. Hãy dừng dịch vụ trước khi kiểm tra.".into());
    }
    let c=credentials(&state)?;
    if version(&program(&cfg),"--version").is_none(){return Err("Chưa cài cloudflared.".into());}
    let mut cmd=command(&state,&cfg,&c)?;
    // command() uses an ephemeral loopback metrics port; actual port comes
    // from this child's own metrics-server log line.
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child=ManagedChild::spawn(&mut cmd).map_err(|_|"Không chạy được cloudflared.")?;
    let pid=child.id();
    let instance=uuid::Uuid::new_v4().to_string();
    let (tx,rx)=mpsc::channel();
    if let Some(stdout)=child.stdout.take(){setup_stream(app.clone(),stdout,tx.clone());}
    if let Some(stderr)=child.stderr.take(){setup_stream(app.clone(),stderr,tx);}
    p.cloudflare_setup=Some(child);
    match state.cloudflare_setup.lock(){
        Ok(mut setup)=>*setup=Some(SetupRun{instance:instance.clone(),pid,started:Instant::now(),active:true,connected:false,verified:false,status:"connecting",error:None}),
        Err(_)=>{kill_child(&mut p.cloudflare_setup);return Err("Không lưu được trạng thái thiết lập.".into());}
    }
    drop(p);
    emit_log(&app,"Cloudflare","Đang kiểm tra kết nối Edge. Gateway chưa được mở.");
    let worker_app=app.clone();
    if thread::Builder::new().name("cloudflare-setup".into()).spawn(move||monitor_setup(worker_app,pid,instance,rx)).is_err(){
        let mut p=state.processes.lock().map_err(|_|"Không đọc được trạng thái Tunnel")?;
        stop_setup_locked(&state,&mut p);
        return Err("Không tạo được worker kiểm tra Cloudflare.".into());
    }
    Ok(())
}

#[tauri::command]
pub(super) fn stop_cloudflare_setup(app:AppHandle,state:State<'_,AppState>)->AppResult<()>{
    let mut p=state.processes.lock().map_err(|_|"Không đọc được trạng thái Tunnel")?;
    stop_setup_locked(&state,&mut p);
    emit_log(&app,"Cloudflare","Đã dừng connector thiết lập.");
    Ok(())
}

fn monitor_setup(app:AppHandle,pid:u32,instance:String,rx:mpsc::Receiver<SetupEvent>){
    let mut port=None;
    let mut credential_rejected=false;
    loop {
        for event in rx.try_iter(){
            match event{SetupEvent::Metrics(p)=>port=Some(p),SetupEvent::CredentialRejected=>credential_rejected=true}
        }
        let Some(state)=app.try_state::<AppState>()else{return;};
        // Never hold the process/status mutex while making an HTTP request.
        let connected=port.is_some_and(connector_ready);
        let Ok(mut processes)=state.processes.lock()else{return;};
        let Ok(mut setup)=state.cloudflare_setup.lock()else{return;};
        let Some(r)=setup.as_mut().filter(|r|r.active&&r.pid==pid&&r.instance==instance)else{return;};
        let alive=processes.cloudflare_setup.as_ref().is_some_and(|c|c.id()==pid)&&is_alive(&mut processes.cloudflare_setup);
        let elapsed=r.started.elapsed();
        if !alive||elapsed>=SETUP_TTL||(!r.verified&&elapsed>=SETUP_CONNECT_TIMEOUT){
            if alive{kill_child(&mut processes.cloudflare_setup);}
            r.active=false;r.connected=false;
            if elapsed>=SETUP_TTL{
                r.status="expired";r.error=None;
                emit_log(&app,"Cloudflare","Hết 10 phút; đã dừng connector thiết lập.");
            }else{
                r.status="failed";
                r.error=Some(if credential_rejected{"Cloudflare từ chối xác thực. Kiểm tra Tunnel Token.".into()}
                    else if !alive{"Cloudflared đã dừng. Kiểm tra token và nhật ký.".into()}
                    else{"Không kết nối được Edge sau 90 giây. Kiểm tra token, Internet và cổng 7844.".into()});
            }
            return;
        }
        if connected&&!r.connected{emit_log(&app,"Cloudflare","Đã xác minh kết nối Edge qua /ready. Có thể bấm Continue trên Dashboard.");}
        r.connected=connected;
        r.verified|=connected;
        r.status=if connected{"connected"}else if r.verified{"disconnected"}else{"connecting"};
        r.error=None;
        drop(setup);drop(processes);drop(state);
        thread::sleep(Duration::from_millis(1200));
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn setup_metrics_and_readiness(){
        assert_eq!(metrics_port("INF Starting metrics server on 127.0.0.1:23917/metrics"),Some(23917));
        assert_eq!(metrics_port("INF Starting metrics server on 0.0.0.0:23917/metrics"),None);
        assert_eq!(metrics_port("INF Starting metrics server on 127.0.0.1:0/metrics"),None);
        assert!(ready_body(&json!({"status":200,"readyConnections":4,"connectorId":"71c79e6a-4b27-4c67-beb7-5b98de8c737c"})));
        assert!(!ready_body(&json!({"status":200,"readyConnections":0,"connectorId":"71c79e6a-4b27-4c67-beb7-5b98de8c737c"})));
        assert!(!ready_body(&json!({"status":200,"readyConnections":2})));
    }
    #[test]fn validates_hostname_and_token(){
        assert_eq!(domain("https://MCP.example.com/").unwrap(),"mcp.example.com");
        for h in ["","127.0.0.1","a..example.com","a-.example.com","a.trycloudflare.com","example.com:8001","a.example.com/mcp"]{assert!(domain(h).is_err(),"{h}");}
        assert!(token("cloudflared tunnel run --token abc").is_err());
        assert!(token(&"a".repeat(40)).is_ok());
    }
}
