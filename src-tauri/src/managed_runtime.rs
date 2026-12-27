//! NPM compatibility and isolated, per-version Node runtimes.
use super::*;

#[derive(Clone)]
struct NodeRuntime {
    command: String,
    node: String,
    npm: String,
    cli: PathBuf,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NpmPlan {
    pub(super) version: String,
    node_range: String,
    npm_range: String,
    current_node: String,
    current_npm: String,
    selected_node: Option<String>,
    selected_npm: Option<String>,
    recommended_node: Option<String>,
    pub(super) compatible: bool,
    has_lifecycle_scripts: bool,
    script_names: Vec<String>,
}

fn get_json(url: &str, limit: u64) -> AppResult<Value> {
    let response = ureq::get(url).timeout(Duration::from_secs(25)).call().map_err(http_err)?;
    let mut data = Vec::new();
    response.into_reader().take(limit + 1).read_to_end(&mut data).map_err(|e|e.to_string())?;
    if data.len() as u64 > limit { return Err("Phản hồi metadata quá lớn".into()); }
    serde_json::from_slice(&data).map_err(|e| format!("Metadata JSON không hợp lệ: {e}"))
}

fn metadata(r: &Recipe) -> AppResult<Value> {
    validate(r)?;
    if r.source != "npm" { return Err("Chỉ áp dụng cho package NPM".into()); }
    let name = r.identifier.replace('/', "%2F");
    let version = if r.version.is_empty() { "latest" } else { &r.version };
    let meta = get_json(&format!("https://registry.npmjs.org/{name}/{version}"), 4*1024*1024)?;
    let resolved = meta["version"].as_str().ok_or("NPM không trả về phiên bản")?;
    if !valid_version(resolved) || (!r.version.is_empty() && resolved != r.version) || meta["name"].as_str() != Some(r.identifier.as_str()) {
        return Err("Metadata không khớp package/phiên bản yêu cầu".into());
    }
    Ok(meta)
}

fn runtime_root(state: &AppState) -> PathBuf {
    state.config_path.with_file_name("managed-node")
}
fn exact_node_version(s: &str) -> bool {
    let mut parts = s.split('.');
    (0..3).all(|_| parts.next().is_some_and(|v| !v.is_empty() && v.len() <= 5 && v.bytes().all(|b|b.is_ascii_digit()))) && parts.next().is_none()
}

fn inspect_node(path: &str) -> Option<NodeRuntime> {
    let path = PathBuf::from(path);
    let command = path_string(path.clone());
    let parent = path.parent()?;
    let cli = parent.join("node_modules/npm/bin/npm-cli.js");
    let manifest = parent.join("node_modules/npm/package.json");
    let semver = parent.join("node_modules/npm/node_modules/semver");
    if !path.is_file() || !cli.is_file() || !semver.join("package.json").is_file() {return None;}
    let node = version(&command, "--version")?.trim_start_matches('v').to_string();
    let npm = serde_json::from_slice::<Value>(&fs::read(manifest).ok()?).ok()?["version"].as_str()?.to_string();
    if !exact_node_version(&node) {return None;}
    Some(NodeRuntime{command,node,npm,cli})
}

// Use npm's own node-semver rather than an approximate Rust comparator. Ranges
// and versions are data arguments, never evaluated as code or shell commands.
fn satisfies(checker: &NodeRuntime, node: &str, npm: &str, node_range: &str, npm_range: &str) -> AppResult<bool> {
    let script = "const p=require('path'); const s=require(p.join(p.dirname(process.execPath),'node_modules','npm','node_modules','semver')); const [n,m,nr,mr]=process.argv.slice(1); if(!s.validRange(nr)||!s.validRange(mr))process.exit(2); process.exit(s.satisfies(n,nr)&&s.satisfies(m,mr)?0:1);";
    let status=windows_command(&checker.command).args(["-e",script,"--",node,npm,node_range,npm_range])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e|e.to_string())?;
    match status.code() { Some(0)=>Ok(true),Some(1)=>Ok(false),_=>Err("Không đánh giá được engines bằng npm semver".into()) }
}

fn candidates(cfg: &AppConfig, state: &AppState) -> Vec<NodeRuntime> {
    let mut result=Vec::new();
    let mut paths=vec![node_program(cfg)];
    if let Some(p)=which("node") {paths.push(path_string(p));}
    if let Ok(entries)=fs::read_dir(runtime_root(state)) {
        for entry in entries.flatten() {
            let name=entry.file_name();
            if name.to_str().is_some_and(exact_node_version) {
                paths.push(path_string(entry.path().join("node.exe")));
            }
        }
    }
    for path in paths {
        if let Some(rt)=inspect_node(&path) {
            if !result.iter().any(|x:&NodeRuntime|x.command.eq_ignore_ascii_case(&rt.command)) {result.push(rt);}
        }
    }
    result
}

