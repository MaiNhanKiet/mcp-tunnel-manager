//! Managed installations. Each package lives in a UUID directory and never edits a live Gateway.
use super::*;
use std::io::Read;
#[path = "managed_runtime.rs"]
mod runtime;
#[path = "managed_ops.rs"]
pub(crate) mod ops;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Recipe {
    name: String,
    slug: String,
    source: String,
    identifier: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    entrypoint: String,
    #[serde(default)]
    python: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    required_env: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManagedPackage {
    id: String,
    recipe: Recipe,
    installed_version: String,
    command: String,
    args: Vec<String>,
    directory: String,
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default)]
    health: Option<InstallHealth>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallHealth {
    connected: bool,
    tools: usize,
    message: String,
}

fn root(state: &AppState) -> PathBuf {
    state.config_path.parent().unwrap_or(Path::new(".")).join("managed-servers")
}
fn valid_id(id: &str) -> bool { uuid::Uuid::parse_str(id).is_ok() && id.len() == 36 }
fn slug_ok(slug: &str) -> bool {
    !slug.is_empty() && slug.len() <= 64 && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}
fn name_part(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}
fn valid_npm(s: &str) -> bool {
    if let Some(t) = s.strip_prefix('@') {
        t.split_once('/').is_some_and(|(scope, name)| name_part(scope) && name_part(name))
    } else { name_part(s) }
}
fn valid_version(s: &str) -> bool {
    s.is_empty() || (s.len() <= 64 && s.as_bytes()[0].is_ascii_digit()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '!' | '_')))
}
fn validate(r: &Recipe) -> AppResult<()> {
    if r.name.trim().is_empty() || r.name.len() > 160 || !slug_ok(&r.slug) { return Err("Tên hoặc slug không hợp lệ (a-z, 0-9, dấu -)".into()); }
    if !valid_version(&r.version) { return Err("Nhập một phiên bản cụ thể hoặc để trống để lấy bản mặc định".into()); }
    if !r.entrypoint.is_empty() && !name_part(&r.entrypoint) { return Err("Tên executable/entrypoint không hợp lệ".into()); }
    if r.required_env.len()>100 || r.required_env.iter().any(|k|!secret_env::valid_key(k)) {return Err("Tên ENV yêu cầu không hợp lệ".into());}
    if r.args.len() > 100 || r.args.iter().any(|a| a.len() > 8192 || a.contains('\0')) { return Err("Tham số không hợp lệ".into()); }
    match r.source.as_str() {
        "npm" if valid_npm(&r.identifier) => Ok(()),
        "pypi" if name_part(&r.identifier) && (r.python.is_empty() || matches!(r.python.as_str(), "3.10" | "3.11" | "3.12" | "3.13" | "3.14")) => Ok(()),
        "mcpb" if Path::new(&r.identifier).is_absolute() && Path::new(&r.identifier).is_file() &&
            Path::new(&r.identifier).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mcpb") || e.eq_ignore_ascii_case("dxt")) => Ok(()),
        _ => Err("Nguồn cài không hợp lệ. Chỉ nhận tên gói npm/PyPI hoặc file MCPB/DXT cục bộ.".into()),
    }
}

fn find_uv() -> Option<PathBuf> {
    which("uv").or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        .map(|p| p.join("Microsoft/WinGet/Links/uv.exe")).filter(|p| p.is_file()))
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from)
        .map(|p| p.join(".local/bin/uv.exe")).filter(|p| p.is_file()))
}
fn runtime_status(cfg: &AppConfig) -> Value {
    let node = node_program(cfg);
    let uv = find_uv();
    let python = which("python").filter(|p| !path_string(p.clone()).to_lowercase().contains("windowsapps"));
    let node_v = version(&node, "--version");
    let npm_v = version(&npm_program(cfg), "--version");
    let uv_v = uv.as_ref().and_then(|p| version(&path_string(p.clone()), "--version"));
    json!({
        "node": node_v, "npm": npm_v,
        "uv": uv_v, "python": python.as_ref().and_then(|p| version(&path_string(p.clone()), "--version")),
        "git": which("git").and_then(|p| version(&path_string(p), "--version")),
        "winget": which("winget").is_some(),
        "uvPath": uv.map(path_string)
    })
}

