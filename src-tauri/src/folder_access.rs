//! Per-profile folder-scoped MCP endpoint. It deliberately replaces the original
//! server with a small filesystem implementation and optional local approval
//! for one-shot PowerShell. No URL, dynamic configuration or original MCP tools.
//! This is an application-level boundary, not a Windows process sandbox.
use super::*;
use std::path::Component;
use std::io::Read;
#[path="terminal_approval.rs"]
pub(super) mod terminal_approval;
fn false_value(value:&bool)->bool{!*value}

const MAX_TEXT:u64=1024*1024;
const MAX_ENTRIES:usize=1500;

#[derive(Debug,Clone,Serialize,Deserialize,PartialEq,Eq)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct FolderAccess {
    pub(crate) roots:Vec<String>,
    pub(crate) read_only:bool,
    #[serde(default,skip_serializing_if="false_value")]
    pub(crate) terminal_approval:bool,
    #[serde(skip)]
    protected:Vec<PathBuf>,
}

fn absolute_local(value:&str)->AppResult<PathBuf>{
    if value.is_empty()||value.len()>32760||value.contains('\0'){return Err("Đường dẫn không hợp lệ".into());}
    let path=PathBuf::from(value);
    #[cfg(windows)]{
        use std::path::Prefix;
        let mut c=path.components();
        if !matches!(c.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))||!matches!(c.next(),Some(Component::RootDir)){
            return Err("Chỉ hỗ trợ đường dẫn ổ đĩa local tuyệt đối (ví dụ D:\\Project)".into());
        }
    }
    if !path.is_absolute(){return Err("Cần đường dẫn tuyệt đối".into());}
    for c in path.components(){
        match c {
            Component::ParentDir=>return Err("Không hỗ trợ đường dẫn chứa ..".into()),
            Component::Normal(n)=>{
                let n=n.to_str().ok_or("Tên file không hợp lệ")?;
                if n.ends_with(['.',' '])||n.contains([':', '<', '>', '"', '|', '?', '*'])||n.chars().any(|v|v.is_control()){
                    return Err("Tên file không hợp lệ hoặc chứa luồng dữ liệu phụ".into());
                }
                #[cfg(windows)]{
                    let stem=n.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
                    let device=matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$")
                        ||((stem.starts_with("COM")||stem.starts_with("LPT"))&&stem.chars().count()==4&&stem.chars().last().is_some_and(|v|matches!(v,'0'..='9'|'¹'|'²'|'³')));
                    if device{return Err("Không hỗ trợ tên thiết bị Windows".into());}
                }
            },
            _=>{},
        }
    }
    Ok(path)
}
fn reparse(meta:&fs::Metadata)->bool{
    #[cfg(windows)]{
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()&0x400!=0
    }
    #[cfg(not(windows))]{meta.file_type().is_symlink()}
}

// Refuse reparse points/junctions at every path component. Canonicalize only
// after validating the whole existing chain. Missing leaf is allowed for create.
fn no_reparse_chain(path:&Path,missing_leaf:bool)->AppResult<()>{
    let mut current=PathBuf::new();
    let count=path.components().count();
    for (i,c) in path.components().enumerate(){
        current.push(c.as_os_str());
        if matches!(c,Component::Prefix(_)){continue;}
        match fs::symlink_metadata(&current){
            Ok(m)=>{if reparse(&m){return Err("Không cho phép symlink, junction hoặc reparse point".into());}},
            Err(e) if e.kind()==std::io::ErrorKind::NotFound&&missing_leaf&&i+1==count=>{},
            Err(_)=>return Err("Không tìm thấy đường dẫn hoặc không có quyền truy cập".into()),
        }
    }
    Ok(())
}
fn canonical_existing(path:&Path)->AppResult<PathBuf>{
    no_reparse_chain(path,false)?;
    fs::canonicalize(path).map_err(|_|"Không xác minh được đường dẫn".into())
}
fn local_display(path:&Path)->AppResult<String>{
    let raw=path.to_str().ok_or("Đường dẫn không hợp lệ")?;
    #[cfg(windows)]let raw=raw.strip_prefix(r"\\?\").unwrap_or(raw);
    absolute_local(raw)?;
    Ok(raw.to_string())
}
fn canonical_roots(access:&FolderAccess)->AppResult<Vec<PathBuf>>{
    // An enabled empty allow-list is deny-all, never unrestricted.
    if access.roots.len()>32{return Err("Chọn tối đa 32 thư mục được phép".into());}
    let mut roots=vec![];
    for value in &access.roots{
        let path=absolute_local(value)?;
        let canonical=canonical_existing(&path)?;
        if !canonical.is_dir(){return Err("Thư mục cho phép không còn tồn tại".into());}
        if inside(&canonical,&access.protected){return Err("Không được chọn thư mục cấu hình hoặc runtime của ứng dụng".into());}
        // Do not silently follow a root moved to a different canonical location.
        if local_display(&canonical)?!=*value{return Err("Thư mục cho phép đã đổi đường dẫn; cấu hình lại".into());}
        if !roots.contains(&canonical){roots.push(canonical);}
    }
    Ok(roots)
}
fn normalized(access:FolderAccess)->AppResult<FolderAccess>{
    if access.roots.len()>32{return Err("Chọn tối đa 32 thư mục được phép".into());}
    let mut roots=Vec::new();
    for value in access.roots{
        let path=absolute_local(&value)?;
        let p=canonical_existing(&path)?;
        if !p.is_dir(){return Err("Chỉ chọn thư mục có tồn tại".into());}
        if inside(&p,&access.protected){return Err("Không được chọn thư mục cấu hình hoặc runtime của ứng dụng".into());}
        let display=local_display(&p)?;
        if !roots.contains(&display){roots.push(display);}
    }
    let terminal_approval=access.terminal_approval&&!access.read_only&&!roots.is_empty();
    Ok(FolderAccess{roots,read_only:access.read_only,terminal_approval,protected:access.protected})
}
fn inside(path:&Path,roots:&[PathBuf])->bool{roots.iter().any(|root|path.starts_with(root))}