fn recommended(checker:&NodeRuntime,node_range:&str,npm_range:&str)->AppResult<Option<String>> {
    let releases=get_json("https://nodejs.org/dist/index.json",8*1024*1024)?;
    let arch=if cfg!(target_arch="aarch64") {"win-arm64-zip"} else {"win-x64-zip"};
    let mut versions=Vec::<(String,String)>::new();
    for release in releases.as_array().ok_or("Danh sách Node.js không hợp lệ")? {
        if !release["lts"].is_string() || !release["files"].as_array().is_some_and(|a|a.iter().any(|v|v.as_str()==Some(arch))) {continue;}
        let Some(node)=release["version"].as_str().map(|s|s.trim_start_matches('v')) else {continue;};
        let Some(npm)=release["npm"].as_str() else {continue;};
        if exact_node_version(node) {versions.push((node.into(),npm.into()));}
    }
    // Evaluate all LTS release candidates in one Node process. Do not spawn
    // hundreds of children for ranges that cannot be satisfied.
    let script="const p=require('path');const s=require(p.join(p.dirname(process.execPath),'node_modules','npm','node_modules','semver'));const [nr,mr]=process.argv.slice(1);if(!s.validRange(nr)||!s.validRange(mr))process.exit(2);const pairs=JSON.parse(require('fs').readFileSync(0,'utf8'));const ok=pairs.find(([n,m])=>s.satisfies(n,nr)&&s.satisfies(m,mr));if(ok)process.stdout.write(ok[0]);";
    let input=serde_json::to_vec(&versions).map_err(|e|e.to_string())?;
    let mut child=ManagedChild::spawn(windows_command(&checker.command).args(["-e",script,"--",node_range,npm_range])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())).map_err(|e|e.to_string())?;
    let mut pipe=child.stdin.take().ok_or("Không mở được stdin của semver")?;
    pipe.write_all(&input).map_err(|e|e.to_string())?;
    drop(pipe);
    let output=child.wait_with_output().map_err(|e|e.to_string())?;
    if !output.status.success() {return Err("Không đánh giá được danh sách Node.js LTS.".into());}
    let value=String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty(){return Ok(None);}
    if versions.iter().any(|(node,_)|node==&value){Ok(Some(value))}else{Err("Kết quả chọn runtime không hợp lệ".into())}
}

pub(super) fn installed_versions(state:&AppState)->Vec<String>{
    let mut versions=Vec::new();
    if let Ok(entries)=fs::read_dir(runtime_root(state)){
        for entry in entries.flatten(){
            let name=entry.file_name();
            if let Some(v)=name.to_str().filter(|s|exact_node_version(s)){
                if entry.path().join("node.exe").is_file() && entry.path().join("node_modules/npm/bin/npm-cli.js").is_file(){versions.push(v.to_string());}
            }
        }
    }
    versions.sort();
    versions
}

pub(super) fn check_local_node(command:&str,meta:&Value)->AppResult<bool>{
    let path=if Path::new(command).is_absolute(){command.to_string()}else{which(command).map(path_string).ok_or("Node.js không có trên PATH")?};
    let rt=inspect_node(&path).ok_or("Runtime không có npm/semver")?;
    satisfies(&rt,&rt.node,&rt.npm,&range(meta,"node")?,&range(meta,"npm")?)
}
fn range(meta:&Value,key:&str)->AppResult<String> {
    match &meta["engines"][key] {
        Value::Null => Ok("*".into()),
        Value::String(s) if s.len()<=512 => Ok(s.clone()),
        _ => Err(format!("engines.{key} không hợp lệ")),
    }
}