fn run(app: &AppHandle, mut cmd: Command, label: &str) -> AppResult<()> {
    emit_log(app, "Installer", format!("Bắt đầu: {label}"));
    let mut child = ManagedChild::spawn(cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())).map_err(|e| format!("{label}: {e}"))?;
    let tail = Arc::new(Mutex::new(VecDeque::<String>::new()));
    fn collect<R: std::io::Read + Send + 'static>(app: AppHandle, reader: R, tail: Arc<Mutex<VecDeque<String>>>) {
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let short: String = line.chars().take(1200).collect();
                if let Ok(mut q) = tail.lock() {
                    if q.len() >= 12 { q.pop_front(); }
                    q.push_back(short.clone());
                }
                emit_log(&app, "Installer", short);
            }
        });
    }
    if let Some(out) = child.stdout.take() { collect(app.clone(), out, tail.clone()); }
    if let Some(err) = child.stderr.take() { collect(app.clone(), err, tail.clone()); }
    let detail = || tail.lock().map(|q| q.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap_or_default();
    let until = Instant::now() + Duration::from_secs(600);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => { emit_log(app, "Installer", format!("Hoàn tất: {label}")); return Ok(()); }
            Ok(Some(status)) => { thread::sleep(Duration::from_millis(180)); return Err(format!("{label} thất bại ({status}).\n{}",detail())); }
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(200)),
            Ok(None) => { kill_child(&mut Some(child)); return Err(format!("{label}: hết thời gian chờ (10 phút).\n{}",detail())); }
            Err(e) => { kill_child(&mut Some(child)); return Err(format!("{e}\n{}",detail())); }
        }
    }
}
fn contained_file(base: &Path, file: &Path) -> AppResult<()> {
    let b = fs::canonicalize(base).map_err(|e| e.to_string())?;
    let f = fs::canonicalize(file).map_err(|e| e.to_string())?;
    if !f.starts_with(&b) || !f.is_file() { return Err("Entrypoint không nằm trong package đã cài".into()); }
    Ok(())
}
fn choose_entry(mut entries: Vec<(String, String)>, requested: &str, default: &str) -> AppResult<String> {
    entries.sort();
    if !requested.is_empty() {
        return entries.iter().find(|(n, _)| n == requested).map(|(_,v)|v.clone())
            .ok_or_else(|| format!("Không tìm thấy entrypoint {requested}. Có: {}", entries.iter().map(|(n,_)|n.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if let Some((_,v)) = entries.iter().find(|(n,_)|n == default) { return Ok(v.clone()); }
    if entries.len() == 1 { return Ok(entries.remove(0).1); }
    Err(format!("Hãy nhập tên entrypoint. Có: {}", entries.iter().map(|(n,_)|n.as_str()).collect::<Vec<_>>().join(", ")))
}
fn npm_install(app: &AppHandle, cfg: &AppConfig, state: &AppState, r: &Recipe, dir: &Path, allow_scripts: bool) -> AppResult<(String, String, Vec<String>, Vec<String>)> {
    emit_log(app, "Installer", "Kiểm tra metadata và runtime NPM");
    let (plan, runtime) = runtime::plan(cfg,state,r,false)?;
    let (node,npm_cli) = runtime.ok_or("Node.js/npm không tương thích. Quay lại bước xác nhận để cài runtime phù hợp.")?;
    let mut cmd = windows_command(&node);
    cmd.arg(npm_cli);
    fs::write(dir.join("package.json"), "{\"name\":\"managed-mcp-package\",\"version\":\"1.0.0\",\"private\":true}").map_err(|e|e.to_string())?;
    let spec = format!("{}@{}",r.identifier,plan.version);
    cmd.arg("install").arg("--prefix").arg(dir)
        .args(["--save-exact", "--engine-strict", "--force=false", "--no-audit", "--no-fund", "--registry=https://registry.npmjs.org"]);
    if allow_scripts { cmd.args(["--ignore-scripts=false","--foreground-scripts"]); }
    else { cmd.arg("--ignore-scripts"); }
    cmd.arg(&spec).current_dir(dir);
    if let Some(parent)=Path::new(&node).parent() {
        cmd.env("PATH",format!("{};{}",parent.to_string_lossy(),std::env::var("PATH").unwrap_or_default()));
    }
    run(app, cmd, &format!("npm install {spec} ({})",if allow_scripts {"lifecycle scripts được cho phép"} else {"không chạy lifecycle scripts"}))?;
    let package = dir.join("node_modules").join(&r.identifier);
    let manifest: Value = serde_json::from_slice(&fs::read(package.join("package.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    let default = r.identifier.rsplit('/').next().unwrap_or(&r.identifier);
    let entries = match &manifest["bin"] {
        Value::String(s) => vec![(default.to_string(),s.clone())],
        Value::Object(m) => m.iter().filter_map(|(k,v)|v.as_str().map(|s|(k.clone(),s.to_string()))).collect(),
        _ => vec![],
    };
    let entry = package.join(choose_entry(entries, &r.entrypoint, default)?);
    contained_file(&package, &entry)?;
    emit_log(app, "Installer", format!("Entrypoint: {}",entry.display()));
    let mut args = vec![path_string(entry)];
    args.extend(r.args.clone());
    let notes=vec![format!("Node.js: {}",version(&node,"--version").unwrap_or_default()),
        if allow_scripts {"Lifecycle scripts được người dùng cho phép.".into()} else {"Lifecycle scripts bị tắt. Nếu MCP cần postinstall, cài lại sau khi kiểm tra nguồn và xác nhận scripts.".into()}];
    Ok((manifest["version"].as_str().unwrap_or("unknown").to_string(),node,args,notes))
}
fn normalize_name(s: &str) -> String {
    s.to_ascii_lowercase().split(|c:char|matches!(c,'-'|'_'|'.')).filter(|s|!s.is_empty()).collect::<Vec<_>>().join("-")
}
fn python_install(app: &AppHandle, r: &Recipe, dir: &Path) -> AppResult<(String, String, Vec<String>, Vec<String>)> {
    let uv = path_string(find_uv().ok_or("Chưa có uv. Cài uv ở Kho MCP → Runtime.")?);
    let venv = dir.join("venv");
    let py_version = if r.python.is_empty() { "3.12" } else { &r.python };
    let mut cmd = windows_command(&uv);
    cmd.args(["venv","--python",py_version]).arg(&venv).current_dir(dir);
    run(app,cmd,"uv venv (môi trường riêng)")?;
    let python = venv.join("Scripts/python.exe");
    if !python.is_file() { return Err("Không tìm thấy Python trong venv".into()); }
    let spec = if r.version.is_empty() { r.identifier.clone() } else { format!("{}=={}",r.identifier,r.version) };
    let mut cmd = windows_command(&uv);
    cmd.args(["pip","install","--python"]).arg(&python).args(["--only-binary",":all:","--index-url","https://pypi.org/simple"]).arg(&spec).current_dir(dir);
    run(app,cmd,&format!("uv pip install {spec} (chỉ wheel)"))?;
    let site = venv.join("Lib/site-packages");
    let mut installed = None;
    for entry in fs::read_dir(&site).map_err(|e|e.to_string())?.flatten() {
        let p=entry.path();
        if !p.file_name().and_then(|n|n.to_str()).is_some_and(|n|n.ends_with(".dist-info")) { continue; }
        let meta = fs::read_to_string(p.join("METADATA")).unwrap_or_default();
        let name=meta.lines().find_map(|l|l.strip_prefix("Name: ")).unwrap_or("");
        if normalize_name(name)!=normalize_name(&r.identifier) { continue; }
        let ver=meta.lines().find_map(|l|l.strip_prefix("Version: ")).unwrap_or("unknown").to_string();
        let ini=fs::read_to_string(p.join("entry_points.txt")).unwrap_or_default();
        let mut section=false;
        let mut entries=vec![];
        for line in ini.lines().map(str::trim) {
            if line.starts_with('[') { section=line=="[console_scripts]"; }
            else if section { if let Some((n,_))=line.split_once('=') { let n=n.trim(); if name_part(n) { entries.push((n.to_string(),n.to_string())); } } }
        }
        installed=Some((ver,entries)); break;
    }
    let (ver, entries)=installed.ok_or("Không đọc được metadata package Python")?;
    let name=choose_entry(entries,&r.entrypoint,&r.identifier)?;
    let entry=venv.join("Scripts").join(format!("{name}.exe"));
    contained_file(&venv,&entry)?;
    Ok((ver,path_string(entry),r.args.clone(),vec!["Môi trường Python riêng được quản lý bằng uv; chỉ cài wheel, không chạy build script từ sdist.".into()]))
}

// A local bundle is never executed during installation. A fixed PowerShell script validates
// paths before extraction (Windows .NET ZIP reader). Only simple manifests are supported.
const EXTRACT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$source = $env:MCP_BUNDLE_SOURCE
$dest = [IO.Path]::GetFullPath($env:MCP_BUNDLE_DEST)
$root = $dest.TrimEnd('\') + '\'
$zip = [IO.Compression.ZipFile]::OpenRead($source)
try {
  if ($zip.Entries.Count -gt 100000) { throw 'Archive has too many entries' }
  $total = [long]0
  $seen = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::OrdinalIgnoreCase)
  foreach ($e in $zip.Entries) {
    $n = $e.FullName.Replace('\','/')
    $isDir = $n.EndsWith('/')
    $n = $n.TrimEnd('/')
    if (!$n -or $n.StartsWith('/') -or $n.Contains(':')) { throw 'Unsafe archive path' }
    foreach($part in $n.Split('/')) {
      if (!$part -or $part -eq '.' -or $part -eq '..' -or $part.EndsWith('.') -or $part.EndsWith(' ') -or $part.IndexOfAny([IO.Path]::GetInvalidFileNameChars()) -ge 0 -or $part -match '^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\.|$)') { throw 'Unsafe archive entry name' }
    }
    if ((($e.ExternalAttributes -shr 16) -band 61440) -eq 40960 -or ($e.ExternalAttributes -band 1024) -ne 0) { throw 'Archive contains a link or reparse point' }
    $p = [IO.Path]::GetFullPath([IO.Path]::Combine($dest,$n))
    if (!$p.StartsWith($root,[StringComparison]::OrdinalIgnoreCase) -or !$seen.Add($p)) { throw 'Duplicate or unsafe archive path' }
    $total += $e.Length
    if ($total -gt 2147483648) { throw 'Archive exceeds 2 GiB extracted size' }
    if ($isDir) { [IO.Directory]::CreateDirectory($p) | Out-Null; continue }
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($p)) | Out-Null
    [IO.Compression.ZipFileExtensions]::ExtractToFile($e,$p,$false)
  }
} finally { $zip.Dispose() }
"#;
fn bundle_install(app: &AppHandle, cfg: &AppConfig, r: &Recipe, dir: &Path) -> AppResult<(String, String, Vec<String>, Vec<String>)> {
    let bundle=dir.join("bundle");
    fs::create_dir(&bundle).map_err(|e|e.to_string())?;
    let mut cmd=windows_command("powershell.exe");
    cmd.args(["-NoProfile","-NonInteractive","-Command",EXTRACT])
        .env("MCP_BUNDLE_SOURCE",&r.identifier).env("MCP_BUNDLE_DEST",&bundle);
    run(app,cmd,"Giải nén MCPB/DXT an toàn")?;
    let manifest:Value=serde_json::from_slice(&fs::read(bundle.join("manifest.json")).map_err(|_|"MCPB thiếu manifest.json")?).map_err(|e|e.to_string())?;
    if manifest["compatibility"]["platforms"].as_array().is_some_and(|a|!a.iter().any(|p|p.as_str()==Some("win32"))) { return Err("Bundle không khai báo hỗ trợ Windows".into()); }
    let server=&manifest["server"];
    let mut config=server["mcp_config"].clone();
    if let Some(override_cfg)=config["platform_overrides"]["win32"].as_object().cloned() {
        let obj=config.as_object_mut().ok_or("MCPB thiếu mcp_config")?;
        for (k,v) in override_cfg { obj.insert(k,v); }
    }
    if config["env"].as_object().is_some_and(|e|!e.is_empty()) || manifest["user_config"].as_object().is_some_and(|e|!e.is_empty()) {
        return Err("Bundle cần env/user_config. Bản này chưa quản lý biến bí mật; dùng cấu hình thủ công theo tài liệu MCP.".into());
    }
    let substitute=|s:&str| -> AppResult<String> {
        let v=s.replace("\u{24}{__dirname}",&path_string(bundle.clone())).replace("\u{24}{pathSeparator}","\\").replace("\u{24}{/}","\\");
        if v.contains("\u{24}{") { return Err("Bundle còn biến cấu hình chưa được hỗ trợ".into()); }
        Ok(v)
    };
    let raw=config["command"].as_str().ok_or("MCPB thiếu command")?;
    let command=match raw {
        "node" | "node.exe" => { let p=node_program(cfg); if version(&p,"--version").is_none(){return Err("Cần Node.js".into())} p },
        "python" | "python3" | "python.exe" => path_string(which("python").filter(|p|!path_string(p.clone()).to_lowercase().contains("windowsapps")).ok_or("Cần Python")?),
        _ => {
            let expanded=substitute(raw)?;
            let mut p=if Path::new(&expanded).is_absolute(){PathBuf::from(expanded)}else{bundle.join(expanded)};
            if p.extension().is_none(){p.set_extension("exe");}
            if !p.extension().and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("exe")){return Err("Bundle chỉ hỗ trợ binary .exe, Node hoặc Python".into())}
            contained_file(&bundle,&p)?; path_string(p)
        }
    };
    let mut args=vec![];
    if let Some(values)=config["args"].as_array() {
        for value in values { args.push(substitute(value.as_str().ok_or("MCPB args không hợp lệ")?)?); }
    }
    if matches!(raw,"node"|"node.exe"|"python"|"python3"|"python.exe") {
        let entry=args.first().ok_or("Bundle cần entrypoint trong args")?;
        if !Path::new(entry).is_absolute(){return Err("Bundle cần entrypoint tuyệt đối từ biến thư mục bundle".into())}
        contained_file(&bundle,Path::new(entry))?;
    }
    args.extend(r.args.clone());
    Ok((manifest["version"].as_str().unwrap_or("unknown").to_string(),command,args,vec!["Bundle cục bộ đã giải nén; không chạy mã trong lúc cài. Kiểm tra nhà phát hành trước khi bật.".into()]))
}

fn load_one(state: &AppState, id: &str) -> AppResult<ManagedPackage> {
    if !valid_id(id) { return Err("ID package không hợp lệ".into()); }
    let dir=root(state).join(id);
    let rec:ManagedPackage=serde_json::from_slice(&fs::read(dir.join("record.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    if rec.id!=id || Path::new(&rec.directory)!=dir { return Err("Metadata package không khớp".into()); }
    Ok(rec)
}
fn list(state: &AppState) -> AppResult<Vec<ManagedPackage>> {
    let base=root(state);
    fs::create_dir_all(&base).map_err(|e|e.to_string())?;
    let mut records=vec![];
    for item in fs::read_dir(&base).map_err(|e|e.to_string())?.flatten() {
        if let Some(id)=item.file_name().to_str() { if valid_id(id) && item.path().join("record.json").is_file() { records.push(load_one(state,id)?); } }
    }
    records.sort_by(|a,b|a.recipe.name.to_lowercase().cmp(&b.recipe.name.to_lowercase()));
    Ok(records)
}
fn install_sync(app: &AppHandle, state: &AppState, recipe: Recipe, allow_scripts: bool, health_check: bool) -> AppResult<ManagedPackage> {
    let _guard=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
    validate(&recipe)?;
    let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
    let base=root(state);
    fs::create_dir_all(&base).map_err(|e|e.to_string())?;
    let id=uuid::Uuid::new_v4().to_string();
    let dir=base.join(&id);
    fs::create_dir(&dir).map_err(|e|e.to_string())?;
    let history_recipe=recipe.clone();
    let result=(||{
        let (installed_version,command,args,notes)=match recipe.source.as_str(){
            "npm"=>npm_install(app,&cfg,state,&recipe,&dir,allow_scripts)?,
            "pypi"=>python_install(app,&recipe,&dir)?,
            "mcpb"=>bundle_install(app,&cfg,&recipe,&dir)?,
            _=>return Err("Nguồn không hợp lệ".into()),
        };
        let health=if health_check {
            emit_log(app,"Installer","Kiểm tra MCP local: initialize → tools/list (không gọi tool)");
            let profile=Profile{id:id.clone(),name:recipe.name.clone(),slug:recipe.slug.clone(),kind:"stdio".into(),command:command.clone(),args:args.clone(),url:String::new(),enabled:false,managed_package_id:None,folder_access:None};
            let (result,stderr)=if recipe.required_env.is_empty(){probe_stdio(&cfg,&profile)}else{(Err("Package cần ENV; cấu hình ENV sau khi thêm profile rồi kiểm tra lại.".into()),vec![])};
            let warnings=warning_lines(&stderr);
            let health=match result {
                Ok((server,tools)) if !tools.is_empty() && !has_error_lines(&warnings) => InstallHealth{connected:true,tools:tools.len(),message:format!("{server}: {} tools",tools.len())},
                Ok((server,tools)) => InstallHealth{connected:false,tools:tools.len(),message:format!("{server}: {} tools. {}",tools.len(),if warnings.is_empty() {"Không có tool để xác nhận.".into()} else {warnings.join("\n")})},
                Err(e) => InstallHealth{connected:false,tools:0,message:format!("{e}\n{}",warnings.join("\n"))}
            };
            emit_log(app,"Installer",format!("Kiểm tra MCP: {}",health.message));
            Some(health)
        } else {None};
        let rec=ManagedPackage {id,recipe,installed_version,command,args,directory:path_string(dir.clone()),notes,health};
        fs::write(dir.join("record.json"),serde_json::to_vec_pretty(&rec).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        emit_log(app,"Installer",format!("Đã cài {} v{}",rec.recipe.name,rec.installed_version));
        Ok(rec)
    })();
    if result.is_err(){let _=fs::remove_dir_all(&dir);}
    ops::record_install(state,&history_recipe,&result);
    result
}
#[tauri::command]
pub(crate) async fn managed_runtime(app:AppHandle)->AppResult<Value>{
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>(); let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
        let mut status=runtime_status(&cfg);
        status["managedNodes"]=json!(runtime::installed_versions(&state));
        Ok(status)
    }).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub(crate) async fn managed_install_uv(app:AppHandle, consent:bool)->AppResult<Value>{
    if !consent {return Err("Cần xác nhận cài uv".into());}
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();
        let _guard=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
        if find_uv().is_none(){
            let winget=path_string(which("winget").ok_or("Không tìm thấy WinGet")?);
            let mut cmd=windows_command(&winget);
            cmd.args(["install","--id","astral-sh.uv","--exact","--accept-package-agreements","--accept-source-agreements","--disable-interactivity"]);
            run(&app,cmd,"WinGet: cài uv")?;
        }
        let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
        Ok(runtime_status(&cfg))
    }).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub(crate) fn managed_list(state:State<'_,AppState>)->AppResult<Vec<ManagedPackage>>{list(&state)}
#[tauri::command]
pub(crate) async fn managed_npm_preflight(app:AppHandle,recipe:Recipe)->AppResult<runtime::NpmPlan>{
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();
        let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
        Ok(runtime::plan(&cfg,&state,&recipe,true)?.0)
    }).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub(crate) async fn managed_install_node_version(app:AppHandle,recipe:Recipe,consent:bool)->AppResult<runtime::NpmPlan>{
    if !consent{return Err("Cần xác nhận tải Node.js riêng".into());}
    tauri::async_runtime::spawn_blocking(move||runtime::install_runtime(&app,&app.state::<AppState>(),&recipe)).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub(crate) async fn managed_install(app:AppHandle,recipe:Recipe,consent:bool,allow_scripts:Option<bool>,health_check:Option<bool>)->AppResult<ManagedPackage>{
    if !consent{return Err("Cần xác nhận nguồn package và quyền chạy mã".into());}
    if recipe.source=="npm" && recipe.version.is_empty() {return Err("Cần kiểm tra và xác nhận phiên bản NPM trước khi cài.".into());}
    tauri::async_runtime::spawn_blocking(move||install_sync(&app,&app.state::<AppState>(),recipe,allow_scripts.unwrap_or(false),health_check.unwrap_or(false))).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub(crate) fn managed_attach(state:State<'_,AppState>,id:String)->AppResult<String>{
    let _guard=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
    let rec=load_one(&state,&id)?;
    let mut processes=state.processes.lock().map_err(|e|e.to_string())?;
    if is_alive(&mut processes.gateway){return Err("Dừng Gateway trước khi thêm profile. Package đã cài được giữ lại.".into());}
    let mut cfg=state.config.lock().map_err(|e|e.to_string())?;
    if let Some(p)=cfg.profiles.iter().find(|p|package_ref(p)==id){return Ok(p.id.clone());}
    let profile_id=uuid::Uuid::new_v4().to_string();
    if cfg.profiles.iter().any(|p|p.slug==rec.recipe.slug){return Err("Slug đã tồn tại. Đổi hoặc xóa profile cũ trước.".into());}
    let mut next=cfg.clone();
    next.profiles.push(Profile{id:profile_id.clone(),name:rec.recipe.name,slug:rec.recipe.slug,kind:"stdio".into(),command:rec.command,args:rec.args,url:String::new(),enabled:false,managed_package_id:Some(id),folder_access:None});
    persist(&state,&next)?; *cfg=next; Ok(profile_id)
}
#[tauri::command]
pub(crate) fn managed_remove(state:State<'_,AppState>,id:String,consent:bool)->AppResult<()>{
    if !consent{return Err("Cần xác nhận gỡ package".into());}
    let _guard=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
    let rec=load_one(&state,&id)?;
    let dir=root(&state).join(&id);
    let mut processes=state.processes.lock().map_err(|e|e.to_string())?;
    if is_alive(&mut processes.gateway){return Err("Dừng Gateway trước khi gỡ package".into());}
    let cfg=state.config.lock().map_err(|e|e.to_string())?;
    let needle=rec.directory.to_lowercase();
    if cfg.profiles.iter().any(|p|package_ref(p)==id || p.command.to_lowercase().contains(&needle) || p.args.iter().any(|a|a.to_lowercase().contains(&needle))) { return Err("Package đang được profile tham chiếu. Xóa profile tương ứng trong MCP Servers trước.".into()); }
    let real=fs::canonicalize(&dir).map_err(|e|e.to_string())?;
    let base=fs::canonicalize(root(&state)).map_err(|e|e.to_string())?;
    if real.parent()!=Some(base.as_path()){return Err("Thư mục package không hợp lệ".into());}
    fs::remove_dir_all(dir).map_err(|e|e.to_string())
}
#[tauri::command]
pub(crate) async fn managed_registry(search:String,cursor:Option<String>)->AppResult<Value>{
    if search.len()>200 || cursor.as_ref().is_some_and(|c|c.len()>4096){return Err("Từ khóa không hợp lệ".into());}
    tauri::async_runtime::spawn_blocking(move||{
        let mut req=ureq::get("https://registry.modelcontextprotocol.io/v0.1/servers").query("limit","24").query("version","latest").query("search",&search).timeout(Duration::from_secs(18));
        if let Some(c)=cursor{req=req.query("cursor",&c);}
        let resp=req.call().map_err(http_err)?;
        let mut buf=Vec::new();
        resp.into_reader().take(4*1024*1024).read_to_end(&mut buf).map_err(|e|e.to_string())?;
        serde_json::from_slice(&buf).map_err(|e|format!("Registry trả về dữ liệu không hợp lệ: {e}"))
    }).await.map_err(|e|e.to_string())?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn package_identifiers_are_not_commands(){
        assert!(valid_npm("@modelcontextprotocol/server-filesystem"));
        assert!(!valid_npm("../bad")); assert!(!valid_npm("foo; calc")); assert!(!valid_npm("https://a/b")); assert!(!valid_npm("-g"));
        assert!(valid_version("1.2.3-beta.1")); assert!(!valid_version(">=1")); assert!(!valid_version("--foo")); assert!(!name_part("foo/bar"));
    }
    #[test] fn select_only_known_entry(){
        assert_eq!(choose_entry(vec![("a".into(),"one".into()),("b".into(),"two".into())],"b","a").unwrap(),"two");
        assert!(choose_entry(vec![("a".into(),"one".into()),("b".into(),"two".into())],"","x").is_err());
        assert_eq!(normalize_name("Some_Package.Name"),"some-package-name");
    }
}

// External profiles are references only. Adoption never installs, moves, launches,
// changes or removes files belonging to another package manager.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalPackage {
    id: String,
    source: String,
    runtime: String,
    runtime_found: Option<bool>,
    entry_found: Option<bool>,
    entry_path: Option<String>,
    detected_version: Option<String>,
    adopted: bool,
}
fn adopted_file(state: &AppState) -> PathBuf {
    state.config_path.with_file_name("adopted-mcps.json")
}
fn read_adopted(state: &AppState) -> AppResult<std::collections::BTreeSet<String>> {
    match fs::read(adopted_file(state)) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e|format!("Không đọc được metadata tiếp nhận: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(e.to_string()),
    }
}
fn external_source(p: &Profile) -> &'static str {
    if p.kind == "http" { return "HTTP remote"; }
    if p.kind == "sse" { return "SSE remote"; }
    let program=Path::new(&p.command).file_stem().and_then(|s|s.to_str()).unwrap_or("").to_ascii_lowercase();
    match program.as_str() {
        "uvx" | "uv" if p.args.iter().any(|a|a.starts_with("git+") || a.starts_with("--from=git+")) => "Git / uv",
        "uvx" | "uv" | "pipx" => "Python / uv",
        "npx" | "npm" | "bunx" => "NPM / package runner",
        "node" | "bun" => "Node.js local",
        "python" | "python3" | "python3.12" | "python3.13" | "py" => "Python script",
        "docker" => "Docker",
        _ => "Local CLI",
    }
}
fn external_runtime(cfg:&AppConfig, command:&str) -> (String, bool) {
    let p=Path::new(command);
    let name=p.file_stem().and_then(|s|s.to_str()).unwrap_or("CLI").to_string();
    let found=if p.is_absolute() { p.is_file() } else if p.components().count()!=1 { false } else {
        let lower=name.to_ascii_lowercase();
        match lower.as_str() {
            "node" => { let n=node_program(cfg); Path::new(&n).is_file() || which("node").is_some() },
            "npx" | "npm" => {
                which(&lower).is_some() || Path::new(&node_program(cfg)).parent().is_some_and(|dir|dir.join(format!("{lower}.cmd")).is_file())
            },
            "uv" => find_uv().is_some(),
            "uvx" => which("uvx").is_some() || find_uv().is_some_and(|p|p.with_file_name("uvx.exe").is_file()),
            "python" | "python3" => which(&lower).is_some_and(|p|!path_string(p).to_ascii_lowercase().contains("windowsapps")),
            _ => which(&name).is_some(),
        }
    };
    (name,found)
}
fn external_script(p:&Profile, source:&str) -> Option<PathBuf> {
    if !matches!(source,"Node.js local"|"Python script") { return None; }
    // Only inspect a local script path from the existing profile. Never inspect a URL,
    // arbitrary flags, database arguments or secret-bearing values.
    p.args.iter().find_map(|arg|{
        let candidate=PathBuf::from(arg);
        if !candidate.is_absolute() { return None; }
        let ext=candidate.extension()?.to_str()?.to_ascii_lowercase();
        if matches!((source,ext.as_str()),("Node.js local","js"|"mjs"|"cjs")|("Python script","py"|"pyw")) {Some(candidate)} else {None}
    })
}
fn node_package_version(entry:&Path)->Option<String>{
    if !entry.is_file() || !entry.components().any(|c|c.as_os_str().eq_ignore_ascii_case("node_modules")) {return None;}
    for parent in entry.ancestors().skip(1).take(6) {
        let f=parent.join("package.json");
        if !f.is_file(){continue;}
        let file=fs::File::open(f).ok()?;
        let mut data=Vec::new();
        file.take(1024*1024).read_to_end(&mut data).ok()?;
        let manifest:Value=serde_json::from_slice(&data).ok()?;
        if manifest["name"].is_string() {return manifest["version"].as_str().map(str::to_string);}
    }
    None
}
fn external_info(cfg:&AppConfig,p:&Profile,adopted:bool)->ExternalPackage{
    let source=external_source(p);
    let (runtime,runtime_found)=if p.kind=="stdio" {let (name,found)=external_runtime(cfg,&p.command);(name,Some(found))} else {(p.kind.to_uppercase(),None)};
    let script=external_script(p,source);
    let detected_version=if source=="Node.js local" {script.as_deref().and_then(node_package_version)} else {None};
    let entry_found=script.as_ref().map(|p|p.is_file());
    ExternalPackage{id:p.id.clone(),source:source.into(),runtime,runtime_found,entry_found,entry_path:script.map(path_string),detected_version,adopted}
}
fn package_ref(p:&Profile)->&str{p.managed_package_id.as_deref().unwrap_or(&p.id)}
pub(super) fn verify_required_env(state:&AppState,p:&Profile,env:&secret_env::Env)->AppResult<()>{
    let id=package_ref(p);
    if p.managed_package_id.is_none()&&!root(state).join(id).join("record.json").is_file(){return Ok(());}
    let rec=load_one(state,id)?;
    let missing=rec.recipe.required_env.iter().filter(|k|!env.keys().any(|x|x.eq_ignore_ascii_case(k))).cloned().collect::<Vec<_>>();
    if missing.is_empty(){Ok(())}else{Err(format!("Chưa cấu hình ENV: {}",missing.join(", ")))}
}
fn external_list(state:&AppState)->AppResult<Vec<ExternalPackage>>{
    let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
    let owned:std::collections::HashSet<String>=list(state)?.into_iter().map(|p|p.id).collect();
    let adopted=read_adopted(state)?;
    Ok(cfg.profiles.iter().filter(|p|!owned.contains(package_ref(p))).map(|p|external_info(&cfg,p,adopted.contains(&p.id))).collect())
}
#[tauri::command]
pub(crate) async fn managed_external(app:AppHandle)->AppResult<Vec<ExternalPackage>>{
    tauri::async_runtime::spawn_blocking(move||external_list(&app.state::<AppState>())).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub(crate) async fn managed_adopt_existing(app:AppHandle,ids:Vec<String>,adopted:bool)->AppResult<Vec<ExternalPackage>>{
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();
        let _guard=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
        let available=external_list(&state)?;
        if ids.is_empty() || ids.len()>available.len() || ids.iter().any(|id|!available.iter().any(|p|p.id==*id)){return Err("Danh sách MCP không hợp lệ. Hãy làm mới Kho MCP.".into());}
        let mut data=read_adopted(&state)?;
        data.retain(|id|available.iter().any(|p|p.id==*id));
        for id in ids {if adopted{data.insert(id);}else{data.remove(&id);}}
        let file=adopted_file(&state);let tmp=file.with_extension("json.tmp");
        fs::write(&tmp,serde_json::to_vec_pretty(&data).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        fs::copy(&tmp,&file).map_err(|e|e.to_string())?;
        let _=fs::remove_file(tmp);
        external_list(&state)
    }).await.map_err(|e|e.to_string())?
}
#[cfg(test)]
mod external_tests{
    use super::*;
    fn profile(command:&str,args:&[&str])->Profile{Profile{id:"old".into(),name:"Old MCP".into(),slug:"old".into(),kind:"stdio".into(),command:command.into(),args:args.iter().map(|a|a.to_string()).collect(),url:String::new(),enabled:true,managed_package_id:None,folder_access:None}}
    #[test] fn classifies_external_profiles_without_running(){
        assert_eq!(external_source(&profile("solidcraft-cli",&["mcp"])),"Local CLI");
        assert_eq!(external_source(&profile("uvx",&["mcp-for-blender"])),"Python / uv");
        assert_eq!(external_source(&profile("uvx",&["--from","git+https://example.test/project","postgres-mcp"])),"Git / uv");
        assert_eq!(external_source(&profile("python",&["main.py"])),"Python script");
        assert_eq!(external_source(&profile("node.exe",&["index.js"])),"Node.js local");
        assert_eq!(external_source(&profile("npx.cmd",&["-y","package"])),"NPM / package runner");
    }
    #[test] fn does_not_treat_non_script_arguments_as_paths(){
        let p=profile("node",&["--token","not-a-script","https://example.test/server.js"]);
        assert!(external_script(&p,"Node.js local").is_none());
        let p=profile("uvx",&["--from","git+https://example.test/repo"]);
        assert!(external_script(&p,"Git / uv").is_none());
    }
}