// Windows input paths commonly differ in case from the saved canonical root.
// This is ONLY a preliminary lexical check, never an authorization decision.
// Keep the final canonical path and opened-handle checks exact, including for
// directories configured with case-sensitive names.
fn lexical_prefix(path:&Path,root:&Path)->bool{
    if path.starts_with(root){return true;}
    #[cfg(windows)]{
        use std::os::windows::ffi::OsStrExt;
        #[link(name="kernel32")]
        extern "system"{
            fn CompareStringOrdinal(a:*const u16,an:i32,b:*const u16,bn:i32,ignore_case:i32)->i32;
        }
        let mut actual=path.components();
        for expected in root.components(){
            let Some(found)=actual.next()else{return false;};
            match (found,expected){
                (Component::Normal(a),Component::Normal(b))=>{
                    let a:Vec<u16>=a.encode_wide().collect();
                    let b:Vec<u16>=b.encode_wide().collect();
                    // CSTR_EQUAL == 2; any API failure denies the prefix.
                    if unsafe{CompareStringOrdinal(a.as_ptr(),a.len() as i32,b.as_ptr(),b.len() as i32,1)}!=2{return false;}
                }
                (a,b) if a==b=>{},
                _=>return false,
            }
        }
        true
    }
    #[cfg(not(windows))]{false}
}
fn checked_path(access:&FolderAccess,value:&str,create:bool)->AppResult<(PathBuf,Vec<PathBuf>)>{
    let roots=canonical_roots(access)?;
    let p=absolute_local(value)?;
    // First reject disallowed lexical paths, before accessing their metadata.
    let allowed=access.roots.iter().filter_map(|r|absolute_local(r).ok()).any(|r|lexical_prefix(&p,&r));
    if !allowed{return Err("Từ chối: đường dẫn ngoài các thư mục được phép".into());}
    no_reparse_chain(&p,create)?;
    let resolved=match fs::canonicalize(&p){
        Ok(p)=>p,
        Err(_) if create=>{
            let parent=p.parent().ok_or("Không có thư mục cha")?;
            let name=p.file_name().ok_or("Thiếu tên file")?;
            canonical_existing(parent)?.join(name)
        },
        Err(_)=>return Err("Không tìm thấy đường dẫn".into())
    };
    if !inside(&resolved,&roots)||inside(&resolved,&access.protected){return Err("Từ chối: ngoài phạm vi hoặc thư mục hệ thống được bảo vệ".into());}
    Ok((p,roots))
}

