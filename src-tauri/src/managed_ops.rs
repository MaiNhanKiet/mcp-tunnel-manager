//! Read-only diagnostics, version switching, portable backup, and bounded history.
use super::*;

#[derive(Clone,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub(crate) struct HistoryEntry{time:u64,action:String,package:String,version:String,status:String,detail:String}
fn history_file(state:&AppState)->PathBuf{state.config_path.with_file_name("package-history.jsonl")}
fn history(state:&AppState)->Vec<HistoryEntry>{
    let path=history_file(state);
    let Ok(file)=fs::File::open(path) else{return vec![];};
    if file.metadata().map(|m|m.len()>2*1024*1024).unwrap_or(true){return vec![];}
    let mut entries=VecDeque::new();
    for line in BufReader::new(file).lines().map_while(Result::ok){
        if let Ok(item)=serde_json::from_str::<HistoryEntry>(&line){
            if entries.len()>=200{entries.pop_front();}
            entries.push_back(item);
        }
    }
    entries.into_iter().collect()
}
fn record(state:&AppState,action:&str,r:&Recipe,version:&str,status:&str,detail:&str){
    // Never persist arbitrary install output, arguments, environment values or URLs.
    let item=HistoryEntry{time:std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs(),
        action:action.into(),package:r.name.chars().take(160).collect(),version:version.chars().take(80).collect(),status:status.into(),detail:detail.into()};
    let path=history_file(state);
    if fs::metadata(&path).map(|m|m.len()>256*1024).unwrap_or(false){
        let old=history(state);
        if let Ok(mut f)=fs::File::create(&path){
            for item in old.iter().rev().take(150).rev(){if let Ok(line)=serde_json::to_string(item){let _=writeln!(f,"{line}");}}
        }
    }
    if let Ok(mut f)=fs::OpenOptions::new().create(true).append(true).open(path){
        if let Ok(line)=serde_json::to_string(&item){let _=writeln!(f,"{line}");}
    }
}
fn classify(error:&str)->&'static str{
    let e=error.to_ascii_lowercase();
    if e.contains("ebadengine")||e.contains("engine")||e.contains("runtime"){"Runtime/engines không tương thích"}
    else if e.contains("econn")||e.contains("enotfound")||e.contains("etimedout")||e.contains("network"){"Lỗi mạng/registry"}
    else if e.contains("eperm")||e.contains("eacces")||e.contains("permission"){"Quyền truy cập file"}
    else if e.contains("enospc")||e.contains("disk full"){"Không đủ dung lượng"}
    else if e.contains("entrypoint")||e.contains("module_not_found")||e.contains("cannot find module"){"Thiếu dependency/entrypoint"}
    else if e.contains("timeout")||e.contains("hết thời gian"){"Hết thời gian chờ"}
    else{"Cài đặt hoặc kiểm tra thất bại; xem Nhật ký phiên hiện tại."}
}
pub(super) fn record_install(state:&AppState,r:&Recipe,result:&AppResult<ManagedPackage>){
    match result{
        Ok(p)=>record(state,"install",r,&p.installed_version,if p.health.as_ref().is_some_and(|h|!h.connected){"warning"}else{"success"},
            if p.health.as_ref().is_some_and(|h|!h.connected){"Đã cài; MCP chưa vượt qua health check"}else{"Đã lưu package"}),
        Err(e)=>record(state,"install",r,&r.version,"error",classify(e)),
    }
}
#[tauri::command]
pub(crate) fn managed_history(state:State<'_,AppState>)->Vec<HistoryEntry>{
    let mut items=history(&state);items.reverse();items
}

