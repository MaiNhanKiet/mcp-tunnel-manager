//! Per-profile environment values protected by Windows DPAPI (current user).
//! Values never appear in settings.json, gateway-servers.json, IPC snapshots or
//! configuration exports. The local launch mode decrypts them only for its child.
use super::*;
use std::collections::BTreeMap;

pub(super) type Env = BTreeMap<String,String>;
const MAX_BYTES:usize=256*1024;

#[cfg(windows)]
pub(super) mod dpapi {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    #[repr(C)]
    struct Blob {len:u32,data:*mut u8}
    #[link(name="crypt32")]
    extern "system" {
        fn CryptProtectData(input:*const Blob,desc:*const u16,entropy:*const Blob,reserved:*mut c_void,prompt:*mut c_void,flags:u32,output:*mut Blob)->i32;
        fn CryptUnprotectData(input:*const Blob,desc:*mut *mut u16,entropy:*const Blob,reserved:*mut c_void,prompt:*mut c_void,flags:u32,output:*mut Blob)->i32;
    }
    #[link(name="kernel32")]
    extern "system" {
        fn LocalFree(p:*mut c_void)->*mut c_void;
        fn MoveFileExW(old:*const u16,new:*const u16,flags:u32)->i32;
    }
    pub(crate) fn convert(input:&[u8],protect:bool)->Result<Vec<u8>,String>{
        use std::ptr::{null,null_mut};
        let len=u32::try_from(input.len()).map_err(|_|"Dữ liệu ENV quá lớn")?;
        let blob=Blob{len,data:input.as_ptr() as *mut u8};
        let mut out=Blob{len:0,data:null_mut()};
        let ok=unsafe{
            if protect{CryptProtectData(&blob,null(),null(),null_mut(),null_mut(),1,&mut out)}
            else{CryptUnprotectData(&blob,null_mut(),null(),null_mut(),null_mut(),1,&mut out)}
        };
        if ok==0{return Err(format!("Windows DPAPI: {}",std::io::Error::last_os_error()));}
        if out.data.is_null(){return Err("DPAPI không trả dữ liệu".into());}
        let bytes=unsafe{
            let s=std::slice::from_raw_parts_mut(out.data,out.len as usize);
            let bytes=s.to_vec();
            s.fill(0);
            LocalFree(out.data.cast());
            bytes
        };
        Ok(bytes)
    }
    pub(crate) fn replace_file(old:&Path,new:&Path)->Result<(),String>{
        let wide=|p:&Path|p.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let a=wide(old);let b=wide(new);
        if unsafe{MoveFileExW(a.as_ptr(),b.as_ptr(),1|8)}==0{
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

fn file(config_path:&Path,id:&str)->AppResult<PathBuf>{
    if id.len()!=36 || uuid::Uuid::parse_str(id).is_err(){return Err("ID profile không hợp lệ cho ENV".into());}
    Ok(config_path.with_file_name("profile-env").join(format!("{id}.dpapi")))
}
pub(super) fn valid_key(key:&str)->bool{
    let bytes=key.as_bytes();
    !bytes.is_empty() && bytes.len()<=128 && (bytes[0].is_ascii_alphabetic()||bytes[0]==b'_')
        && bytes.iter().all(|b|b.is_ascii_alphanumeric()||*b==b'_')
        && !matches!(key.to_ascii_uppercase().as_str(),"PATH"|"PATHEXT"|"COMSPEC"|"SYSTEMROOT"|"WINDIR")
}
pub(super) fn load(config_path:&Path,id:&str)->AppResult<Env>{
    // Old/test profiles without UUIDs cannot have a secret store.
    if uuid::Uuid::parse_str(id).is_err(){return Ok(Env::new());}
    let path=file(config_path,id)?;
    let data=match fs::read(path){Ok(data)=>data,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(Env::new()),Err(e)=>return Err(e.to_string())};
    if data.len()>MAX_BYTES{return Err("Kho ENV quá lớn".into());}
    #[cfg(windows)]{
        let mut clear=dpapi::convert(&data,false)?;
        let parsed=serde_json::from_slice::<Env>(&clear).map_err(|_|"Kho ENV không hợp lệ".to_string());
        clear.fill(0);
        let env=parsed?;
        if env.len()>100||env.iter().any(|(k,v)|!valid_key(k)||v.contains('\0')||v.len()>8192){return Err("Kho ENV không hợp lệ".into());}
        Ok(env)
    }
    #[cfg(not(windows))]{let _=data;Err("ENV DPAPI chỉ hỗ trợ Windows".into())}
}
fn save(config_path:&Path,id:&str,env:&Env)->AppResult<()>{
    let path=file(config_path,id)?;
    if env.is_empty(){return match fs::remove_file(path){Ok(())=>Ok(()),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(()),Err(e)=>Err(e.to_string())};}
    #[cfg(windows)]{
        let mut clear=serde_json::to_vec(env).map_err(|_|"Không mã hóa được ENV")?;
        if clear.len()>MAX_BYTES/2{clear.fill(0);return Err("Tổng kích thước ENV quá lớn".into());}
        let encrypted=dpapi::convert(&clear,true);clear.fill(0);
        let encrypted=encrypted?;
        let parent=path.parent().ok_or("Thư mục ENV không hợp lệ")?;
        fs::create_dir_all(parent).map_err(|e|e.to_string())?;
        let tmp=parent.join(format!("{}.tmp",uuid::Uuid::new_v4()));
        let result=(||{
            let mut f=fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e|e.to_string())?;
            f.write_all(&encrypted).and_then(|_|f.sync_all()).map_err(|e|e.to_string())?;
            drop(f);
            dpapi::replace_file(&tmp,&path)
        })();
        let _=fs::remove_file(tmp);result
    }
    #[cfg(not(windows))]{let _=path;Err("ENV DPAPI chỉ hỗ trợ Windows".into())}
}
pub(super) fn remove(config_path:&Path,id:&str){
    if let Ok(path)=file(config_path,id){let _=fs::remove_file(path);}
}
pub(super) fn redact(line:&str,env:&Env)->String{
    let mut values=env.values().filter(|v|!v.is_empty()).collect::<Vec<_>>();
    values.sort_by_key(|v|std::cmp::Reverse(v.len()));
    let mut out=line.to_string();
    for value in values{
        out=out.replace(value,"[ENV REDACTED]");
        // Also redact JSON-escaped copies frequently printed by protocol loggers.
        if let Ok(encoded)=serde_json::to_string(value){
            if encoded.len()>=2{out=out.replace(&encoded[1..encoded.len()-1],"[ENV REDACTED]");}
        }
    }
    out
}
pub(super) fn launch_mode()->Option<i32>{
    let mut args=std::env::args_os().skip(1);
    if args.next().as_deref()!=Some(std::ffi::OsStr::new("--mcp-launch")){return None;}
    let result=(||->AppResult<i32>{
        let config=PathBuf::from(args.next().ok_or("Thiếu cấu hình launcher")?);
        let id=args.next().and_then(|v|v.into_string().ok()).ok_or("Thiếu profile launcher")?;
        if args.next().is_some()||!config.is_absolute(){return Err("Tham số launcher không hợp lệ".into());}
        let cfg:AppConfig=serde_json::from_slice(&fs::read(&config).map_err(|_|"Không đọc được cấu hình launcher")?).map_err(|_|"Cấu hình launcher không hợp lệ")?;
        let p=cfg.profiles.iter().find(|p|p.id==id && p.kind=="stdio" && p.enabled && p.folder_access.is_none()).ok_or("Profile launcher không còn được bật")?;
        let env=load(&config,&id)?;
        let bare=!p.command.contains(['\\','/']) && Path::new(&p.command).extension().is_none();
        let program=if bare{which(&p.command).map(path_string).unwrap_or_else(||p.command.clone())}else{p.command.clone()};
        let mut cmd=windows_command(&program);
        cmd.args(&p.args).stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
        local_bin_env(&mut cmd,&cfg);
        if let Some(path)=profile_node_path(&p.command){cmd.env("PATH",path);}
        cmd.envs(&env);
        let status=cmd.status().map_err(|_|"Không chạy được MCP launcher")?;
        Ok(status.code().unwrap_or(1))
    })();
    Some(match result{Ok(code)=>code,Err(_)=>{eprintln!("MCP launcher: không khởi chạy được profile/ENV");1}})
}

