//! User-selected ngrok profiles. No automatic failover or account rotation.
//! Credentials are stored in a DPAPI-protected file, never in IPC views or logs.
use super::*;
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_STORE: usize = 512 * 1024;
const QUOTA_URL: &str = "https://mcp.ngrok.com/mcp";
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all="camelCase")]
pub(super) struct NgrokProfile {
    id: String, name: String, pub(super) domain: String,
    pub(super) authtoken: String, access_token: String, revision: String,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all="camelCase")]
pub(super) struct ProfileView {
    id: String, name: String, domain: String, has_access_token: bool, revision: String,
}
impl NgrokProfile { pub(super) fn id(&self)->&str { &self.id } }
impl From<&NgrokProfile> for ProfileView {
    fn from(p: &NgrokProfile) -> Self {
        Self { id:p.id.clone(), name:p.name.clone(), domain:p.domain.clone(),
            has_access_token:!p.access_token.is_empty(), revision:p.revision.clone() }
    }
}
fn path(state: &AppState) -> PathBuf { state.config_path.with_file_name("ngrok-profiles.dpapi") }
fn load_at(path:&Path) -> AppResult<Vec<NgrokProfile>> {
    let raw = match fs::File::open(path) {
        Ok(f) => { let mut b=Vec::new(); f.take((MAX_STORE+1) as u64).read_to_end(&mut b).map_err(|_|"Không đọc được kho ngrok")?; b },
        Err(e) if e.kind()==std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err("Không đọc được kho ngrok".into()),
    };
    if raw.len()>MAX_STORE {return Err("Kho ngrok quá lớn".into());}
    #[cfg(windows)] {
        let mut clear=secret_env::dpapi::convert(&raw,false).map_err(|_|"Không giải mã được kho ngrok bằng Windows DPAPI")?;
        let parsed=serde_json::from_slice::<Vec<NgrokProfile>>(&clear).map_err(|_|"Kho ngrok không hợp lệ".to_string());
        clear.fill(0); let profiles=parsed?;
        if profiles.len()>32 || profiles.iter().any(|p|uuid::Uuid::parse_str(&p.id).is_err()||p.domain.is_empty()||p.authtoken.is_empty()){
            return Err("Kho ngrok không hợp lệ".into());
        }
        Ok(profiles)
    }
    #[cfg(not(windows))] {let _=raw;Err("Kho ngrok DPAPI chỉ hỗ trợ Windows".into())}
}
fn save_at(path:&Path, profiles:&[NgrokProfile]) -> AppResult<()> {
    #[cfg(windows)] {
        let mut clear=serde_json::to_vec(profiles).map_err(|_|"Không mã hóa được kho ngrok")?;
        if clear.len()>MAX_STORE/2 {clear.fill(0);return Err("Kho ngrok quá lớn".into());}
        let encrypted=secret_env::dpapi::convert(&clear,true);clear.fill(0);
        let encrypted=encrypted.map_err(|_|"Windows DPAPI không lưu được kho ngrok")?;
        let parent=path.parent().ok_or("Đường dẫn kho ngrok không hợp lệ")?;
        fs::create_dir_all(parent).map_err(|_|"Không tạo được thư mục kho ngrok")?;
        let tmp=parent.join(format!("ngrok-{}.tmp",uuid::Uuid::new_v4()));
        let result=(||->AppResult<()> {
            let mut f=fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|_|"Không tạo được kho ngrok tạm")?;
            f.write_all(&encrypted).and_then(|_|f.sync_all()).map_err(|_|"Không ghi được kho ngrok")?;
            drop(f); secret_env::dpapi::replace_file(&tmp,path).map_err(|_|"Không thay thế được kho ngrok".into())
        })();
        let _=fs::remove_file(&tmp);result
    }
    #[cfg(not(windows))] {let _=(path,profiles);Err("Kho ngrok DPAPI chỉ hỗ trợ Windows".into())}
}
pub(super) fn load(state:&AppState) -> AppResult<Vec<NgrokProfile>> { load_at(&path(state)) }
pub(super) fn views(profiles:&[NgrokProfile])->Vec<ProfileView>{profiles.iter().map(ProfileView::from).collect()}
pub(super) fn selected(state:&AppState,cfg:&AppConfig)->AppResult<Option<NgrokProfile>> {
    match &cfg.ngrok_profile_id {
        None=>Ok(None),
        Some(id)=>load(state)?.into_iter().find(|p|&p.id==id).map(Some)
            .ok_or_else(||"Không tìm thấy cấu hình ngrok đã chọn. Chọn lại trong Cài đặt.".into()),
    }
}
fn unlocked(state:&AppState)->AppResult<()> {
    let mut p=state.processes.lock().map_err(|_|"Không đọc được trạng thái Tunnel")?;
    if is_alive(&mut p.tunnel){return Err("Dừng Tunnel trước khi thay đổi cấu hình ngrok.".into());}
    Ok(())
}
fn credential(raw:&str,pat:bool)->AppResult<String>{
    let v=raw.trim();
    let v=if !pat{v.strip_prefix("ngrok config add-authtoken ").or_else(||v.strip_prefix("ngrok.exe config add-authtoken ")).unwrap_or(v).trim()}else{v};
    if v.is_empty()||v.len()>4096||v.starts_with('-')||!v.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-'){
        return Err("Token không hợp lệ. Chỉ dán giá trị token, không dán nội dung khác.".into());
    }
    if pat&&!v.starts_with("ngrok_pat_"){return Err("Access Token phải là ngrok_pat_… (không phải API Key/Authtoken).".into());}
    Ok(v.into())
}
#[tauri::command]
pub(super) fn ngrok_profile_save(state:State<'_,AppState>,id:Option<String>,name:String,domain:String,authtoken:String,access_token:String,clear_access_token:bool)->AppResult<()> {
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    unlocked(&state)?;
    let name=name.trim().to_string();
    if name.is_empty()||name.chars().count()>80||name.chars().any(char::is_control){return Err("Tên cấu hình phải từ 1 đến 80 ký tự.".into());}
    let domain=normalize_domain(&domain)?;
    if domain.is_empty()||domain.len()>253{return Err("Nhập dev domain hoặc domain ngrok hợp lệ.".into());}
    let mut profiles=load(&state)?;
    let old=if let Some(id)=&id{Some(profiles.iter().find(|p|&p.id==id).ok_or("Không tìm thấy cấu hình")?.clone())}else{None};
    if profiles.iter().any(|p|p.domain==domain&&Some(&p.id)!=id.as_ref()){return Err("Domain này đã có trong danh sách.".into());}
    if old.is_none()&&profiles.len()>=32{return Err("Tối đa 32 cấu hình.".into());}
    let token=if authtoken.trim().is_empty(){old.as_ref().map(|p|p.authtoken.clone()).ok_or("Nhập Authtoken.")?}else{credential(&authtoken,false)?};
    // Changing the agent credential invalidates the old association with a usage token.
    let same_auth=old.as_ref().is_some_and(|p|p.authtoken==token);
    let pat=if clear_access_token {String::new()}else if !access_token.trim().is_empty(){credential(&access_token,true)?}
        else if same_auth {old.as_ref().map(|p|p.access_token.clone()).unwrap_or_default()}else{String::new()};
    let p=NgrokProfile{id:id.unwrap_or_else(||uuid::Uuid::new_v4().to_string()),name,domain,authtoken:token,access_token:pat,revision:uuid::Uuid::new_v4().to_string()};
    if let Some(pos)=profiles.iter().position(|v|v.id==p.id){profiles[pos]=p;}else{profiles.push(p);}
    save_at(&path(&state),&profiles)
}
#[tauri::command]
pub(super) fn ngrok_profile_select(state:State<'_,AppState>,id:Option<String>)->AppResult<()> {
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    unlocked(&state)?;
    let mut cfg=state.config.lock().map_err(|_|"Không đọc được cấu hình")?;
    if let Some(id)=&id{
        if !load(&state)?.iter().any(|p|&p.id==id){return Err("Không tìm thấy cấu hình".into());}
        if !cfg.oauth_enabled{return Err("Bật OAuth trước khi sử dụng cấu hình ngrok đã lưu.".into());}
    }
    let mut next=cfg.clone();next.ngrok_profile_id=id;
    persist(&state,&next)?;*cfg=next;
    if let Ok(mut e)=state.ngrok_error.lock(){*e=None;}
    Ok(())
}
#[tauri::command]
pub(super) fn ngrok_profile_delete(state:State<'_,AppState>,id:String)->AppResult<()> {
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ khác.")?;
    unlocked(&state)?;
    if state.config.lock().map_err(|_|"Không đọc được cấu hình")?.ngrok_profile_id.as_deref()==Some(&id){
        return Err("Chọn cấu hình khác hoặc cấu hình mặc định trước khi xóa.".into());
    }
    let mut profiles=load(&state)?;
    profiles.retain(|p|p.id!=id);
    save_at(&path(&state),&profiles)
}
#[derive(Clone, Serialize)]
#[serde(rename_all="camelCase")]
pub(super) struct Metric {name:String,used:f64,limit:f64,percent:f64,unit:String}
#[derive(Serialize)]
#[serde(rename_all="camelCase")]
pub(super) struct QuotaView {revision:String,checked_at_ms:u64,metrics:Vec<Metric>,details:String}
fn response_json(res:ureq::Response,id:u64)->AppResult<Value>{
    let sse=res.header("Content-Type").unwrap_or("").contains("text/event-stream");
    let reader=res.into_reader().take(512*1024);
    if !sse{
        let v:Value=serde_json::from_reader(reader).map_err(|_|"Ngrok MCP trả dữ liệu không hợp lệ")?;
        return if v["id"].as_u64()==Some(id){Ok(v)}else{Err("Sai ID phản hồi ngrok MCP".into())};
    }
    let mut reader=BufReader::new(reader);let mut line=String::new();let mut event=String::new();
    loop{
        line.clear();if reader.read_line(&mut line).map_err(|_|"Không đọc được phản hồi ngrok MCP")?==0{break;}
        if line.trim().is_empty(){
            if let Ok(v)=serde_json::from_str::<Value>(event.trim()){if v["id"].as_u64()==Some(id){return Ok(v);}}
            event.clear();
        }else if let Some(data)=line.strip_prefix("data:"){event.push_str(data.trim_start());}
    }
    if let Ok(v)=serde_json::from_str::<Value>(event.trim()){if v["id"].as_u64()==Some(id){return Ok(v);}}
    Err("Không nhận được phản hồi hoàn chỉnh từ ngrok MCP".into())
}
fn request(agent:&ureq::Agent,token:&str,session:Option<&str>,protocol:Option<&str>,body:Value)->AppResult<ureq::Response>{
    let mut req=agent.post(QUOTA_URL).set("Authorization",&format!("Bearer {token}"))
        .set("Accept","application/json, text/event-stream").set("Content-Type","application/json");
    if let Some(s)=session{req=req.set("Mcp-Session-Id",s);}
    if let Some(p)=protocol{req=req.set("MCP-Protocol-Version",p);}
    req.send_json(body).map_err(|e|match e{
        ureq::Error::Status(401,_)|ureq::Error::Status(403,_)=>"Access Token hết hạn, thiếu quyền đọc limits hoặc không thuộc tài khoản phù hợp.".into(),
        ureq::Error::Status(code,_)=>format!("Ngrok MCP trả HTTP {code}."),
        _=>"Không kết nối được ngrok MCP. Kiểm tra Internet rồi thử lại.".into(),
    })
}
fn result(v:Value)->AppResult<Value>{
    if v.get("error").is_some(){return Err("Ngrok MCP từ chối yêu cầu. Kiểm tra quyền Access Token và phiên bản dịch vụ.".into());}
    v.get("result").cloned().ok_or_else(||"Ngrok MCP không trả kết quả.".into())
}
fn numeric(v:&Value,keys:&[&str])->Option<f64>{keys.iter().find_map(|k|v.get(*k).and_then(Value::as_f64)).filter(|n|n.is_finite()&&*n>=0.0)}
fn metric_name(raw:&str)->Option<&'static str>{
    let n=raw.to_ascii_lowercase().replace([' ','-'],"_");
    match n.as_str(){
        "http_requests"|"monthly_http_requests"|"http_requests_per_month"|"http_requests_monthly"=>Some("HTTP requests"),
        "data_transfer_out"|"data_transfer_out_bytes"|"monthly_data_transfer_out"|"data_transfer_out_per_month"=>Some("Data transfer out"),
        _=>None,
    }
}
// Only calculate percentages for explicitly named numeric counters with paired limits.
// Unknown schema, text-only output, and unrecognized metrics are never treated as zero.
fn collect_metrics(v:&Value,key:Option<&str>,depth:u8,out:&mut Vec<Metric>){
    if depth>7||out.len()>=8{return;}
    if let Some(obj)=v.as_object(){
        let tag=["name","metric","resource","key","limit_name","id"].iter().find_map(|k|obj.get(*k).and_then(Value::as_str)).or(key);
        if let Some(name)=tag.and_then(metric_name){
            if let (Some(used),Some(limit))=(numeric(v,&["used","current_usage","currentUsage","usage","current"]),numeric(v,&["limit","maximum","max","included"])){
                if limit>0.0 && !out.iter().any(|m|m.name==name){
                    let unit=match obj.get("unit").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase().as_str(){"requests"|"request"=>"requests","byte"|"bytes"=>"bytes","kb"=>"KB","mb"=>"MB","gb"=>"GB","kib"=>"KiB","mib"=>"MiB","gib"=>"GiB",_=>""}.to_string();
                    out.push(Metric{name:name.into(),used,limit,percent:(used/limit*100.0).min(1e9),unit});
                }
            }
        }
        for (k,x) in obj{collect_metrics(x,Some(k),depth+1,out);}
    }else if let Some(a)=v.as_array(){for x in a{collect_metrics(x,key,depth+1,out);}}
}
fn quota(p:&NgrokProfile)->AppResult<QuotaView>{
    if p.access_token.is_empty(){return Err("Thêm Access Token ngrok có quyền ngrok:limits:read vào cấu hình.".into());}
    let token=&p.access_token;
    let agent=ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(12)).build();
    let response=request(&agent,token,None,None,json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"MCP Tunnel Manager","version":env!("CARGO_PKG_VERSION")}}}))?;
    let session=response.header("Mcp-Session-Id").map(str::to_owned);
    if session.as_ref().is_some_and(|s|s.len()>512||!s.bytes().all(|b|b.is_ascii_graphic())){return Err("Session ngrok MCP không hợp lệ".into());}
    let init=result(response_json(response,1)?)?;
    let protocol=init["protocolVersion"].as_str().filter(|s|matches!(*s,"2024-11-05"|"2025-03-26"|"2025-06-18"|"2025-11-25")).ok_or("Phiên bản MCP ngrok chưa được hỗ trợ")?;
    request(&agent,token,session.as_deref(),Some(protocol),json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
    let tools=result(response_json(request(&agent,token,session.as_deref(),Some(protocol),json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))?,2)?)?;
    let tool=tools["tools"].as_array().and_then(|xs|xs.iter().find(|t|t["name"]=="platform_get_limits")).ok_or("Ngrok không công bố tool đọc limits cho Access Token này.")?;
    if tool["inputSchema"]["required"].as_array().is_some_and(|a|!a.is_empty()){return Err("Tool limits yêu cầu tham số chưa được hỗ trợ. Xem Usage trên Dashboard ngrok.".into());}
    let data=result(response_json(request(&agent,token,session.as_deref(),Some(protocol),json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"platform_get_limits","arguments":{}}}))?,3)?)?;
    if data["isError"].as_bool()==Some(true){return Err("Ngrok không trả được limits. Kiểm tra scope ngrok:limits:read và tài khoản.".into());}
    let mut metrics=vec![];
    if let Some(v)=data.get("structuredContent"){collect_metrics(v,None,0,&mut metrics);}
    let mut details=String::new();
    if let Some(v)=data.get("structuredContent"){details=serde_json::to_string_pretty(v).unwrap_or_default();}
    if let Some(a)=data["content"].as_array(){
        for item in a{
            if item["type"]=="text"{
                if let Some(t)=item["text"].as_str(){
                    if let Ok(v)=serde_json::from_str::<Value>(t){collect_metrics(&v,None,0,&mut metrics);}
                    if !details.is_empty(){details.push_str("\n");}details.push_str(t);
                }
            }
        }
    }
    if details.is_empty(){return Err("Ngrok không trả dữ liệu limits dạng văn bản hoặc JSON.".into());}
    details=details.replace(&p.authtoken,"[REDACTED]").replace(token,"[REDACTED]");
    let details=details.chars().take(16000).collect();
    let checked_at_ms=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    Ok(QuotaView{revision:p.revision.clone(),checked_at_ms,metrics,details})
}
#[tauri::command]
pub(super) async fn ngrok_profile_quota(app:AppHandle,id:String)->AppResult<QuotaView>{
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();
        let p=load(&state)?.into_iter().find(|p|p.id==id).ok_or("Không tìm thấy cấu hình.")?;
        quota(&p)
    }).await.map_err(|_|"Không thực hiện được kiểm tra quota".to_string())?
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn quota_parser_is_conservative(){
        let mut m=vec![];
        collect_metrics(&json!({"limits":[{"name":"http_requests","current_usage":17000,"limit":20000,"unit":"requests"},{"name":"data_transfer_out","used":950,"limit":1000,"unit":"MB"},{"name":"http_request_rate","used":1,"limit":100},{"name":"monthly_http_requests","used":"1000","limit":20000}]}),None,0,&mut m);
        assert_eq!(m.len(),2);assert_eq!(m[0].percent,85.0);assert_eq!(m[1].percent,95.0);
        let mut m=vec![];collect_metrics(&json!({"message":"No quota info","unknown":10}),None,0,&mut m);assert!(m.is_empty());
    }
    #[test] fn token_validation(){assert!(credential("ngrok_pat_demo",true).is_ok());assert!(credential("fake-secret",true).is_err());assert!(credential("abc xyz",false).is_err());assert_eq!(credential("ngrok config add-authtoken abc_def",false).unwrap(),"abc_def");}
    #[cfg(windows)]
    #[test] fn encrypted_profile_roundtrip(){
        let dir=std::env::temp_dir().join(format!("mcp-ngrok-test-{}",uuid::Uuid::new_v4()));let path=dir.join("profiles.dpapi");
        let p=NgrokProfile{id:uuid::Uuid::new_v4().to_string(),name:"Test".into(),domain:"example.invalid".into(),authtoken:"test_secret_authtoken".into(),access_token:"ngrok_pat_test".into(),revision:"test".into()};
        save_at(&path,&[p.clone()]).unwrap();let raw=fs::read(&path).unwrap();
        assert!(!raw.windows(p.authtoken.len()).any(|x|x==p.authtoken.as_bytes()));
        assert_eq!(load_at(&path).unwrap()[0].authtoken,p.authtoken);
        assert!(!serde_json::to_string(&views(&[p])).unwrap().contains("test_secret"));
        let _=fs::remove_dir_all(dir);
    }
}