#[derive(Serialize)]
#[serde(rename_all="camelCase")]
pub(crate) struct Diagnostic{label:String,status:String,detail:String}
fn check(label:&str,ok:bool,detail:impl Into<String>)->Diagnostic{
    Diagnostic{label:label.into(),status:if ok{"ok"}else{"error"}.into(),detail:detail.into()}
}
fn info(label:&str,status:&str,detail:impl Into<String>)->Diagnostic{
    Diagnostic{label:label.into(),status:status.into(),detail:detail.into()}
}
fn read_manifest(path:&Path)->AppResult<Value>{
    let file=fs::File::open(path).map_err(|_|"Không tìm thấy manifest")?;
    let mut data=Vec::new();
    file.take(2*1024*1024+1).read_to_end(&mut data).map_err(|e|e.to_string())?;
    if data.len()>2*1024*1024{return Err("Manifest quá lớn".into());}
    serde_json::from_slice(&data).map_err(|_|"Manifest không hợp lệ".into())
}
fn dep_dir(root:&Path,package:&Path,name:&str)->Option<PathBuf>{
    if !valid_npm(name){return None;}
    [package.join("node_modules").join(name),root.join("node_modules").join(name)]
        .into_iter().find(|p|p.join("package.json").is_file())
}
fn doctor_for(cfg:&AppConfig,state:&AppState,package:Option<&ManagedPackage>,profile:Option<&Profile>)->AppResult<Vec<Diagnostic>>{
    let mut checks=vec![];
    let (command,args)=if let Some(p)=profile{(&p.command,&p.args)}else if let Some(p)=package{(&p.command,&p.args)}else{return Err("Không tìm thấy MCP".into());};
    if profile.is_some_and(|p|p.kind!="stdio"){
        checks.push(info("Remote MCP","info","Kiểm tra kết nối qua nút Kiểm tra; không chẩn đoán runtime local."));
        return Ok(checks);
    }
    let (runtime,found)=external_runtime(cfg,command);
    checks.push(check("Runtime",found,if found{format!("Tìm thấy {runtime}")}else{format!("Không tìm thấy {runtime}; kiểm tra trang Công cụ hoặc sửa cấu hình.")}));
    if let Some(p)=package{
        let root=PathBuf::from(&p.directory);
        checks.push(check("Thư mục package",root.is_dir(),"Thư mục riêng do Kho MCP quản lý."));
        if p.recipe.source=="npm"{
            let package=root.join("node_modules").join(&p.recipe.identifier);
            let entry=args.first().map(Path::new);
            checks.push(check("Entrypoint",entry.is_some_and(|e|contained_file(&package,e).is_ok()),"File khởi chạy phải nằm trong package đã cài."));
            match read_manifest(&package.join("package.json")){
                Ok(meta)=>{
                    let name_ok=meta["name"].as_str()==Some(p.recipe.identifier.as_str());
                    let version_ok=meta["version"].as_str()==Some(p.installed_version.as_str());
                    checks.push(check("Package manifest",name_ok&&version_ok,format!("Phiên bản ghi nhận: {}",p.installed_version)));
                    match runtime::check_local_node(command,&meta){
                        Ok(true)=>checks.push(check("Node.js / npm engines",true,"Runtime đáp ứng engines trong manifest.")),
                        Ok(false)=>checks.push(check("Node.js / npm engines",false,"Cần runtime tương thích; dùng Repair hoặc cài phiên bản khác.")),
                        Err(_)=>checks.push(info("Node.js / npm engines","warning","Chưa kiểm tra được semver của runtime này.")),
                    }
                    let mut missing=vec![];let mut count=0;
                    if let Some(deps)=meta["dependencies"].as_object(){
                        for name in deps.keys(){
                            if meta["optionalDependencies"].get(name).is_some(){continue;}
                            count+=1;if dep_dir(&root,&package,name).is_none(){missing.push(name.chars().take(100).collect::<String>());}
                        }
                    }
                    let detail=if missing.is_empty(){format!("Đã thấy {count} dependency trực tiếp; chưa xác minh toàn bộ cây transitive.")}else{format!("Thiếu: {}. Dùng Repair.",missing.iter().take(15).cloned().collect::<Vec<_>>().join(", "))};
                    checks.push(check("NPM dependencies",missing.is_empty(),detail));
                    if meta["dependencies"].get("@vscode/ripgrep").is_some(){
                        let bundled=dep_dir(&root,&package,"@vscode/ripgrep").is_some_and(|d|d.join("bin/rg.exe").is_file()||d.join("bin/rg").is_file());
                        let rg=which("rg").is_some();
                        checks.push(info("Ripgrep",if bundled||rg{"ok"}else{"warning"},if bundled||rg{"Tìm thấy executable Ripgrep."}else{"Không tìm thấy Ripgrep ở vị trí thường dùng. Kiểm tra postinstall hoặc hướng dẫn nhà phát hành."}));
                    }
                }
                Err(e)=>checks.push(check("Package manifest",false,e)),
            }
        }else{
            let entry=args.first().filter(|a|Path::new(a).is_absolute());
            if let Some(entry)=entry{checks.push(check("Entrypoint",Path::new(entry).is_file(),"Kiểm tra file khởi chạy."));}
            checks.push(info("Dependencies","info","Chưa kiểm tra toàn bộ dependency Python/MCPB; dùng kiểm tra kết nối thực tế."));
        }
        let same=profile.is_none_or(|p2|p2.command==p.command&&p2.args==p.args);
        checks.push(info("Cấu hình profile",if same{"ok"}else{"warning"},if same{"Khớp bản package đã lưu."}else{"Profile đã sửa lệnh/tham số; chuyển phiên bản tự động bị khóa để không mất cấu hình."}));
        if !p.recipe.required_env.is_empty(){
            let keys=if let Some(p)=profile{secret_env::load(&state.config_path,&p.id)?.into_keys().collect::<Vec<_>>()}else{vec![]};
            let missing=p.recipe.required_env.iter().filter(|k|!keys.iter().any(|x|x.eq_ignore_ascii_case(k))).cloned().collect::<Vec<_>>();
            checks.push(info("ENV bắt buộc",if missing.is_empty(){"ok"}else{"warning"},if missing.is_empty(){"Đã lưu các tên ENV bắt buộc.".into()}else{format!("Cần cấu hình: {}",missing.join(", "))}));
        }
        if let Some(h)=&p.health{checks.push(info("Health check lúc cài",if h.connected{"ok"}else{"warning"},format!("{} tools; chạy kiểm tra mới để xác nhận.",h.tools)));}
    }else if let Some(p)=profile{
        let ext=external_info(cfg,p,false);
        if let Some(found)=ext.entry_found{checks.push(check("Entrypoint",found,"Kiểm tra file script local."));}
        if ext.source=="Node.js local"{
            if let Some(entry)=external_script(p,&ext.source){
                if entry.components().any(|c|c.as_os_str().eq_ignore_ascii_case("node_modules")){
                    if let Some(meta)=entry.ancestors().skip(1).take(6).filter_map(|d|read_manifest(&d.join("package.json")).ok()).find(|m|m["name"].is_string()){
                        match runtime::check_local_node(command,&meta){
                            Ok(true)=>checks.push(check("Node.js / npm engines",true,"Runtime đáp ứng engines của package cài bên ngoài.")),
                            Ok(false)=>checks.push(check("Node.js / npm engines",false,format!("Package yêu cầu Node.js {}; kiểm tra runtime hoặc cài bằng Kho MCP.",meta["engines"]["node"].as_str().unwrap_or("*")))),
                            Err(_)=>checks.push(info("Node.js / npm engines","warning","Chưa xác minh được semver của runtime.")),
                        }
                    }
                }
            }
        }
        checks.push(info("Nguồn cài bên ngoài","info","Doctor chỉ đọc trạng thái; không tự sửa hoặc xóa package bên ngoài."));
    }
    for (name,program) in [("Git","git"),("Docker","docker"),("Ripgrep hệ thống","rg")]{
        checks.push(info(name,"info",if which(program).is_some(){"Có trên PATH (chưa xác định package có yêu cầu hay không)."}else{"Không có trên PATH; chỉ cài nếu nhà phát hành yêu cầu."}));
    }
    Ok(checks)
}
#[tauri::command]
pub(crate) async fn managed_doctor(app:AppHandle,id:String,is_package:bool)->AppResult<Vec<Diagnostic>>{
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
        let package=if is_package{Some(load_one(&state,&id)?)}else{None};
        let profile=cfg.profiles.iter().find(|p|if is_package{package_ref(p)==id}else{p.id==id});
        doctor_for(&cfg,&state,package.as_ref(),profile)
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
pub(crate) async fn managed_switch_version(app:AppHandle,profile_id:String,target_id:String,consent:bool)->AppResult<String>{
    if !consent{return Err("Cần xác nhận chuyển phiên bản và khởi chạy thử MCP".into());}
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
        {
            let mut p=state.processes.lock().map_err(|e|e.to_string())?;
            if is_alive(&mut p.gateway)||is_alive(&mut p.tunnel){return Err("Dừng Gateway/Tunnel trước khi chuyển phiên bản".into());}
        }
        let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
        let old=cfg.profiles.iter().find(|p|p.id==profile_id).cloned().ok_or("Không tìm thấy profile")?;
        if old.folder_access.is_some(){return Err("Profile đang dùng chế độ file-only. Chuyển phiên bản gốc không cần thiết; hãy cấu hình lại nếu muốn dùng server gốc.".into());}
        let current=load_one(&state,package_ref(&old))?;let target=load_one(&state,&target_id)?;
        if current.id==target.id{return Err("Đây là phiên bản đang dùng".into());}
        if current.recipe.source!=target.recipe.source||current.recipe.identifier!=target.recipe.identifier||current.recipe.args!=target.recipe.args{
            return Err("Bản đích phải cùng package và tham số; không tự đổi cấu hình.".into());
        }
        if old.kind!="stdio"||old.command!=current.command||old.args!=current.args{return Err("Profile đã sửa lệnh/tham số; chuyển thủ công để tránh mất cấu hình.".into());}
        if cfg.profiles.iter().any(|p|p.id!=profile_id&&package_ref(p)==target_id){return Err("Bản đích đang được profile khác sử dụng.".into());}
        let mut candidate=old.clone();
        candidate.command=target.command.clone();candidate.args=target.args.clone();candidate.managed_package_id=Some(target.id.clone());
        let env=secret_env::load(&state.config_path,&old.id)?;
        if target.recipe.required_env.iter().any(|k|!env.keys().any(|x|x.eq_ignore_ascii_case(k))){return Err("Chưa cấu hình đủ ENV bắt buộc cho bản đích.".into());}
        emit_log(&app,"Installer","Đang kiểm tra bản đích local trước khi chuyển");
        let (result,stderr)=probe_stdio_env(&cfg,&candidate,&env);
        let warnings=warning_lines(&stderr);
        match result{
            Ok((_,tools)) if !tools.is_empty()&&!has_error_lines(&warnings)=>{},
            other=>{
                let message=match other{Ok((_,t))=>format!("{} tools; {}",t.len(),warnings.join("\n")),Err(e)=>e};
                record(&state,"switch",&target.recipe,&target.installed_version,"error","Bản đích chưa vượt qua health check; giữ nguyên bản cũ.");
                return Err(format!("Không chuyển phiên bản; bản cũ vẫn giữ nguyên.\n{message}"));
            }
        }
        let mut processes=state.processes.lock().map_err(|e|e.to_string())?;
        if is_alive(&mut processes.gateway)||is_alive(&mut processes.tunnel){return Err("Gateway đã chạy; chưa chuyển phiên bản.".into());}
        let mut cfg=state.config.lock().map_err(|e|e.to_string())?;
        let mut next=cfg.clone();
        if next.profiles.iter().any(|p|p.id!=profile_id&&package_ref(p)==target_id){return Err("Bản đích đã được gắn profile khác.".into());}
        let p=next.profiles.iter_mut().find(|p|p.id==profile_id).ok_or("Profile đã bị xóa")?;
        if package_ref(p)!=current.id||p.command!=old.command||p.args!=old.args||p.kind!=old.kind||p.slug!=old.slug||p.name!=old.name||p.enabled!=old.enabled{return Err("Profile đã thay đổi; hãy thử lại.".into());}
        candidate.enabled=false;
        *p=candidate;
        persist(&state,&next)?;*cfg=next;
        record(&state,"switch",&target.recipe,&target.installed_version,"success","Kiểm tra local OK; giữ bản cũ, profile tắt để người dùng bật lại.");
        Ok(target.installed_version)
    }).await.map_err(|e|e.to_string())?
}

