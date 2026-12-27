//! Explicit, local, one-shot approval for PowerShell in a folder-scoped MCP.
//! Approval is NOT a filesystem sandbox. A command runs with Windows user rights.
//! No approval endpoint is exposed to MCP. No interactive input or auto-approval.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::io::Read;

const APPROVAL_SECONDS:u64=60;
const MAX_OUTPUT:usize=64*1024;
const MAX_COMMAND:usize=1200;
const MAX_RUN_MS:u64=120_000;

pub(super) fn allowed(a:&FolderAccess)->bool{
    a.terminal_approval && !a.read_only && !a.roots.is_empty() && cfg!(windows)
}

pub(crate) fn safe_display(s:&str)->bool{
    // Reject control/format characters that can conceal or reorder displayed commands.
    !s.chars().any(|c| (c.is_control() && c!='\n') ||
        matches!(c,'\u{00ad}'|'\u{061c}'|'\u{180e}'|'\u{200b}'..='\u{200f}'|
        '\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'|'\u{fff9}'..='\u{fffb}'))
}
pub(crate) fn validate_command(command:&str)->AppResult<()>{
    if command.trim().is_empty() || command.encode_utf16().count()>MAX_COMMAND ||
       command.lines().count()>10 || !safe_display(command){
        return Err("Lệnh trống, quá dài hoặc chứa ký tự điều khiển. Hãy dùng lệnh PowerShell rõ ràng, tối đa 1200 ký tự/10 dòng.".into());
    }
    Ok(())
}

pub(super) fn tool_specs()->[Value;2]{
    [
        json!({"name":"start_process","description":"Đề xuất một lệnh PowerShell không tương tác. Chỉ chạy sau khi người dùng phê duyệt trong MCP Tunnel Manager. Không phải sandbox. Trả request_id ngay; dùng read_process_output để xem trạng thái, không gửi lại lệnh khi đang chờ.","inputSchema":{"type":"object","properties":{"command":{"type":"string","maxLength":1200},"workdir":{"type":"string","description":"Đường dẫn tuyệt đối trong thư mục cho phép."},"timeout_ms":{"type":"integer","minimum":1000,"maximum":120000,"default":30000}},"required":["command","workdir"],"additionalProperties":false}}),
        json!({"name":"read_process_output","description":"Đọc trạng thái/kết quả của một request Terminal đã gửi. Không chạy thêm lệnh và không phê duyệt. pending_approval: chờ người dùng; running: đang chạy; các trạng thái khác là kết thúc.","inputSchema":{"type":"object","properties":{"request_id":{"type":"string"}},"required":["request_id"],"additionalProperties":false}})
    ]
}

struct Report{
    id:String,
    status:&'static str,
    detail:String,
    stdout:String,
    stderr:String,
    exit_code:Option<i32>,
    truncated:bool,
    updated:Instant,
}
impl Report{
    fn value(&self)->Value{
        json!({"request_id":self.id,"status":self.status,"detail":self.detail,
            "stdout":self.stdout,"stderr":self.stderr,"exit_code":self.exit_code,"output_truncated":self.truncated})
    }
    fn active(&self)->bool{matches!(self.status,"pending_approval"|"running")}
    fn set(&mut self,status:&'static str,detail:String){
        self.status=status;self.detail=detail;self.updated=Instant::now();
        // Audit lifecycle only, never log command text or output/credentials.
        eprintln!("Terminal approval {}: {}",self.id,self.status);
    }
}

#[derive(Default)]
pub(super) struct Jobs{
    report:Arc<Mutex<Option<Report>>>,
    client:Option<crate::approval_broker::Client>,
}

fn checked_workdir(access:&FolderAccess,raw:&str)->AppResult<PathBuf>{
    let (p,roots)=checked_path(access,raw,false)?;
    let canonical=canonical_existing(&p)?;
    if !canonical.is_dir() || !inside(&canonical,&roots) || inside(&canonical,&access.protected){
        return Err("Thư mục làm việc không hợp lệ hoặc ngoài phạm vi.".into());
    }
    let display=local_display(&canonical)?;
    if display.encode_utf16().count()>500||!safe_display(&display)||display.contains('\n'){
        return Err("Thư mục làm việc không thể hiển thị an toàn trong hộp xác nhận.".into());
    }
    Ok(canonical)
}

