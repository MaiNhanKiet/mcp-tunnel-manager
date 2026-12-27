//! Local ngrok credential status and optional isolated authentication test.
//! Never return/log raw credential or command output.
use super::*;
use std::io::Read;

#[derive(Clone,Debug,Serialize)]
#[serde(rename_all="camelCase")]
pub(crate) struct AuthStatus{
    pub state:String,
    pub configured:bool,
    pub source:String,
    pub message:String,
    pub code:Option<String>,
}
impl AuthStatus{
    fn new(state:&str,configured:bool,source:&str,message:impl Into<String>)->Self{
        Self{state:state.into(),configured,source:source.into(),message:message.into(),code:None}
    }
    fn with_code(mut self,code:&str)->Self{self.code=Some(code.into());self}
}
struct LocalAuth{token:String,source:&'static str}
fn env_token()->Option<String>{
    std::env::var("NGROK_AUTHTOKEN").ok().filter(|s|!s.is_empty())
}
fn token_from_yaml(raw:&[u8])->AppResult<Option<String>>{
    let value:serde_json::Value=serde_yaml_ng::from_slice(raw).map_err(|_|"Không đọc được định dạng YAML của ngrok")?;
    let version=value.get("version").and_then(|v|v.as_str().map(str::to_owned).or_else(||v.as_i64().map(|n|n.to_string())));
    let token=match version.as_deref(){
        Some("3")=>value.get("agent").and_then(|v|v.get("authtoken")),
        Some("2")|Some("1")|None=>value.get("authtoken"),
        _=>return Err("Phiên bản cấu hình ngrok chưa được hỗ trợ".into()),
    };
    match token{
        None|Some(Value::Null)=>Ok(None),
        Some(Value::String(s)) if s.trim().is_empty()=>Ok(None),
        Some(Value::String(s))=>Ok(Some(s.clone())),
        _=>Err("Authtoken trong YAML không phải chuỗi".into()),
    }
}
fn configured_token(cfg:&AppConfig)->Result<LocalAuth,AuthStatus>{
    let exe=ngrok_program(cfg);
    if version(&exe,"version").is_none(){
        return Err(AuthStatus::new("not_installed",false,"","Chưa cài ngrok hoặc không chạy được CLI."));
    }
    let env=env_token();
    let result=windows_command(&exe).args(["config","check"]).stdin(Stdio::null()).output();
    let output=match result{
        Ok(o)=>o,
        Err(_)=>return Err(AuthStatus::new("unknown",env.is_some(),"","Không chạy được ngrok config check.")),
    };
    if !output.status.success(){
        let default=std::env::var_os("LOCALAPPDATA").map(|d|PathBuf::from(d).join("ngrok/ngrok.yml"));
        let legacy=std::env::var_os("USERPROFILE").map(|d|PathBuf::from(d).join(".ngrok2/ngrok.yml"));
        let missing=default.as_ref().is_some_and(|p|!p.exists())&&legacy.as_ref().is_none_or(|p|!p.exists());
        if missing&&env.is_none(){
            return Err(AuthStatus::new("missing",false,"","Chưa tìm thấy file cấu hình ngrok. Dán Authtoken để bắt đầu."));
        }
        return Err(AuthStatus::new("config_error",env.is_some(),if env.is_some(){"environment"}else{"file"},"ngrok config check thất bại. Kiểm tra file YAML hoặc cài lại ngrok."));
    }
    if let Some(token)=env{return Ok(LocalAuth{token,source:"environment"});}
    let stdout=String::from_utf8_lossy(&output.stdout);
    let stderr=String::from_utf8_lossy(&output.stderr);
    let path=stdout.lines().chain(stderr.lines()).find_map(|line|line.trim().strip_prefix("Valid configuration file at ").map(str::trim));
    let Some(path)=path else{return Err(AuthStatus::new("unknown",false,"","Không xác định được file cấu hình mà ngrok đang dùng."));};
    let path=PathBuf::from(path.trim_matches('"'));
    if !path.is_absolute(){return Err(AuthStatus::new("unknown",false,"","CLI không trả đường dẫn cấu hình tuyệt đối."));}
    let mut raw=Vec::new();
    if fs::File::open(path).and_then(|f|f.take(1024*1024+1).read_to_end(&mut raw)).is_err()||raw.len()>1024*1024{
        return Err(AuthStatus::new("unknown",false,"","Không đọc được file cấu hình ngrok."));
    }
    let parsed=token_from_yaml(&raw);raw.fill(0);
    match parsed{
        Ok(Some(token))=>Ok(LocalAuth{token,source:"file"}),
        Ok(None)=>Err(AuthStatus::new("missing",false,"file","File cấu hình hợp lệ nhưng chưa có Authtoken.")),
        Err(_)=>Err(AuthStatus::new("unknown",false,"file","Không xác định được Authtoken trong file YAML.")),
    }
}
fn saved_status(auth:&LocalAuth)->AuthStatus{
    AuthStatus::new("saved",true,auth.source,if auth.source=="environment"{
        "Đang dùng NGROK_AUTHTOKEN từ môi trường Windows (ưu tiên hơn file). Chưa xác thực online."
    }else{"Đã nhận và đọc lại Authtoken từ file cấu hình hợp lệ. Chưa xác thực online."})
}
fn local_status(cfg:&AppConfig)->AuthStatus{
    match configured_token(cfg){Ok(a)=>saved_status(&a),Err(s)=>s}
}
fn clean_input(value:&str)->AppResult<&str>{
    let value=value.trim();
    let value=value.strip_prefix("ngrok config add-authtoken ").or_else(||value.strip_prefix("ngrok.exe config add-authtoken ")).unwrap_or(value).trim();
    if value.is_empty()||value.len()>4096||value.starts_with('-')||value.chars().any(|c|c.is_whitespace()||c.is_control()||c=='\''||c=='"'||c=='\u{feff}'){
        return Err("Chỉ dán Authtoken từ trang ngrok (không có dấu nháy hoặc khoảng trắng bên trong).".into());
    }
    Ok(value)
}
fn error_code(line:&str)->Option<String>{
    let p=line.find("ERR_NGROK_")?;
    let digits:String=line[p+10..].chars().take_while(|c|c.is_ascii_digit()).take(6).collect();
    if digits.is_empty(){None}else{Some(format!("ERR_NGROK_{digits}"))}
}
fn auth_error(code:&str,source:&str)->AuthStatus{
    let (state,msg)=match code{
        "ERR_NGROK_105"|"ERR_NGROK_106"=>("rejected","Authtoken sai định dạng hoặc không tương thích phiên bản ngrok."),
        "ERR_NGROK_107"=>("rejected","Ngrok từ chối Authtoken: token không hợp lệ hoặc đã bị thu hồi."),
        "ERR_NGROK_4018"=>("blocked","Ngrok yêu cầu tài khoản đã xác minh và Authtoken hợp lệ. Kiểm tra email và token."),
        "ERR_NGROK_108"=>("blocked","Đã đạt giới hạn phiên agent đồng thời. Dừng agent không dùng hoặc kiểm tra gói ngrok."),
        "ERR_NGROK_123"=>("blocked","Tài khoản ngrok chưa xác minh email."),
        "ERR_NGROK_102"|"ERR_NGROK_103"=>("blocked","Tài khoản ngrok có vấn đề thanh toán hoặc bị đình chỉ."),
        "ERR_NGROK_129"=>("blocked","Agent ID đang có phiên hoạt động trên thiết bị khác."),
        "ERR_NGROK_725"=>("blocked","Hết hạn mức dữ liệu tháng. Kiểm tra Usage ngrok, nâng gói hoặc dùng nhà cung cấp Tunnel khác."),
        "ERR_NGROK_727"=>("blocked","Hết hạn mức HTTP request tháng. Kiểm tra Usage ngrok."),
        "ERR_NGROK_715"=>("blocked","Đạt giới hạn request theo phút. Thử lại sau khi giới hạn được đặt lại."),
        "ERR_NGROK_130"=>("blocked","Tài khoản yêu cầu loại credential khác. Kiểm tra chính sách ngrok."),
        _=>("blocked","Ngrok báo lỗi. Tra mã lỗi để biết nguyên nhân; không kết luận token sai."),
    };
    AuthStatus::new(state,true,source,msg).with_code(code)
}
fn event_message(line:&str)->Option<(String,String)>{
    let v:Value=serde_json::from_str(line).ok()?;
    Some((v["msg"].as_str()?.to_string(),v["lvl"].as_str().unwrap_or("").to_string()))
}
fn session_established(line:&str)->bool{
    event_message(line).is_some_and(|(msg,_)|matches!(msg.as_str(),"client session established"|"tunnel session started"))
}
/// One explicit test opens only an agent session, not an endpoint or local inspector.
/// The test uses a separate config with no credentials on disk and inherits no
/// existing tunnel definitions. Authentication uses only the credential read above.
fn verify_online(cfg:&AppConfig,auth:LocalAuth)->AuthStatus{
    let source=auth.source;
    let dir=std::env::temp_dir().join(format!("mcp-ngrok-auth-{}",uuid::Uuid::new_v4()));
    if fs::create_dir(&dir).is_err(){return AuthStatus::new("unknown",true,source,"Không tạo được thư mục kiểm tra tạm.");}
    let result=(||->AppResult<AuthStatus>{
        let path=dir.join("ngrok.yml");
        fs::write(&path,b"version: 3\nagent:\n  web_addr: false\n  update_check: false\n").map_err(|_|"Không tạo được cấu hình kiểm tra")?;
        let mut child=ManagedChild::spawn(windows_command(&ngrok_program(cfg)).args(["start","--none","--config"]).arg(&path)
            .args(["--log","stdout","--log-format","json","--log-level","info"])
            .env("NGROK_AUTHTOKEN",&auth.token)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())).map_err(|_|"Không khởi chạy được ngrok để kiểm tra")?;
        let (tx,rx)=mpsc::channel();
        fn collect<R:Read+Send+'static>(r:R,tx:mpsc::Sender<String>){
            thread::spawn(move||{for line in BufReader::new(r).lines().map_while(Result::ok){if tx.send(line).is_err(){break;}}});
        }
        if let Some(out)=child.stdout.take(){collect(out,tx.clone());}
        if let Some(err)=child.stderr.take(){collect(err,tx.clone());}
        drop(tx);
        let until=Instant::now()+Duration::from_secs(20);
        let mut found=None;
        while Instant::now()<until{
            match rx.recv_timeout(Duration::from_millis(250)){
                Ok(line)=>{
                    if let Some(code)=error_code(&line){found=Some(auth_error(&code,source));break;}
                    if session_established(&line){found=Some(AuthStatus::new("verified",true,source,"Ngrok đã xác thực credential và thiết lập phiên agent. Không mở endpoint public."));break;}
                },
                Err(RecvTimeoutError::Timeout)=>{},
                Err(RecvTimeoutError::Disconnected)=>break,
            }
            if child.try_wait().ok().flatten().is_some(){
                // Readers can still have buffered final error output.
                while let Ok(line)=rx.try_recv(){if let Some(code)=error_code(&line){found=Some(auth_error(&code,source));break;}}
                break;
            }
        }
        kill_child(&mut Some(child));
        Ok(found.unwrap_or_else(||AuthStatus::new("unknown",true,source,"Chưa xác nhận được phiên ngrok. Kiểm tra Internet, firewall, CLI hoặc giới hạn tài khoản.")))
    })();
    let _=fs::remove_dir_all(&dir);
    result.unwrap_or_else(|_|AuthStatus::new("unknown",true,source,"Không thực hiện được kiểm tra online. Authtoken vẫn được lưu."))
}
#[tauri::command]
pub(crate) async fn ngrok_auth_status(app:AppHandle)->AppResult<AuthStatus>{
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();
        let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
        if cfg.ngrok_profile_id.is_some(){return Err("Đang dùng cấu hình ngrok đã lưu. Chọn cấu hình mặc định để kiểm tra token hệ thống.".into());}
        Ok(local_status(&cfg))
    }).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub(crate) async fn verify_ngrok_auth(app:AppHandle)->AppResult<AuthStatus>{
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();
        let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác. Thử lại sau.")?;
        {let mut p=state.processes.lock().map_err(|e|e.to_string())?;if is_alive(&mut p.tunnel){return Err("Dừng Tunnel trước khi kiểm tra credential bằng phiên riêng.".into());}}
        let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
        if cfg.ngrok_profile_id.is_some(){return Err("Đang dùng cấu hình ngrok đã lưu. Kiểm tra trong danh sách cấu hình.".into());}
        let status=match configured_token(&cfg){Ok(auth)=>verify_online(&cfg,auth),Err(s)=>s};
        if let Ok(mut e)=state.ngrok_error.lock(){if status.state=="verified"{*e=None;}else if let Some(code)=&status.code{*e=Some(format!("{code}: {}",status.message));}}
        emit_log(&app,"System",format!("Kiểm tra ngrok: {}{}",status.message,status.code.as_ref().map(|c|format!(" ({c})")).unwrap_or_default()));
        Ok(status)
    }).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub(crate) async fn save_ngrok_token(app:AppHandle,token:String)->AppResult<AuthStatus>{
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();
        let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác. Thử lại sau.")?;
        {let mut p=state.processes.lock().map_err(|e|e.to_string())?;if is_alive(&mut p.tunnel){return Err("Dừng Tunnel trước khi đổi Authtoken.".into());}}
        let value=clean_input(&token)?;
        if env_token().is_some(){return Err("NGROK_AUTHTOKEN đang được đặt trong môi trường Windows và ghi đè file. Hãy bỏ hoặc cập nhật biến đó rồi mở lại ứng dụng.".into());}
        let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
        if cfg.ngrok_profile_id.is_some(){return Err("Đang dùng cấu hình ngrok đã lưu. Sửa token trong cấu hình đó.".into());}
        let exe=ngrok_program(&cfg);
        if version(&exe,"version").is_none(){return Err("Chưa cài ngrok.".into());}
        let output=windows_command(&exe).args(["config","add-authtoken",value]).stdin(Stdio::null()).output().map_err(|_|"Không chạy được lệnh lưu ngrok Authtoken.")?;
        if !output.status.success(){return Err("Ngrok không lưu được Authtoken. Kiểm tra quyền ghi file cấu hình và CLI. Không ghi log chứa token.".into());}
        let auth=configured_token(&cfg).map_err(|s|format!("Lệnh lưu đã chạy, nhưng chưa xác nhận được file: {}",s.message))?;
        if auth.source!="file"||auth.token!=value{return Err("Chưa xác nhận được token vừa dán trong cấu hình hiệu lực.".into());}
        if let Ok(mut e)=state.ngrok_error.lock(){*e=None;}
        emit_log(&app,"System","Đã lưu và đọc lại ngrok Authtoken. Chưa xác thực online.");
        Ok(saved_status(&auth))
    }).await.map_err(|e|e.to_string())?
}
/// Safe tunnel logs: no arbitrary raw output or secrets.
pub(super) fn stream_ngrok<R:Read+Send+'static>(app:AppHandle,reader:R){
    thread::spawn(move||{
        for line in BufReader::new(reader).lines().map_while(Result::ok){
            if let Some(code)=error_code(&line){
                let status=auth_error(&code,"");
                emit_log(&app,"ngrok",format!("{code}: {}",status.message));
                if let Some(state)=app.try_state::<AppState>(){if let Ok(mut e)=state.ngrok_error.lock(){*e=Some(format!("{code}: {}",status.message));}}
            }else if session_established(&line){
                emit_log(&app,"ngrok","Agent đã xác thực và kết nối ngrok.");
                if let Some(state)=app.try_state::<AppState>(){if let Ok(mut e)=state.ngrok_error.lock(){*e=None;}}
            }else if let Some((msg,lvl))=event_message(&line){
                match msg.as_str(){
                    "started tunnel"|"started endpoint"=>emit_log(&app,"ngrok","Đã tạo endpoint; đang chờ URL HTTPS."),
                    "failed to reconnect session"|"session closed, starting reconnect loop"=>emit_log(&app,"ngrok","Mất kết nối ngrok; đang thử kết nối lại."),
                    _ if matches!(lvl.as_str(),"eror"|"error"|"crit")=>emit_log(&app,"ngrok","Lỗi agent ngrok (chi tiết thô không được ghi để bảo vệ credential)."),
                    _=>{},
                }
            }
        }
    });
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn parses_config_v2_and_v3(){
        assert_eq!(token_from_yaml(b"version: '2'\nauthtoken: sample-value\n").unwrap().as_deref(),Some("sample-value"));
        assert_eq!(token_from_yaml(b"version: 3\nagent:\n  authtoken: 'sample-value'\n").unwrap().as_deref(),Some("sample-value"));
        assert_eq!(token_from_yaml(b"version: 3\nagent:\n  update_check: false\n").unwrap(),None);
        assert_eq!(token_from_yaml(b"version: 2\napi_key: not-an-agent-token\n").unwrap(),None);
        assert!(token_from_yaml(b"version: 3\nagent:\n  authtoken: 3\n").is_err());
    }
    #[test] fn paste_and_log_safety(){
        assert_eq!(clean_input(" ngrok config add-authtoken test-value ").unwrap(),"test-value");
        assert!(clean_input("--help").is_err());
        assert!(clean_input("two tokens").is_err());
        assert_eq!(error_code("error ERR_NGROK_107 secret-value").as_deref(),Some("ERR_NGROK_107"));
        assert_eq!(auth_error("ERR_NGROK_108","file").state,"blocked");
        assert_eq!(auth_error("ERR_NGROK_107","file").state,"rejected");
        assert!(session_established(r#"{"msg":"client session established","lvl":"info"}"#));
        assert!(!session_established(r#"{"msg":"client session not established","lvl":"error"}"#));
    }
}