#[tauri::command]
pub(crate) fn managed_env_keys(state:State<'_,AppState>,id:String)->AppResult<Vec<String>>{
    let cfg=state.config.lock().map_err(|e|e.to_string())?;
    if !cfg.profiles.iter().any(|p|p.id==id&&p.kind=="stdio"){return Err("Chỉ hỗ trợ ENV cho profile STDIO".into());}
    Ok(load(&state.config_path,&id)?.into_keys().collect())
}
#[derive(Deserialize)]
pub(crate) struct EnvEdit{key:String,value:String}
#[tauri::command]
pub(crate) fn managed_set_env(state:State<'_,AppState>,id:String,edits:Vec<EnvEdit>,remove_keys:Vec<String>,consent:bool)->AppResult<Vec<String>>{
    if !consent{return Err("Cần xác nhận lưu ENV".into());}
    if edits.len()>100||remove_keys.len()>100{return Err("Quá nhiều ENV".into());}
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
    let mut processes=state.processes.lock().map_err(|e|e.to_string())?;
    if is_alive(&mut processes.gateway)||is_alive(&mut processes.tunnel){return Err("Dừng Gateway/Tunnel trước khi đổi ENV".into());}
    let mut cfg=state.config.lock().map_err(|e|e.to_string())?;
    let mut next=cfg.clone();
    let p=next.profiles.iter_mut().find(|p|p.id==id&&p.kind=="stdio").ok_or("Không tìm thấy profile STDIO")?;
    let mut env=load(&state.config_path,&id)?;
    for key in remove_keys{
        if !valid_key(&key){return Err("Tên ENV không hợp lệ".into());}
        env.retain(|k,_|!k.eq_ignore_ascii_case(&key));
    }
    for edit in edits{
        if !valid_key(&edit.key)||edit.value.contains('\0')||edit.value.len()>8192{return Err("Tên hoặc giá trị ENV không hợp lệ; không dùng PATH/hệ thống".into());}
        env.retain(|k,_|!k.eq_ignore_ascii_case(&edit.key));
        env.insert(edit.key,edit.value);
    }
    if env.len()>100{return Err("Tối đa 100 ENV/profile".into());}
    // Fail closed: if saving secrets later fails, the profile is still disabled.
    p.enabled=false;persist(&state,&next)?;*cfg=next;
    save(&state.config_path,&id,&env)?;
    Ok(env.into_keys().collect())
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn safe_keys_and_redaction(){
        assert!(valid_key("API_KEY"));assert!(!valid_key("PATH"));assert!(!valid_key("A=B"));
        let env=Env::from([("API_KEY".into(),"secret-example".into())]);
        assert_eq!(redact("value=secret-example",&env),"value=[ENV REDACTED]");
    }
    #[cfg(windows)]
    #[test] fn dpapi_round_trip(){
        let example=b"only synthetic test value";
        let enc=dpapi::convert(example,true).unwrap();
        assert_ne!(enc,example);assert_eq!(dpapi::convert(&enc,false).unwrap(),example);
    }
    #[cfg(windows)]
    #[test] fn profile_env_store_round_trip_and_replace(){
        let temp=std::env::temp_dir().join(format!("mcp-env-test-{}",uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp).unwrap();
        let config=temp.join("settings.json");
        let id=uuid::Uuid::new_v4().to_string();
        let value="synthetic-test-value-918273645";
        let env=Env::from([("TEST_API_KEY".into(),value.into())]);
        save(&config,&id,&env).unwrap();
        let data=fs::read(file(&config,&id).unwrap()).unwrap();
        assert!(!data.windows(value.len()).any(|w|w==value.as_bytes()));
        assert_eq!(load(&config,&id).unwrap(),env);
        let next=Env::from([("TEST_API_KEY".into(),"replacement".into())]);
        save(&config,&id,&next).unwrap();
        assert_eq!(load(&config,&id).unwrap(),next);
        remove(&config,&id);
        assert!(load(&config,&id).unwrap().is_empty());
        let _=fs::remove_dir_all(temp);
    }
}