impl Jobs{
    pub(super) fn new()->Self{Self{report:Arc::new(Mutex::new(None)),client:crate::approval_broker::Client::from_env()}}
    pub(super) fn call(&self,access:&FolderAccess,_profile:&str,name:&str,args:&Value)->AppResult<String>{
        if !allowed(access){return Err("Terminal chưa được bật hoặc profile đang chỉ đọc/chặn toàn bộ.".into());}
        let obj=args.as_object().ok_or("Tham số Terminal phải là object")?;
        match name{
            "read_process_output"=>{
                if obj.len()!=1{return Err("Chỉ chấp nhận request_id.".into());}
                let id=args["request_id"].as_str().ok_or("Thiếu request_id")?;
                let state=self.report.lock().map_err(|_|"Không đọc được trạng thái Terminal")?;
                let r=state.as_ref().filter(|r|r.id==id&&(r.active()||r.updated.elapsed()<Duration::from_secs(300)))
                    .ok_or("Request không tồn tại hoặc đã hết hạn.")?;
                Ok(r.value().to_string())
            }
            "start_process"=>{
                let client=self.client.clone().ok_or("Chưa có kênh phê duyệt trong app. Hãy chạy MCP qua Gateway.")?;
                if obj.keys().any(|k|!matches!(k.as_str(),"command"|"workdir"|"timeout_ms")){return Err("Tham số Terminal không hỗ trợ.".into());}
                let command=args["command"].as_str().ok_or("Thiếu command")?.to_owned();
                validate_command(&command)?;
                let workdir=checked_workdir(access,args["workdir"].as_str().ok_or("Thiếu workdir tuyệt đối")?)?;
                let timeout=match obj.get("timeout_ms"){
                    None=>30_000,Some(v)=>v.as_u64().filter(|n|(1000..=MAX_RUN_MS).contains(n)).ok_or("timeout_ms phải từ 1000 đến 120000")?
                };
                let mut state=self.report.lock().map_err(|_|"Không đọc được trạng thái Terminal")?;
                if state.as_ref().is_some_and(|r|r.active()||r.updated.elapsed()<Duration::from_secs(3)){
                    return Err("Đã có yêu cầu Terminal hoặc đang chờ cooldown. Hãy đọc request hiện tại, không gửi lại lệnh.".into());
                }
                let id=uuid::Uuid::new_v4().to_string();
                let mut r=Report{id:id.clone(),status:"pending_approval",detail:String::new(),
                    stdout:String::new(),stderr:String::new(),exit_code:None,truncated:false,updated:Instant::now()};
                r.set("pending_approval",format!("Chờ xác nhận trong MCP Tunnel Manager trong {APPROVAL_SECONDS} giây. Dùng read_process_output với request_id."));
                let response=r.value().to_string();
                *state=Some(r);
                drop(state);
                let report=Arc::clone(&self.report);
                let access=access.clone();
                let worker=thread::Builder::new().name("terminal-approval".into()).spawn(move||{
                    let dir=match local_display(&workdir){Ok(d)=>d,Err(e)=>{finish(&report,"error",e);return;}};
                    if !client.approve(&id,&dir,&command,timeout){
                        finish(&report,"denied","Người dùng từ chối, hết thời gian hoặc app không nhận được yêu cầu. Không chạy lệnh.".into());
                        return;
                    }
                    // Revalidate the working directory immediately after approval.
                    if !checked_workdir(&access,&dir).is_ok_and(|p|p==workdir){
                        finish(&report,"error","Thư mục đã thay đổi sau khi phê duyệt. Không chạy lệnh.".into());return;
                    }
                    finish(&report,"running","Đã được phê duyệt tại máy; đang thực thi.".into());
                    match native::execute(&command,&workdir,timeout){
                        Ok(result)=>{
                            if let Ok(mut state)=report.lock(){
                                if let Some(r)=state.as_mut(){
                                    r.stdout=result.stdout;r.stderr=result.stderr;r.exit_code=result.exit_code;r.truncated=result.truncated;
                                    r.set(if result.timed_out{"timed_out"}else{"completed"},
                                        if result.timed_out{"Hết thời gian; đã đóng job thực thi.".into()}else{"Lệnh đã kết thúc.".into()});
                                }
                            }
                        },
                        Err(e)=>finish(&report,"error",e),
                    }
                });
                if worker.is_err(){finish(&self.report,"error","Không tạo được worker xác nhận. Không chạy lệnh.".into());return Err("Không mở được yêu cầu Terminal.".into());}
                Ok(response)
            }
            _=>Err("Tool Terminal không được hỗ trợ".into()),
        }
    }
}
fn finish(report:&Arc<Mutex<Option<Report>>>,status:&'static str,detail:String){
    if let Ok(mut state)=report.lock(){if let Some(r)=state.as_mut(){r.set(status,detail);}}
}