pub(super) fn plan(cfg:&AppConfig,state:&AppState,r:&Recipe,suggest:bool)->AppResult<(NpmPlan,Option<(String,PathBuf)>)> {
    let meta=metadata(r)?;
    let node_range=range(&meta,"node")?;
    let npm_range=range(&meta,"npm")?;
    let all=candidates(cfg,state);
    let checker=all.first().ok_or("Cần Node.js kèm npm đầy đủ trong trang Công cụ trước khi kiểm tra package.")?;
    let mut selected=None;
    for rt in &all {
        if satisfies(checker,&rt.node,&rt.npm,&node_range,&npm_range)? {selected=Some(rt);break;}
    }
    let recommended_node=if selected.is_none() && suggest {recommended(checker,&node_range,&npm_range)?} else {None};
    let script_names=["preinstall","install","postinstall","prepare","prepublish"]
        .into_iter().filter(|k|meta["scripts"][*k].is_string()).map(str::to_string).collect::<Vec<_>>();
    let value=NpmPlan {
        version:meta["version"].as_str().unwrap_or_default().to_string(),
        node_range,npm_range,current_node:checker.node.clone(),current_npm:checker.npm.clone(),
        selected_node:selected.map(|r|r.node.clone()),selected_npm:selected.map(|r|r.npm.clone()),
        recommended_node,compatible:selected.is_some(),has_lifecycle_scripts:!script_names.is_empty(),script_names
    };
    Ok((value,selected.map(|r|(r.command.clone(),r.cli.clone()))))
}

pub(super) fn install_runtime(app:&AppHandle,state:&AppState,r:&Recipe)->AppResult<NpmPlan> {
    let _guard=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
    let cfg=state.config.lock().map_err(|e|e.to_string())?.clone();
    let (p,_)=plan(&cfg,state,r,true)?;
    if p.compatible {return Ok(p);}
    let v=p.recommended_node.ok_or("Không có bản Node.js LTS tương thích. Kiểm tra engines của package.")?;
    if !exact_node_version(&v) {return Err("Phiên bản Node.js không hợp lệ".into());}
    let base=runtime_root(state);
    fs::create_dir_all(&base).map_err(|e|e.to_string())?;
    let target=base.join(&v);
    if target.exists() {return Err("Thư mục runtime đã tồn tại nhưng không sử dụng được; không ghi đè runtime cũ.".into());}
    let stage=base.join(format!("staging-{}",uuid::Uuid::new_v4()));
    fs::create_dir(&stage).map_err(|e|e.to_string())?;
    let result=(||->AppResult<()>{
        let script=stage.join("install-tools.ps1");
        let dest=stage.join("runtime");
        fs::write(&script,include_str!("../scripts/install-tools.ps1")).map_err(|e|e.to_string())?;
        let mut cmd=windows_command("powershell.exe");
        cmd.args(["-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass","-File"]).arg(&script)
            .args(["-Kind","node","-Target"]).arg(&dest).arg("-NodeVersion").arg(&v);
        run(app,cmd,&format!("Cài Node.js {v} riêng cho Kho MCP"))?;
        let rt=inspect_node(&path_string(dest.join("node.exe"))).ok_or("Runtime mới không hợp lệ")?;
        if rt.node!=v {return Err("Phiên bản Node.js tải về không khớp".into());}
        fs::rename(&dest,&target).map_err(|e|e.to_string())?;
        Ok(())
    })();
    let _=fs::remove_dir_all(&stage);
    result?;
    Ok(plan(&cfg,state,r,true)?.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn npm_metadata_engine_ranges(){
        let meta=json!({"engines":{"node":">=22.12.0","npm":"^10 || ^11"}});
        assert_eq!(range(&meta,"node").unwrap(),">=22.12.0");
        assert_eq!(range(&meta,"npm").unwrap(),"^10 || ^11");
        assert_eq!(range(&json!({}),"node").unwrap(),"*");
        assert!(range(&json!({"engines":{"node":123}}),"node").is_err());
    }
    #[test] fn actual_npm_semver_when_node_is_available(){
        let Some(node)=which("node").and_then(|p|inspect_node(&path_string(p))) else {return;};
        assert!(!satisfies(&node,"20.19.0","10.8.2",">=22.12.0","*").unwrap());
        assert!(satisfies(&node,"22.12.0","10.8.2",">=22.12.0","*").unwrap());
        assert!(satisfies(&node,"24.0.0","11.0.0","^22 || ^24",">=10").unwrap());
        assert!(!satisfies(&node,"26.0.0","11.0.0","^22 || ^24",">=10").unwrap());
        assert!(satisfies(&node,"24.0.0","11.0.0","bad engine","*").is_err());
    }
    #[test] fn runtime_directory_names_are_exact_versions(){
        assert!(exact_node_version("22.12.0"));
        for bad in ["../node","v22.12.0","22.12","22.12.0-beta","22.12.0.1","22..0"] {assert!(!exact_node_version(bad));}
    }
}