#[derive(Clone,Serialize,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct BackupProfile{name:String,slug:String,kind:String,command:String,args:Vec<String>,url:String,env_keys:Vec<String>}
#[derive(Serialize,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct Backup{schema:u32,recipes:Vec<Recipe>,profiles:Vec<BackupProfile>,omitted_bundles:usize,omitted_profiles:usize,includes_launch_config:bool}
fn backup_path(path:&str)->AppResult<PathBuf>{
    let path=PathBuf::from(path);
    if !path.is_absolute()||!path.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("json")){return Err("Chọn file JSON với đường dẫn tuyệt đối.".into());}
    Ok(path)
}
fn validate_backup(b:&Backup)->AppResult<()>{
    if b.schema!=1||b.recipes.len()>300||b.profiles.len()>300{return Err("Định dạng backup không hợp lệ".into());}
    for r in &b.recipes{if !matches!(r.source.as_str(),"npm"|"pypi"){return Err("Backup chỉ chứa recipe npm/PyPI".into());}validate(r)?;}
    for p in &b.profiles{
        if p.name.len()>160||p.slug.len()>64||p.args.len()>100||p.args.iter().any(|s|s.len()>8192||s.contains('\0'))||p.command.len()>8192||p.url.len()>8192||p.env_keys.len()>100||p.env_keys.iter().any(|k|!secret_env::valid_key(k)){return Err("Profile backup không hợp lệ".into());}
        validate_profile(&Profile{id:String::new(),name:p.name.clone(),slug:p.slug.clone(),kind:p.kind.clone(),command:p.command.clone(),args:p.args.clone(),url:p.url.clone(),enabled:false,managed_package_id:None,folder_access:None})?;
    }
    Ok(())
}
#[tauri::command]
pub(crate) fn managed_export_backup(state:State<'_,AppState>,path:String,include_launch_config:bool,consent:bool)->AppResult<Backup>{
    if !consent{return Err("Cần xác nhận xuất backup".into());}
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
    let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
    let packages=list(&state)?;
    let mut backup=Backup{schema:1,recipes:vec![],profiles:vec![],omitted_bundles:0,omitted_profiles:0,includes_launch_config:include_launch_config};
    for p in &packages{
        if cfg.profiles.iter().any(|x|package_ref(x)==p.id&&x.folder_access.is_some()){backup.omitted_profiles+=1;continue;}
        if p.recipe.source=="mcpb"{backup.omitted_bundles+=1;continue;}
        let mut r=p.recipe.clone();r.version=p.installed_version.clone();
        if let Some(profile)=cfg.profiles.iter().find(|x|package_ref(x)==p.id){
            r.name=profile.name.clone();r.slug=profile.slug.clone();
            for k in secret_env::load(&state.config_path,&profile.id)?.into_keys(){if !r.required_env.contains(&k){r.required_env.push(k);}}
        }
        if !include_launch_config{r.args.clear();}
        backup.recipes.push(r);
    }
    for p in cfg.profiles.iter().filter(|p|!packages.iter().any(|m|m.id==package_ref(p))){
        if p.folder_access.is_some()||!include_launch_config{backup.omitted_profiles+=1;continue;}
        backup.profiles.push(BackupProfile{name:p.name.clone(),slug:p.slug.clone(),kind:p.kind.clone(),command:p.command.clone(),args:p.args.clone(),url:p.url.clone(),env_keys:secret_env::load(&state.config_path,&p.id)?.into_keys().collect()});
    }
    validate_backup(&backup)?;
    let path=backup_path(&path)?;
    let data=serde_json::to_vec_pretty(&backup).map_err(|e|e.to_string())?;
    if data.len()>2*1024*1024{return Err("Backup quá lớn".into());}
    let mut file=fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e|format!("Không ghi đè file đã có: {e}"))?;
    file.write_all(&data).and_then(|_|file.sync_all()).map_err(|e|e.to_string())?;
    Ok(backup)
}
#[tauri::command]
pub(crate) fn managed_import_backup(path:String)->AppResult<Backup>{
    let path=backup_path(&path)?;
    let file=fs::File::open(path).map_err(|e|e.to_string())?;
    let mut data=Vec::new();
    file.take(2*1024*1024+1).read_to_end(&mut data).map_err(|e|e.to_string())?;
    if data.len()>2*1024*1024{return Err("Backup quá lớn".into());}
    let backup:Backup=serde_json::from_slice(&data).map_err(|_|"Không phải backup MCP Tunnel Manager schema 1")?;
    validate_backup(&backup)?;
    Ok(backup)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn history_error_classifier(){assert!(classify("npm error EBADENGINE").contains("Runtime"));assert!(classify("EPERM").contains("Quyền"));}
    #[test] fn backup_rejects_bad_schema(){let b=Backup{schema:9,recipes:vec![],profiles:vec![],omitted_bundles:0,omitted_profiles:0,includes_launch_config:false};assert!(validate_backup(&b).is_err());}
}