struct Execution{
    stdout:String,stderr:String,exit_code:Option<i32>,truncated:bool,timed_out:bool,
}

#[cfg(windows)]
mod native{
    use super::*;
    use std::{ffi::{c_void,OsString},os::windows::{ffi::OsStringExt,io::AsRawHandle},ptr};
    type Handle=*mut c_void;
    // A kill-on-close Windows Job Object tracks ordinary child processes.
    // The shell waits for a private stdin gate before evaluating user code,
    // so assigning the job must succeed BEFORE releasing the command.
    #[repr(C)]
    struct BasicLimits{
        per_process_time:i64,per_job_time:i64,flags:u32,min_working_set:usize,max_working_set:usize,
        active_process_limit:u32,affinity:usize,priority:u32,scheduling:u32,
    }
    #[repr(C)]
    struct ExtendedLimits{basic:BasicLimits,io:[u64;6],process_memory:usize,job_memory:usize,peak_process:usize,peak_job:usize}
    #[link(name="kernel32")]
    extern "system"{
        fn CreateJobObjectW(attrs:*const c_void,name:*const u16)->Handle;
        fn SetInformationJobObject(job:Handle,class:i32,info:*const c_void,len:u32)->i32;
        fn AssignProcessToJobObject(job:Handle,process:Handle)->i32;
        fn CloseHandle(handle:Handle)->i32;
        fn GetSystemDirectoryW(buffer:*mut u16,size:u32)->u32;
    }
    struct Job(Handle);
    impl Drop for Job{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
    impl Job{
        fn new()->AppResult<Self>{
            let h=unsafe{CreateJobObjectW(ptr::null(),ptr::null())};
            if h.is_null(){return Err("Không tạo được Windows Job Object; không chạy lệnh.".into());}
            let job=Self(h);
            let mut limits:ExtendedLimits=unsafe{std::mem::zeroed()};
            limits.basic.flags=0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            if unsafe{SetInformationJobObject(h,9,&limits as *const _ as *const c_void,std::mem::size_of::<ExtendedLimits>() as u32)}==0{
                return Err("Không thiết lập được giới hạn Job Object; không chạy lệnh.".into());
            }
            Ok(job)
        }
        fn assign(&self,child:&Child)->bool{unsafe{AssignProcessToJobObject(self.0,child.as_raw_handle())!=0}}
    }
    fn powershell()->AppResult<PathBuf>{
        let mut buf=vec![0u16;32768];
        let n=unsafe{GetSystemDirectoryW(buf.as_mut_ptr(),buf.len() as u32)} as usize;
        if n==0||n>=buf.len(){return Err("Không xác định được thư mục hệ thống Windows".into());}
        let p=PathBuf::from(OsString::from_wide(&buf[..n])).join("WindowsPowerShell").join("v1.0").join("powershell.exe");
        if !p.is_file(){return Err("Không tìm thấy Windows PowerShell".into());}Ok(p)
    }
    fn encoded(s:&str)->String{STANDARD.encode(s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>())}
    fn drain<R:Read+Send+'static>(mut input:R)->mpsc::Receiver<(String,bool)>{
        let (tx,rx)=mpsc::channel();
        thread::spawn(move||{
            let mut data=Vec::new();let mut buf=[0u8;8192];let mut truncated=false;
            loop{match input.read(&mut buf){
                Ok(0)=>break,
                Ok(n)=>{let keep=n.min(MAX_OUTPUT.saturating_sub(data.len()));data.extend_from_slice(&buf[..keep]);truncated|=keep<n;},
                Err(_)=>{truncated=true;break;}
            }}
            let _=tx.send((String::from_utf8_lossy(&data).into_owned(),truncated));
        });
        rx
    }
    pub(super) fn execute(command:&str,dir:&Path,timeout:u64)->AppResult<Execution>{
        let exe=powershell()?;
        let cwd=local_display(dir)?;
        let job=Job::new()?;
        let gate=uuid::Uuid::new_v4().to_string();
        let wrapper=format!("if ([Console]::ReadLine() -ne '{gate}') {{ exit 125 }}; [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); & ([ScriptBlock]::Create([Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('{}')))); if ($?) {{ exit 0 }} elseif ($null -ne $LASTEXITCODE -and $LASTEXITCODE -ne 0) {{ exit $LASTEXITCODE }} else {{ exit 1 }}",encoded(command));
        let mut cmd=windows_command(&path_string(exe));
        cmd.args(["-NoLogo","-NoProfile","-NonInteractive","-EncodedCommand",&encoded(&wrapper)])
            .current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .env_remove("NGROK_AUTHTOKEN").env_remove("NGROK_API_KEY").env_remove("NGROK_ACCESS_TOKEN")
            .env_remove("TUNNEL_TOKEN").env_remove("TUNNEL_TOKEN_FILE");
        let mut child=cmd.spawn().map_err(|_|"Không khởi chạy được Windows PowerShell")?;
        if !job.assign(&child){
            let _=child.kill();let _=child.wait();
            return Err("Không gắn được tiến trình vào Job Object; không chạy lệnh.".into());
        }
        let stdout=drain(child.stdout.take().ok_or("Không có stdout")?);
        let stderr=drain(child.stderr.take().ok_or("Không có stderr")?);
        {
            let mut stdin=child.stdin.take().ok_or("Không mở được stdin")?;
            writeln!(stdin,"{gate}").map_err(|_|"Không mở được cổng thực thi đã phê duyệt")?;
        }
        let start=Instant::now();
        let (exit_code,timed_out)=loop{
            if let Some(status)=child.try_wait().map_err(|_|"Không đọc được trạng thái PowerShell")?{break(status.code(),false);}
            if start.elapsed()>=Duration::from_millis(timeout){break(None,true);}
            thread::sleep(Duration::from_millis(100));
        };
        // Closing the job kills ordinary descendants as well, including on timeout.
        // It is not a sandbox and does not prevent side effects through other services.
        drop(job);
        let _=child.wait();
        let (stdout,st)=stdout.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_|(String::new(),true));
        let (stderr,et)=stderr.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_|(String::new(),true));
        Ok(Execution{stdout,stderr,exit_code,truncated:st||et,timed_out})
    }
}
#[cfg(not(windows))]
mod native{
    use super::*;
    pub(super) fn execute(_: &str,_:&Path,_:u64)->AppResult<Execution>{Err("Chỉ hỗ trợ Windows".into())}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn validates_visible_command(){
        assert!(validate_command("npm.cmd run build").is_ok());
        assert!(validate_command("").is_err());
        assert!(validate_command("Get-Item \u{202e}test").is_err());
        assert!(validate_command("a\0b").is_err());
        assert!(validate_command(&"x".repeat(MAX_COMMAND+1)).is_err());
    }
    #[test]fn no_approval_tool_exposed(){
        let tools=tool_specs();
        assert_eq!(tools[0]["name"],"start_process");
        assert_eq!(tools[1]["name"],"read_process_output");
        assert!(tools[0]["inputSchema"]["properties"].get("approved").is_none());
    }
}