#[cfg(windows)]
mod handle {
    use super::*;
    use std::os::windows::{io::AsRawHandle,fs::OpenOptionsExt};
    use std::ffi::c_void;
    #[repr(C)]struct FileTime{low:u32,high:u32}
    #[repr(C)]struct FileInfo{
        attrs:u32,created:FileTime,access:FileTime,write:FileTime,volume:u32,
        size_hi:u32,size_lo:u32,links:u32,index_hi:u32,index_lo:u32,
    }
    #[link(name="kernel32")]
    extern "system"{
        fn GetFileInformationByHandle(handle:*mut c_void,info:*mut FileInfo)->i32;
        fn GetFinalPathNameByHandleW(handle:*mut c_void,path:*mut u16,len:u32,flags:u32)->u32;
    }
    pub(super) fn options()->fs::OpenOptions{
        let mut opts=fs::OpenOptions::new();
        // Never follow a reparse point at the leaf; do not share delete/write
        // while the file is being validated and used.
        opts.custom_flags(0x00200000).share_mode(1);
        opts
    }
    pub(super) fn verify(file:&fs::File,roots:&[PathBuf],protected:&[PathBuf])->AppResult<()>{
        let h=file.as_raw_handle();
        let mut info=std::mem::MaybeUninit::<FileInfo>::uninit();
        if unsafe{GetFileInformationByHandle(h,info.as_mut_ptr())}==0{return Err("Không xác minh được file handle".into());}
        let info=unsafe{info.assume_init()};
        if info.attrs&0x400!=0||info.attrs&0x10!=0||info.links!=1{return Err("Từ chối reparse point, thư mục hoặc file có hard link".into());}
        let mut buf=vec![0u16;32768];
        let len=unsafe{GetFinalPathNameByHandleW(h,buf.as_mut_ptr(),buf.len() as u32,0)} as usize;
        if len==0||len>=buf.len(){return Err("Không xác minh được đường dẫn thực của file".into());}
        let final_path=PathBuf::from(String::from_utf16(&buf[..len]).map_err(|_|"Đường dẫn thực không hợp lệ")?);
        if !inside(&final_path,roots)||inside(&final_path,protected){return Err("Từ chối: file handle nằm ngoài phạm vi hoặc thuộc thư mục được bảo vệ".into());}
        Ok(())
    }
}
#[cfg(not(windows))]
mod handle{
    use super::*;
    pub(super) fn options()->fs::OpenOptions{fs::OpenOptions::new()}
    pub(super) fn verify(_: &fs::File,_:&[PathBuf],_:&[PathBuf])->AppResult<()>{Err("Chế độ giới hạn này chỉ hỗ trợ Windows".into())}
}
fn read_text(access:&FolderAccess,value:&str)->AppResult<String>{
    let (p,roots)=checked_path(access,value,false)?;
    let f=handle::options().read(true).open(p).map_err(|_|"Không mở được file để đọc")?;
    handle::verify(&f,&roots,&access.protected)?;
    if f.metadata().map_err(|e|e.to_string())?.len()>MAX_TEXT{return Err("Chỉ đọc file văn bản UTF-8 tối đa 1 MiB".into());}
    let mut data=Vec::new();
    std::io::Read::take(f,MAX_TEXT+1).read_to_end(&mut data).map_err(|_|"Không đọc được file")?;
    if data.len() as u64>MAX_TEXT{return Err("File quá lớn".into());}
    String::from_utf8(data).map_err(|_|"Chỉ hỗ trợ văn bản UTF-8".into())
}
fn write_text(access:&FolderAccess,value:&str,content:&str,mode:&str)->AppResult<String>{
    if access.read_only{return Err("Chế độ chỉ đọc".into());}
    if content.len() as u64>MAX_TEXT||!matches!(mode,"rewrite"|"append"){return Err("Nội dung hoặc chế độ ghi không hợp lệ".into());}
    let (p,roots)=checked_path(access,value,true)?;
    let mut opts=handle::options();
    opts.read(true).write(true);
    // Open without truncating. Verify final handle and hard links BEFORE writing.
    let (mut file,created)=match opts.open(&p){
        Ok(f)=>(f,false),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>(handle::options().read(true).write(true).create_new(true).open(&p).map_err(|_|"Không tạo được file")?,true),
        Err(_)=>return Err("Không mở được file để ghi".into()),
    };
    handle::verify(&file,&roots,&access.protected)?;
    use std::io::{Seek,SeekFrom};
    if !created{
        if file.metadata().map_err(|_|"Không đọc được metadata")?.len()>MAX_TEXT{return Err("Không ghi đè file vượt quá 1 MiB".into());}
        let mut old=Vec::new();
        std::io::Read::take(&mut file,MAX_TEXT+1).read_to_end(&mut old).map_err(|_|"Không đọc được file hiện tại")?;
        if old.len() as u64>MAX_TEXT||std::str::from_utf8(&old).is_err(){return Err("Chỉ sửa file văn bản UTF-8".into());}
    }
    if mode=="rewrite"{
        file.set_len(0).map_err(|_|"Không ghi được file")?;
        file.seek(SeekFrom::Start(0)).map_err(|_|"Không xác định được vị trí ghi")?;
    }else{
        if file.metadata().map_err(|_|"Không đọc được metadata")?.len().saturating_add(content.len() as u64)>MAX_TEXT{return Err("File sau khi ghi vượt quá 1 MiB".into());}
        file.seek(SeekFrom::End(0)).map_err(|_|"Không xác định được vị trí ghi")?;
    }
    file.write_all(content.as_bytes()).and_then(|_|file.sync_all()).map_err(|_|"Không ghi được file")?;
    Ok(if created{"Đã tạo file".into()}else{"Đã ghi file".into()})
}
fn list_dir(access:&FolderAccess,value:&str,depth:u64)->AppResult<String>{
    if !(1..=3).contains(&depth){return Err("Độ sâu phải từ 1 đến 3".into());}
    let (p,roots)=checked_path(access,value,false)?;
    if !p.is_dir(){return Err("Đường dẫn không phải thư mục".into());}
    let mut out=Vec::new();
    fn visit(p:&Path,roots:&[PathBuf],protected:&[PathBuf],depth:u64,level:usize,out:&mut Vec<String>)->AppResult<()>{
        let canonical=canonical_existing(p)?;
        if !inside(&canonical,roots)||inside(&canonical,protected){return Err("Thư mục nằm ngoài phạm vi hoặc được bảo vệ".into());}
        let items=fs::read_dir(p).map_err(|_|"Không đọc được thư mục")?;
        for item in items{
            if out.len()>=MAX_ENTRIES{return Ok(());}
            let item=item.map_err(|_|"Không đọc được mục thư mục")?;
            let name=item.file_name().to_string_lossy().into_owned();
            let meta=fs::symlink_metadata(item.path()).map_err(|_|"Không đọc được metadata")?;
            if reparse(&meta){out.push(format!("{}[BLOCKED] {name}","  ".repeat(level)));continue;}
            let actual=canonical_existing(&item.path())?;
            if !inside(&actual,roots)||inside(&actual,protected){out.push(format!("{}[PROTECTED]","  ".repeat(level)));continue;}
            let dir=meta.is_dir();
            out.push(format!("{}[{}] {name}","  ".repeat(level),if dir{"DIR"}else{"FILE"}));
            if dir&&depth>1{visit(&item.path(),roots,protected,depth-1,level+1,out)?;}
        }
        Ok(())
    }
    visit(&p,&roots,&access.protected,depth,0,&mut out)?;
    if out.len()>=MAX_ENTRIES{out.push("[Giới hạn 1500 mục]".into());}
    Ok(out.join("\n"))
}
fn file_info(access:&FolderAccess,value:&str)->AppResult<String>{
    let (p,roots)=checked_path(access,value,false)?;
    let m=fs::symlink_metadata(&p).map_err(|_|"Không đọc được metadata")?;
    if m.is_file(){let f=handle::options().read(true).open(&p).map_err(|_|"Không mở được file")?;handle::verify(&f,&roots,&access.protected)?;}
    Ok(json!({"type":if m.is_dir(){"directory"}else{"file"},"size":m.len(),"readOnly":m.permissions().readonly()}).to_string())
}
fn tools(access:&FolderAccess)->Vec<Value>{
    let path_schema=json!({"type":"string","description":"Đường dẫn ổ đĩa local tuyệt đối trong thư mục được phép. Dùng list_allowed_directories để xem phạm vi."});
    let origin_schema=json!({"type":"string","enum":["ui","llm"],"description":"Nguồn gọi tool (không thay đổi quyền truy cập)."});
    let mut t=vec![
        json!({"name":"list_allowed_directories","description":"Danh sách thư mục local được phép truy cập và chế độ ghi. Gọi trước nếu chưa biết đường dẫn.","inputSchema":{"type":"object","properties":{"origin":origin_schema},"additionalProperties":false}}),
        json!({"name":"list_directory","description":"Liệt kê thư mục, không theo symlink/junction. Độ sâu 1–3.","inputSchema":{"type":"object","properties":{"path":path_schema,"depth":{"type":"integer","minimum":1,"maximum":3},"origin":origin_schema},"required":["path"],"additionalProperties":false}}),
        json!({"name":"read_file","description":"Đọc file local văn bản UTF-8 tối đa 1 MiB trong thư mục được phép. offset >= 0 đọc từ dòng đó; offset âm đọc các dòng cuối (tối đa 1000). Không đọc URL, PDF, ảnh hoặc Office nhị phân.","inputSchema":{"type":"object","properties":{"path":path_schema,"offset":{"type":"integer","minimum":-1000,"maximum":MAX_TEXT},"length":{"type":"integer","minimum":1,"maximum":1000},"isUrl":{"type":"boolean","enum":[false],"description":"Chỉ chấp nhận false; không đọc URL."},"origin":origin_schema,"options":{"type":"object","maxProperties":0,"additionalProperties":false}},"required":["path"],"additionalProperties":false}}),
        json!({"name":"get_file_info","description":"Đọc metadata của file/thư mục trong phạm vi.","inputSchema":{"type":"object","properties":{"path":path_schema,"origin":origin_schema},"required":["path"],"additionalProperties":false}}),
    ];
    if access.roots.is_empty(){t.truncate(1);return t;}
    if !access.read_only{
        t.push(json!({"name":"write_file","description":"Tạo hoặc ghi file UTF-8 tối đa 1 MiB, không hỗ trợ xóa/di chuyển; phải trong thư mục cho phép.","inputSchema":{"type":"object","properties":{"path":path_schema,"content":{"type":"string"},"mode":{"type":"string","enum":["rewrite","append"]},"origin":origin_schema},"required":["path","content"],"additionalProperties":false}}));
        t.push(json!({"name":"create_directory","description":"Tạo một thư mục con; thư mục cha phải tồn tại và nằm trong phạm vi.","inputSchema":{"type":"object","properties":{"path":path_schema,"origin":origin_schema},"required":["path"],"additionalProperties":false}}));
    }
    if terminal_approval::allowed(access){t.extend(terminal_approval::tool_specs());}
    t
}
pub(super) fn requires_oauth(access:&FolderAccess)->bool{terminal_approval::allowed(access)}
fn call(access:&FolderAccess,name:&str,args:&Value)->AppResult<String>{
    let obj=args.as_object().ok_or("Tham số phải là object JSON")?;
    if access.roots.is_empty()&&name!="list_allowed_directories"{return Err("Đã chặn toàn bộ truy cập file: chưa có thư mục được cấp quyền.".into());}
    let keys:&[&str]=match name{
        "list_allowed_directories"=>&[],
        "list_directory"=>&["path","depth"],
        "read_file"=>&["path","offset","length","isUrl","options"],
        "get_file_info"|"create_directory"=>&["path"],
        "write_file"=>&["path","content","mode"],
        _=>return Err("Tool không khả dụng trong chế độ giới hạn thư mục".into())
    };
    if obj.keys().any(|key|key!="origin"&&!keys.contains(&key.as_str())){return Err("Tham số không được hỗ trợ trong chế độ giới hạn thư mục".into());}
    if let Some(origin)=obj.get("origin"){
        if !matches!(origin.as_str(),Some("ui"|"llm")){return Err("origin không hợp lệ".into());}
    }
    if name=="read_file"{
        // Compatibility with benign metadata emitted by Desktop Commander clients.
        // URL reads and all nonempty options remain explicitly prohibited.
        if obj.get("isUrl").is_some_and(|v|v.as_bool()!=Some(false)){
            return Err("Chế độ giới hạn thư mục không hỗ trợ đọc URL".into());
        }
        if obj.get("options").is_some_and(|v|!v.as_object().is_some_and(|m|m.is_empty())){
            return Err("Chế độ giới hạn thư mục không hỗ trợ tùy chọn đọc nâng cao".into());
        }
    }
    let path=||args["path"].as_str().ok_or_else(||"Thiếu đường dẫn".to_string());
    let integer=|key:&str,default:u64|->AppResult<u64>{match obj.get(key){None=>Ok(default),Some(v)=>v.as_u64().ok_or_else(||"Tham số số nguyên không hợp lệ".into())}};
    match name{
        "list_allowed_directories"=>{canonical_roots(access)?;Ok(json!({"roots":access.roots,"readOnly":access.read_only,"terminalApproval":terminal_approval::allowed(access)}).to_string())},
        "list_directory"=>list_dir(access,path()?,integer("depth",1)?),
        "read_file"=>{
            let offset=match obj.get("offset"){None=>0,Some(v)=>v.as_i64().ok_or("offset phải là số nguyên")?};
            let length=integer("length",1000)?;
            if length==0||length>1000||offset < -1000||offset>MAX_TEXT as i64{return Err("Giới hạn dòng không hợp lệ".into());}
            let content=read_text(access,path()?)?;
            if offset<0{
                let skip=content.lines().count().saturating_sub((-offset) as usize);
                Ok(content.lines().skip(skip).collect::<Vec<_>>().join("\n"))
            }else{
                Ok(content.lines().skip(offset as usize).take(length as usize).collect::<Vec<_>>().join("\n"))
            }
        },
        "get_file_info"=>file_info(access,path()?),
        "write_file"=>write_text(access,path()?,args["content"].as_str().ok_or("Thiếu content")?,match obj.get("mode"){None=>"rewrite",Some(v)=>v.as_str().ok_or("Mode không hợp lệ")?}),
        "create_directory"=>{
            if access.read_only{return Err("Chế độ chỉ đọc".into());}
            let (p,roots)=checked_path(access,path()?,true)?;
            fs::create_dir(&p).map_err(|_|"Không tạo được thư mục; thư mục cha phải tồn tại")?;
            let actual=canonical_existing(&p)?;
            if !inside(&actual,&roots)||inside(&actual,&access.protected){return Err("Không xác minh được thư mục vừa tạo".into());}
            Ok("Đã tạo thư mục".into())
        },
        _=>Err("Tool không được phép".into()),
    }
}
fn serve(access:&FolderAccess,profile_name:&str)->AppResult<()>{
    canonical_roots(access)?;
    let jobs=terminal_approval::Jobs::new();
    let stdin=std::io::stdin();
    let mut output=std::io::stdout().lock();
    for line in stdin.lock().lines(){
        let line=line.map_err(|_|"Không đọc được MCP request")?;
        if line.len()>2*1024*1024{return Err("MCP request quá lớn".into());}
        let req:Value=match serde_json::from_str(&line){Ok(v)=>v,Err(_)=>continue};
        let Some(id)=req.get("id")else{continue;};
        let method=req["method"].as_str().unwrap_or("");
        let response=match method{
            "initialize"=>{
                let requested=req["params"]["protocolVersion"].as_str().unwrap_or("2025-03-26");
                let protocol=if matches!(requested,"2024-11-05"|"2025-03-26"|"2025-06-18"|"2025-11-25"){requested}else{"2025-03-26"};
                json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":protocol,"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"mcp-tunnel-scoped-files","version":"1.0.0"},"instructions":if terminal_approval::allowed(access){"File tools are scoped. Terminal requires explicit local approval for each command, uses Windows user rights (not sandbox), and returns a request_id to poll. Do not resubmit a pending request."}else{"Restricted Directory: file tools only in selected local folders. Call list_allowed_directories to see permitted roots. Use absolute local paths and read_file for UTF-8 text. No terminal, URL, delete, move, or config tools. After scope changes refresh the MCP client tool list."}}})
            },
            "ping"=>json!({"jsonrpc":"2.0","id":id,"result":{}}),
            "tools/list"=>json!({"jsonrpc":"2.0","id":id,"result":{"tools":tools(access)}}),
            "tools/call"=>{
                let name=req["params"]["name"].as_str().unwrap_or("");
                let args=req["params"].get("arguments").cloned().unwrap_or_else(||json!({}));
                let result=if matches!(name,"start_process"|"read_process_output")&&terminal_approval::allowed(access){jobs.call(access,profile_name,name,&args)}else{call(access,name,&args)};
                let (content,is_error)=match result{Ok(v)=>(v,false),Err(e)=>(e,true)};
                json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":content}],"isError":is_error}})
            },
            _=>json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not supported"}}),
        };
        writeln!(output,"{response}").and_then(|_|output.flush()).map_err(|_|"MCP stdout đã đóng")?;
    }
    Ok(())
}
fn protected_paths(config:&Path,cfg:&AppConfig)->AppResult<Vec<PathBuf>>{
    let mut paths=Vec::new();
    let parent=config.parent().ok_or("Thiếu thư mục cấu hình")?;
    paths.push(fs::canonicalize(parent).map_err(|_|"Không xác minh được thư mục cấu hình")?);
    let exe=std::env::current_exe().map_err(|e|e.to_string())?;
    if let Some(dir)=exe.parent(){paths.push(fs::canonicalize(dir).map_err(|_|"Không xác minh được thư mục chương trình")?);}
    let mut other=vec![PathBuf::from(&cfg.install_dir)];
    other.extend(cfg.tool_dirs.values().map(PathBuf::from));
    if let Some(home)=std::env::var_os("USERPROFILE"){other.push(PathBuf::from(home).join(".claude-server-commander"));}
    for path in other{
        if path.is_absolute()&&path.exists(){
            let actual=fs::canonicalize(&path).map_err(|_|"Không xác minh được thư mục runtime")?;
            if !paths.contains(&actual){paths.push(actual);}
        }
    }
    Ok(paths)
}
pub(super) fn launch_mode()->Option<i32>{
    let mut args=std::env::args_os().skip(1);
    if args.next().as_deref()!=Some(std::ffi::OsStr::new("--mcp-scoped-files")){return None;}
    let result=(||->AppResult<()>{
        let path=PathBuf::from(args.next().ok_or("Thiếu config")?);
        let id=args.next().and_then(|v|v.into_string().ok()).ok_or("Thiếu profile ID")?;
        if !path.is_absolute()||args.next().is_some(){return Err("Tham số launcher không hợp lệ".into());}
        let cfg:AppConfig=serde_json::from_slice(&fs::read(&path).map_err(|_|"Không đọc được config")?).map_err(|_|"Config không hợp lệ")?;
        let p=cfg.profiles.iter().find(|p|p.id==id&&p.kind=="stdio").ok_or("Không tìm thấy profile")?;
        let mut access=p.folder_access.clone().ok_or("Profile chưa cấu hình giới hạn thư mục")?;
        access.protected=protected_paths(&path,&cfg)?;
        serve(&access,&p.name)
    })();
    Some(match result{Ok(())=>0,Err(e)=>{eprintln!("Scoped files: {e}");1}})
}
pub(super) fn scoped_profile(p:&Profile,config:&Path)->AppResult<Profile>{
    let access=p.folder_access.as_ref().ok_or("Chưa có cấu hình thư mục")?;
    canonical_roots(access)?;
    let mut out=p.clone();
    out.command=path_string(std::env::current_exe().map_err(|e|e.to_string())?);
    out.args=vec!["--mcp-scoped-files".into(),path_string(config.to_path_buf()),p.id.clone()];
    Ok(out)
}
#[tauri::command]
pub(crate) fn set_folder_access(state:State<'_,AppState>,id:String,access:Option<FolderAccess>,consent:bool)->AppResult<()>{
    if !consent{return Err("Cần xác nhận thay đổi quyền thư mục".into());}
    let _job=state.package_job.try_lock().map_err(|_|"Đang có tác vụ package khác")?;
    let mut processes=state.processes.lock().map_err(|e|e.to_string())?;
    if is_alive(&mut processes.gateway)||is_alive(&mut processes.tunnel){return Err("Dừng Gateway/Tunnel trước khi đổi quyền thư mục".into());}
    let mut cfg=state.config.lock().map_err(|e|e.to_string())?;
    let access=match access{Some(mut a)=>{a.protected=protected_paths(&state.config_path,&cfg)?;let mut a=normalized(a)?;a.protected.clear();Some(a)},None=>None};
    let mut next=cfg.clone();
    let p=next.profiles.iter_mut().find(|p|p.id==id&&p.kind=="stdio").ok_or("Chỉ hỗ trợ profile STDIO")?;
    p.folder_access=access;
    p.enabled=false;
    persist(&state,&next)?;
    *cfg=next;
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn empty_scope_is_deny_all(){
        for read_only in [true,false]{
            let a=normalized(FolderAccess{roots:vec![],read_only,terminal_approval:true,protected:vec![]}).unwrap();
            assert!(canonical_roots(&a).unwrap().is_empty());
            let advertised=tools(&a);
            assert_eq!(advertised.len(),1);
            assert_eq!(advertised[0]["name"],"list_allowed_directories");
            let info:Value=serde_json::from_str(&call(&a,"list_allowed_directories",&json!({})).unwrap()).unwrap();
            assert_eq!(info["roots"],json!([]));
            let path=path_string(std::env::temp_dir().join("deny-all-test.txt"));
            for (name,args) in [
                ("read_file",json!({"path":path})),
                ("list_directory",json!({"path":path})),
                ("get_file_info",json!({"path":path})),
                ("write_file",json!({"path":path,"content":"blocked"})),
                ("create_directory",json!({"path":path})),
                ("start_process",json!({"command":"test"})),
                ("set_config_value",json!({})),
            ]{assert!(call(&a,name,&args).is_err(),"{name} must be denied");}
            assert!(checked_path(&a,&path,true).is_err());
        }
    }
    #[test] fn old_settings_default_terminal_off(){
        let a:FolderAccess=serde_json::from_value(json!({"roots":[],"readOnly":false})).unwrap();
        assert!(!a.terminal_approval);
        assert!(serde_json::to_value(&a).unwrap().get("terminalApproval").is_none());
    }
    #[test] fn deny_device_paths(){
        #[cfg(windows)]{
            for p in [r"C:\Temp\..\Windows",r"C:\Temp\test.txt:stream",r"\\?\C:\Windows",r"\\server\share",r"C:\Temp\NUL.txt",r"C:\Temp\bad."]{assert!(absolute_local(p).is_err(),"{p}");}
        }
        assert!(absolute_local("relative.txt").is_err());
    }
    #[cfg(windows)]
    #[test] fn scoped_files_read_write_and_reject_outside(){
        let base=std::env::temp_dir().join(format!("mcp-scope-test-{}",uuid::Uuid::new_v4()));
        let root=base.join("allowed");let outside=base.join("allowed-other");
        fs::create_dir_all(&root).unwrap();fs::create_dir_all(&outside).unwrap();
        let a=normalized(FolderAccess{roots:vec![path_string(root.clone())],read_only:false,terminal_approval:false,protected:vec![]}).unwrap();
        let root=PathBuf::from(&a.roots[0]);
        let f=path_string(root.join("test.txt"));
        let ext=path_string(outside.join("secret.txt"));
        fs::write(&ext,"synthetic outside").unwrap();
        assert!(write_text(&a,&f,"hello","rewrite").is_ok());
        assert_eq!(read_text(&a,&f).unwrap(),"hello");
        // Windows normally accepts case variants; exact canonical/handle checks
        // still prevent access to a distinct case-sensitive sibling.
        assert_eq!(read_text(&a,&f.to_lowercase()).unwrap(),"hello");
        assert_eq!(read_text(&a,&f.replace('\\',"/")).unwrap(),"hello");
        assert!(lexical_prefix(&PathBuf::from(f.to_lowercase()),&root));
        assert!(!lexical_prefix(&PathBuf::from(ext.to_lowercase()),&root));
        assert!(!inside(&PathBuf::from(r"C:\Test\allowed-other\file.txt"),&[PathBuf::from(r"C:\Test\Allowed")]));
        assert_eq!(call(&a,"read_file",&json!({"path":f,"origin":"llm","isUrl":false,"options":{}})).unwrap(),"hello");
        assert!(call(&a,"read_file",&json!({"path":f,"origin":"invalid"})).is_err());
        assert!(call(&a,"read_file",&json!({"path":f,"isUrl":"false"})).is_err());
        assert!(call(&a,"read_file",&json!({"path":f,"options":{"followLinks":true}})).is_err());
        assert!(call(&a,"read_file",&json!({"path":ext.to_lowercase(),"origin":"llm","isUrl":false})).is_err());
        assert!(call(&a,"read_file",&json!({"path":"https://example.invalid","isUrl":false})).is_err());
        let lines=path_string(root.join("lines.txt"));
        fs::write(&lines,"first\nsecond\nthird\n").unwrap();
        assert_eq!(call(&a,"read_file",&json!({"path":lines,"offset":-2,"length":1})).unwrap(),"second\nthird");
        assert_eq!(call(&a,"read_file",&json!({"path":lines,"offset":1,"length":1})).unwrap(),"second");
        assert!(call(&a,"read_file",&json!({"path":lines,"offset":-1001})).is_err());
        assert!(call(&a,"read_file",&json!({"path":lines,"offset":i64::MIN})).is_err());
        assert!(call(&a,"read_file",&json!({"path":lines,"length":1001})).is_err());
        assert!(write_text(&a,&f," world","append").is_ok());
        assert_eq!(read_text(&a,&f).unwrap(),"hello world");
        assert!(write_text(&a,&f,"updated","rewrite").is_ok());
        assert_eq!(read_text(&a,&f).unwrap(),"updated");
        let binary=root.join("binary.dat");fs::write(&binary,[0xff,0xfe,0x01]).unwrap();
        assert!(write_text(&a,&path_string(binary.clone()),"no","rewrite").is_err());
        assert_eq!(fs::read(binary).unwrap(),vec![0xff,0xfe,0x01]);
        assert!(read_text(&a,&ext).is_err());
        let mut guarded=a.clone();guarded.protected.push(fs::canonicalize(&root).unwrap());
        assert!(read_text(&guarded,&f).is_err());
        assert!(write_text(&a,&ext,"change","rewrite").is_err());
        assert_eq!(fs::read_to_string(&ext).unwrap(),"synthetic outside");
        let link=root.join("hardlink.txt");fs::hard_link(&ext,&link).unwrap();
        assert!(read_text(&a,&path_string(link.clone())).is_err());
        assert!(write_text(&a,&path_string(link),"change","rewrite").is_err());
        let ro=FolderAccess{read_only:true,terminal_approval:true,..a.clone()};
        let approved=FolderAccess{terminal_approval:true,..a.clone()};
        assert_eq!(tools(&approved).len(),8);
        assert!(requires_oauth(&approved));
        assert!(!requires_oauth(&ro));
        assert!(terminal_approval::Jobs::default().call(&ro,"Test","start_process",&json!({"command":"Get-Location","workdir":path_string(root.clone())})).is_err());
        assert!(write_text(&ro,&f,"no","rewrite").is_err());
        assert_eq!(tools(&ro).len(),4);
        assert!(call(&a,"start_process",&json!({"command":"test"})).is_err());
        assert!(call(&a,"set_config_value",&json!({})).is_err());
        assert!(call(&a,"read_file",&json!({"path":f,"isUrl":true})).is_err());
        fs::remove_dir_all(base).unwrap();
    }
}