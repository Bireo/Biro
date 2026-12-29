//! Ephemeral chain of trust for runtimes extracted from independently pinned
//! publisher archives. Untrusted legacy files and editable local manifests
//! cannot create a receipt. A clean generation is the only enrollment path.
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,BTreeSet},fs,io::Read,path::{Component,Path,PathBuf}};

#[derive(Clone,Debug,PartialEq,Eq)]
struct FileProof { size:u64, sha256:String }
#[derive(Clone,Debug,Default,PartialEq,Eq)]
struct TreeProof { files:BTreeMap<PathBuf,FileProof>, dirs:BTreeSet<PathBuf> }

#[derive(Clone,Debug)]
pub(super) struct RuntimeSeal {
    root:PathBuf,
    source_id:String,
    proof:TreeProof,
}

fn link_or_reparse(meta:&fs::Metadata)->bool{
    if meta.file_type().is_symlink(){return true;}
    #[cfg(windows)] {use std::os::windows::fs::MetadataExt; if meta.file_attributes()&0x400!=0{return true;}}
    false
}
pub(super) fn clean_relative(path:&Path)->bool{
    !path.as_os_str().is_empty()&&path.components().all(|c| {
        let Component::Normal(s)=c else{return false;};
        let Some(s)=s.to_str() else{return false;};
        let upper=s.split('.').next().unwrap_or("").to_ascii_uppercase();
        !s.is_empty()&&!s.ends_with(' ')&&!s.ends_with('.')
            &&!s.chars().any(|c|c.is_control()||matches!(c,':'|'<'|'>'|'"'|'|'|'?'|'*'|'/'|'\\'))
            &&!matches!(upper.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$")
            &&!upper.strip_prefix("COM").or_else(||upper.strip_prefix("LPT"))
                .is_some_and(|suffix|matches!(suffix,"0"|"1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³"))
    })
}
fn validate_root(root:&Path)->Result<(),String>{
    if !root.is_absolute(){return Err("可信运行时根必须是绝对路径".into());}
    for ancestor in root.ancestors(){
        if ancestor.as_os_str().is_empty(){continue;}
        let meta=fs::symlink_metadata(ancestor).map_err(|e|e.to_string())?;
        if !meta.is_dir()||link_or_reparse(&meta){return Err("可信运行时根目录包含链接或无效祖先".into());}
    }
    Ok(())
}
pub(super) fn checked_path(root:&Path,rel:&Path)->Result<PathBuf,String>{
    if !clean_relative(rel){return Err("非法可信运行时路径".into());}
    validate_root(root)?;
    let mut p=root.to_path_buf();
    for c in rel.components(){
        p.push(c.as_os_str());
        let m=fs::symlink_metadata(&p).map_err(|e|e.to_string())?;
        if link_or_reparse(&m){return Err("可信运行时路径包含链接".into());}
    }
    Ok(p)
}
fn file_proof(p:&Path)->Result<FileProof,String>{
    let before=fs::symlink_metadata(p).map_err(|e|e.to_string())?;
    if !before.is_file()||link_or_reparse(&before){return Err("运行时包含非普通文件".into());}
    let mut f=fs::File::open(p).map_err(|e|e.to_string())?;
    let mut h=Sha256::new();let mut size=0u64;let mut buf=vec![0u8;1024*1024];
    loop {let n=f.read(&mut buf).map_err(|e|e.to_string())?;if n==0{break;}h.update(&buf[..n]);size+=n as u64;}
    let after=fs::symlink_metadata(p).map_err(|e|e.to_string())?;
    if !after.is_file()||link_or_reparse(&after)||size!=before.len()||size!=after.len()||before.modified().ok()!=after.modified().ok(){
        return Err("核验过程中运行时文件变化".into());
    }
    Ok(FileProof{size,sha256:format!("{:x}",h.finalize())})
}
fn scan(root:&Path,scope:&Path)->Result<TreeProof,String>{
    validate_root(root)?;
    let p=if scope.as_os_str().is_empty(){root.to_path_buf()}else{checked_path(root,scope)?};
    let mut todo=vec![(p,scope.to_path_buf(),0usize)];
    let mut proof=TreeProof::default();
    let mut folded=BTreeSet::new();
    while let Some((p,rel,depth))=todo.pop(){
        if depth>20||proof.files.len()+proof.dirs.len()>100_000 {return Err("运行时清单超出安全界限".into());}
        if !rel.as_os_str().is_empty() {
            if !clean_relative(&rel)||!folded.insert(rel.to_str().ok_or("运行时路径非 UTF-8")?.to_uppercase()){
                return Err("运行时路径冲突或非法名称".into());
            }
        }
        let m=fs::symlink_metadata(&p).map_err(|e|e.to_string())?;
        if link_or_reparse(&m){return Err("运行时包含文件系统链接".into());}
        if m.is_dir(){
            if !rel.as_os_str().is_empty(){proof.dirs.insert(rel.clone());}
            for item in fs::read_dir(&p).map_err(|e|e.to_string())?{
                let entry=item.map_err(|e|e.to_string())?;
                let next=rel.join(entry.file_name());
                // Download archives are never an execution search path: source
                // pins are checked separately during enrollment. No executable
                // candidate finder may enter this cache.
                if scope.as_os_str().is_empty()&&next==Path::new("downloads"){continue;}
                todo.push((entry.path(),next,depth+1));
            }
        }else if m.is_file(){
            proof.files.insert(rel,file_proof(&p)?);
        }else{return Err("运行时含不支持的文件类型".into());}
    }
    Ok(proof)
}
impl RuntimeSeal{
    /// Caller MUST create a fresh generation, validate all publisher assets,
    /// extract/normalize only within it, and pass immutable expected source pins.
    /// A locally persisted checksum can never enter this function as authority.
    pub(super) fn from_clean_verified_install(root:&Path,source_id:String,pins:&[(PathBuf,String)])->Result<Self,String>{
        if pins.is_empty()||source_id.is_empty(){return Err("缺少独立可信发布来源".into());}
        let meta=fs::symlink_metadata(root).map_err(|e|e.to_string())?;
        if !meta.is_dir()||link_or_reparse(&meta){return Err("非法可信运行时根目录".into());}
        for (rel,expected) in pins{
            if expected.len()!=64||!expected.bytes().all(|b|b.is_ascii_hexdigit()) {return Err("资源未固定SHA-256".into());}
            let p=checked_path(root,rel)?;
            if !file_proof(&p)?.sha256.eq_ignore_ascii_case(expected){return Err("发布者摘要不匹配".into());}
        }
        let proof=scan(root,Path::new(""))?;
        if proof.files.is_empty(){return Err("可信运行时无文件".into());}
        Ok(Self{root:root.to_path_buf(),source_id,proof})
    }
    // Re-enrollment on a later process starts from an independently rebuilt
    // clean publisher-pinned generation, never from a serialized local seal.
    // Compare the previously installed tree to that fresh derived proof to
    // avoid replacing/duplicating a valid existing generation.
    pub(super) fn rebind_existing(&self,old:&Path,pins:&[(PathBuf,String)])->Result<Self,String>{
        if old==self.root||old.parent()!=self.root.parent(){return Err("历史运行目录范围不符".into());}
        validate_root(old)?;
        for(rel,expected)in pins{
            let p=checked_path(old,rel)?;
            if !file_proof(&p)?.sha256.eq_ignore_ascii_case(expected){return Err("历史缓存发布摘要不匹配".into());}
        }
        let proof=scan(old,Path::new(""))?;
        if proof!=self.proof{return Err("历史运行目录内容有变更；需用户重新核验安装".into());}
        Ok(Self{root:old.to_path_buf(),source_id:self.source_id.clone(),proof})
    }
    pub(super) fn root(&self)->&Path{&self.root}
    pub(super) fn source_id(&self)->&str{&self.source_id}
    pub(super) fn verify_scope(&self,scope:&Path)->Result<(),String>{
        if scope.starts_with("downloads"){return Err("下载缓存不能运行".into());}
        let actual=scan(&self.root,scope)?;
        let expected=TreeProof{
            files:self.proof.files.iter().filter(|(k,_)|k.starts_with(scope)).map(|(k,v)|(k.clone(),v.clone())).collect(),
            dirs:self.proof.dirs.iter().filter(|k|k.starts_with(scope)).cloned().collect(),
        };
        if expected.files.is_empty()||actual!=expected{return Err("运行时文件/目录清单已变化，请重新核验安装".into());}
        Ok(())
    }
    // Deployment hints are immutable in-memory metadata, NOT permission to execute.
    // Only execution methods below perform current integrity checks.
    pub(super) fn hint_file(&self, rel:&Path)->Option<PathBuf>{
        if rel.starts_with("downloads")||!self.proof.files.contains_key(rel){return None;}
        Some(self.root.join(rel))
    }
    pub(super) fn hint_tree(&self,scope:&Path)->Option<PathBuf>{
        if scope.starts_with("downloads")||!self.proof.dirs.contains(scope)
            ||!self.proof.files.keys().any(|p|p.starts_with(scope)){return None;}
        Some(self.root.join(scope))
    }
    fn unique_relative(&self,scope:&Path,name:&str)->Option<&PathBuf>{
        if scope.starts_with("downloads"){return None;}
        let mut found=self.proof.files.keys().filter(|p|p.starts_with(scope)&&p.file_name().is_some_and(|s|s.to_string_lossy().eq_ignore_ascii_case(name)));
        let p=found.next()?;
        if found.next().is_some(){return None;}
        Some(p)
    }
    pub(super) fn hint_unique(&self,scope:&Path,name:&str)->Option<PathBuf>{
        self.unique_relative(scope,name).map(|p|self.root.join(p))
    }
    pub(super) fn find_verified_unique(&self,scope:&Path,name:&str)->Result<Option<PathBuf>,String>{
        let Some(p)=self.unique_relative(scope,name) else{return Ok(None);};
        // Windows loader CWD and PATH are the exact executable directory, not
        // archive parents. Hash that whole execution closure once, not docs,
        // cached archive, model(s), or unrelated directories.
        let parent=p.parent().ok_or("缺少执行目录")?;
        if !parent.starts_with(scope){return Err("执行目录超出可信范围".into());}
        self.verify_scope(parent)?;
        checked_path(&self.root,p).map(Some)
    }
    pub(super) fn find_verified_many_unique(&self,scope:&Path,names:&[&str])->Result<Option<Vec<PathBuf>>,String>{
        if names.is_empty(){return Ok(Some(Vec::new()));}
        let Some(paths)=names.iter().map(|name|self.unique_relative(scope,name)).collect::<Option<Vec<_>>>()else{return Ok(None);};
        let mut verified=std::collections::HashSet::new();
        for rel in &paths{
            let parent=rel.parent().ok_or("missing tool directory")?;
            if !parent.starts_with(scope){return Err("tool directory outside trusted scope".into());}
            // Exactly the same executable closure verification; one scan per distinct parent in this operation only.
            if verified.insert(parent.to_path_buf()){self.verify_scope(parent)?;}
        }
        paths.into_iter().map(|p|checked_path(&self.root,p)).collect::<Result<Vec<_>,_>>().map(Some)
    }
    #[cfg(test)]
    pub(super) fn find_unique(&self,scope:&Path,name:&str)->Option<PathBuf>{
        self.find_verified_unique(scope,name).ok().flatten()
    }
    pub(super) fn contains(&self,rel:&Path)->bool{self.proof.files.contains_key(rel)}
    pub(super) fn file(&self,rel:&Path)->Option<PathBuf>{
        if rel.starts_with("downloads"){return None;}
        let expected=self.proof.files.get(rel)?;
        let p=checked_path(&self.root,rel).ok()?;
        if &file_proof(&p).ok()?!=expected{return None;}
        Some(p)
    }
}

/// The executable path must already have passed a RuntimeSeal lookup (or be
/// the explicitly selected trusted OS tool). Canonicalize the exact file and
/// its checked non-reparse parent before CreateProcessW, which otherwise fails
/// with error 3 for long official nested archive paths. No alternative search.
#[cfg(windows)]
pub(crate) fn trusted_os_search_dirs()->Result<Vec<PathBuf>,String>{
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::{GetSystemDirectoryW,GetWindowsDirectoryW};
    let mut system=vec![0u16;32768];
    let mut windows_dir=vec![0u16;32768];
    let n=unsafe{GetSystemDirectoryW(Some(&mut system))} as usize;
    let m=unsafe{GetWindowsDirectoryW(Some(&mut windows_dir))} as usize;
    if n==0||n>=system.len()||m==0||m>=windows_dir.len(){return Err("无法确认Windows系统目录".into());}
    let dirs=vec![PathBuf::from(std::ffi::OsString::from_wide(&system[..n])),PathBuf::from(std::ffi::OsString::from_wide(&windows_dir[..m]))];
    for dir in &dirs{validate_root(dir)?;}
    Ok(dirs)
}
#[cfg(not(windows))]
pub(crate) fn trusted_os_search_dirs()->Result<Vec<PathBuf>,String>{Ok(vec![PathBuf::from("/usr/bin"),PathBuf::from("/bin")])}

#[cfg(windows)]
fn same_opened_file(original:&Path,canonical:&Path)->Result<bool,String>{
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    #[derive(Clone,Copy,Default)]
    struct FileTime{low:u32,high:u32}
    #[repr(C)]
    #[derive(Default)]
    struct Info{attributes:u32,created:FileTime,accessed:FileTime,written:FileTime,volume:u32,size_high:u32,size_low:u32,links:u32,index_high:u32,index_low:u32}
    #[link(name="kernel32")]
    unsafe extern "system"{fn GetFileInformationByHandle(file:*mut std::ffi::c_void,info:*mut Info)->i32;}
    fn identity(p:&Path)->Result<(u32,u32,u32),String>{
        let file=fs::File::open(p).map_err(|_|"无法读取已核验扩展工具文件身份")?;
        let mut info=Info::default();
        if unsafe{GetFileInformationByHandle(file.as_raw_handle(),&mut info)}==0{return Err("无法确认已核验扩展工具文件身份".into());}
        Ok((info.volume,info.index_high,info.index_low))
    }
    Ok(identity(original)?==identity(canonical)?)
}
#[cfg(unix)]
fn same_opened_file(original:&Path,canonical:&Path)->Result<bool,String>{
    use std::os::unix::fs::MetadataExt;
    let a=fs::metadata(original).map_err(|_|"无法确认扩展工具文件身份")?;
    let b=fs::metadata(canonical).map_err(|_|"无法确认规范路径文件身份")?;
    Ok(a.dev()==b.dev()&&a.ino()==b.ino())
}
#[cfg(not(any(windows,unix)))]
fn same_opened_file(original:&Path,canonical:&Path)->Result<bool,String>{
    Ok(original==canonical)
}

pub(crate) fn verified_tool_command(path:&Path)->Result<std::process::Command,String>{
    if !path.is_absolute(){return Err("运行扩展工具需要绝对可信路径".into());}
    let parent=path.parent().ok_or("运行扩展工具缺少可信父目录")?;
    validate_root(parent)?;
    let meta=fs::symlink_metadata(path).map_err(|_|"已核验扩展工具路径失效")?;
    if !meta.is_file()||link_or_reparse(&meta){return Err("已核验扩展工具不是普通文件".into());}
    let canonical_parent=parent.canonicalize().map_err(|_|"无法规范化已核验扩展目录")?;
    let canonical_path=path.canonicalize().map_err(|_|"无法规范化已核验扩展工具")?;
    validate_root(&canonical_parent)?;
    if canonical_path.parent()!=Some(canonical_parent.as_path()){
        return Err("规范化扩展工具已越出可信父目录".into());
    }
    #[cfg(windows)]
    if !canonical_path.file_name().and_then(|n|n.to_str()).zip(path.file_name().and_then(|n|n.to_str())).is_some_and(|(a,b)|a.eq_ignore_ascii_case(b)){
        return Err("规范化扩展工具文件名不一致".into());
    }
    #[cfg(not(windows))]
    if canonical_path.file_name()!=path.file_name(){return Err("规范化扩展工具文件名不一致".into());}
    let canonical_meta=fs::symlink_metadata(&canonical_path).map_err(|_|"规范化扩展工具失效")?;
    if !canonical_meta.is_file()||link_or_reparse(&canonical_meta)||!same_opened_file(path,&canonical_path)?{
        return Err("规范化扩展工具身份不一致".into());
    }
    // Original and canonical paths resolve the exact already-verified file:
    // all ancestors regular, same file name and canonical parent. The latter
    // is a verbatim Windows path, not a shortened alias or PATH fallback.
    let mut cmd=std::process::Command::new(&canonical_path);
    cmd.current_dir(&canonical_parent);
    let mut dirs=vec![parent.to_path_buf()];dirs.extend(trusted_os_search_dirs()?);
    let search=std::env::join_paths(dirs).map_err(|_|"可信运行工具PATH无效")?;
    cmd.env("PATH",search);
    for var in ["PYTHONHOME","PYTHONPATH","PYTHONSTARTUP","PYTHONUSERBASE","LUA_PATH","LUA_CPATH","MPV_HOME","LD_PRELOAD","LD_LIBRARY_PATH","FFREPORT","QT_PLUGIN_PATH"]{
        cmd.env_remove(var);
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(root:&Path)->RuntimeSeal{
        fs::create_dir_all(root.join("downloads")).unwrap();
        fs::create_dir_all(root.join("runtime")).unwrap();
        fs::write(root.join("downloads/release.zip"),b"publisher archive fixture").unwrap();
        fs::write(root.join("runtime/engine.exe"),b"derived fixture binary without execution").unwrap();
        fs::write(root.join("runtime/adjacent.dll"),b"fixture library").unwrap();
        let pin=file_proof(&root.join("downloads/release.zip")).unwrap().sha256;
        RuntimeSeal::from_clean_verified_install(root,"fixture-identity".into(),&[("downloads/release.zip".into(),pin)]).unwrap()
    }
    fn unique_test_path()->PathBuf{
        std::env::temp_dir().join(format!("biro-trust-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()))
    }
    #[test]fn command_resolves_canonical_exact_file_without_search(){
        let root=unique_test_path();
        fs::create_dir_all(root.join("long-relative-folder")).unwrap();
        let path=root.join("long-relative-folder").join("engine.exe");
        fs::write(&path,b"owned inert test file; never executed").unwrap();
        let command=verified_tool_command(&path).unwrap();
        assert_eq!(Path::new(command.get_program()),path.canonicalize().unwrap());
        assert_eq!(command.get_current_dir(),Some(path.parent().unwrap().canonicalize().unwrap().as_path()));
        assert!(verified_tool_command(Path::new("engine.exe")).is_err());
        assert!(verified_tool_command(&root.join("absent.exe")).is_err());
        let _=fs::remove_dir_all(root);
    }
    #[test]fn paired_tool_scope_hashes_all_required_bytes_without_accepting_tamper(){
        let root=unique_test_path();let _=sample(&root);
        fs::write(root.join("runtime/probe.exe"),b"owned inert second tool").unwrap();
        let pin=file_proof(&root.join("downloads/release.zip")).unwrap().sha256;
        let seal=RuntimeSeal::from_clean_verified_install(&root,"fixture-identity".into(),&[("downloads/release.zip".into(),pin)]).unwrap();
        let scope=Path::new("runtime");let pair=seal.find_verified_many_unique(scope,&["engine.exe","probe.exe"]).unwrap().unwrap();
        assert_eq!(pair,vec![root.join("runtime/engine.exe"),root.join("runtime/probe.exe")]);
        assert!(seal.find_verified_many_unique(scope,&["engine.exe","missing.exe"]).unwrap().is_none());
        let dll=root.join("runtime/adjacent.dll");let modified=fs::metadata(&dll).unwrap().modified().unwrap();
        fs::write(&dll,b"fixture LIBRARY").unwrap();fs::File::options().write(true).open(&dll).unwrap().set_times(fs::FileTimes::new().set_modified(modified)).unwrap();
        assert!(seal.find_verified_many_unique(scope,&["engine.exe","probe.exe"]).is_err());
        let _=fs::remove_dir_all(root);
    }
    #[test]fn publisher_digest_and_clean_runtime_scope(){
        let root=unique_test_path();let seal=sample(&root);
        assert!(seal.find_unique(Path::new("runtime"),"engine.exe").is_some());
        assert!(seal.verify_scope(Path::new("downloads")).is_err());
        assert!(RuntimeSeal::from_clean_verified_install(&root,"fixture-identity".into(),&[("downloads/release.zip".into(),"0".repeat(64))]).is_err());
        let dll=root.join("runtime/adjacent.dll");
        let modified=fs::metadata(&dll).unwrap().modified().unwrap();
        fs::write(&dll,b"fixture LIBRARY").unwrap(); // same byte length
        fs::File::options().write(true).open(&dll).unwrap().set_times(fs::FileTimes::new().set_modified(modified)).unwrap();
        assert_eq!(fs::metadata(&dll).unwrap().modified().unwrap(),modified);
        assert!(seal.find_unique(Path::new("runtime"),"engine.exe").is_none(),"adjacent DLL modification must block executable");
        let _=fs::remove_dir_all(root);
    }
    #[test]fn historical_tree_must_equal_independently_rebuilt_publisher_tree(){
        let parent=unique_test_path();let fresh_path=parent.join("new");let old_path=parent.join("old");
        let fresh=sample(&fresh_path);let _old=sample(&old_path);
        let pin=file_proof(&fresh_path.join("downloads/release.zip")).unwrap().sha256;
        let pins=[(PathBuf::from("downloads/release.zip"),pin)];
        let restored=fresh.rebind_existing(&old_path,&pins).unwrap();
        assert_eq!(restored.root(),old_path.as_path());
        std::fs::write(old_path.join("runtime/injected.dll"),b"untrusted extra").unwrap();
        assert!(fresh.rebind_existing(&old_path,&pins).is_err());
        std::fs::remove_file(old_path.join("runtime/injected.dll")).unwrap();
        let path=old_path.join("runtime/adjacent.dll");let modified=fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path,b"fixture LIBRARY").unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_times(fs::FileTimes::new().set_modified(modified)).unwrap();
        assert!(fresh.rebind_existing(&old_path,&pins).is_err());
        assert!(old_path.is_dir(),"never delete prior generation on mismatch");
        let _=fs::remove_dir_all(parent);
    }
    #[test]fn extra_side_loads_missing_and_local_manifest_cannot_admit(){
        let root=unique_test_path();let seal=sample(&root);
        fs::write(root.join("runtime/injected.dll"),b"unexpected fixture").unwrap();
        assert!(seal.find_unique(Path::new("runtime"),"engine.exe").is_none());
        fs::remove_file(root.join("runtime/injected.dll")).unwrap();
        fs::remove_file(root.join("runtime/adjacent.dll")).unwrap();
        assert!(seal.verify_scope(Path::new("runtime")).is_err());
        assert!(RuntimeSeal::from_clean_verified_install(&root,"local-only".into(),&[]).is_err());
        let _=fs::remove_dir_all(root);
    }
}
