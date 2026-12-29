//! Local disk & NAS SMB (Windows UNC / mounted share) recursive scanner + sidecar subtitle matcher.

use crate::{MediaSource, SourceError,ScanPolicy,ScanReport};
use crate::scan_policy::Collector;
use std::sync::{Arc,Mutex,OnceLock,atomic::{AtomicBool,Ordering}};
use std::collections::HashSet;
use async_trait::async_trait;
use chrono::Utc;
use core_domain::{
    ArtworkSet, ExternalIds, MediaItem, SourceKind, StreamCandidate, SubtitleTrack,
};
use core_metadata::parser::{is_subtitle_file, is_video_file, parse_media_filename};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Supports both local directories and NAS SMB shares (e.g. `\\192.168.1.10\Media` on Windows
/// or OS-mounted SMB volumes on macOS/Linux/Android/iOS).
#[derive(Clone)]
pub struct LocalOrSmbSource {
    source_id: String,
    kind: SourceKind,
    root_path: PathBuf,
    max_depth: usize,
}

impl LocalOrSmbSource {
    pub fn local(source_id: impl Into<String>, root_path: impl Into<PathBuf>) -> Self {
        Self {
            source_id: source_id.into(),
            kind: SourceKind::Local,
            root_path: root_path.into(),
            max_depth: 6,
        }
    }

    pub fn smb_share(source_id: impl Into<String>, share_root: impl Into<PathBuf>) -> Self {
        Self {
            source_id: source_id.into(),
            kind: SourceKind::Smb,
            root_path: share_root.into(),
            max_depth: 6,
        }
    }

    /// Converts an `smb://host/share/subpath` URI into a native Windows UNC path `\\host\share\subpath`.
    pub fn smb_uri_to_unc(uri: &str) -> Result<PathBuf, SourceError> {
        let parsed = url::Url::parse(uri).map_err(|e| SourceError::Config(e.to_string()))?;
        if parsed.scheme() != "smb" {
            return Err(SourceError::Config("Expected smb:// scheme".into()));
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| SourceError::Config("Missing SMB host".into()))?;
        let rel = parsed.path().trim_matches('/').replace('/', "\\");
        if rel.is_empty() {
            return Err(SourceError::Config("Missing SMB share name".into()));
        }
        Ok(PathBuf::from(format!(r"\\{host}\{rel}")))
    }


    fn link_or_reparse(meta:&std::fs::Metadata)->bool{
        if meta.file_type().is_symlink(){return true;}
        #[cfg(windows)] {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {return true;}
        }
        false
    }

    fn scan_worker(&self, shared:&Arc<Mutex<Collector>>,cancel:&AtomicBool) {
        let issue=|code|{if let Ok(mut c)=shared.lock(){c.issue(code);}};
        let active=||!cancel.load(Ordering::Acquire)&&shared.lock().is_ok_and(|mut c|c.remaining().is_some());
        let meta=match std::fs::symlink_metadata(&self.root_path){Ok(v)=>v,Err(_)=>{issue("root_unavailable");return;}};
        if !meta.is_dir()||Self::link_or_reparse(&meta){issue("root_not_regular_directory");return;}
        let root=match std::fs::canonicalize(&self.root_path){Ok(v)=>v,Err(_)=>{issue("root_unavailable");return;}};
        let policy=shared.lock().map(|c|c.policy).unwrap_or(ScanPolicy::local_default());
        let mut visited=HashSet::new();let mut stack=vec![(self.root_path.clone(),0usize)];
        'walk: while let Some((dir,depth))=stack.pop(){
            if !active(){break;}
            let canonical=match std::fs::canonicalize(&dir){Ok(v)=>v,Err(_)=>{issue("directory_unavailable");continue;}};
            if !canonical.starts_with(&root){issue("outside_root");continue;}
            if !visited.insert(canonical){issue("directory_cycle");continue;}
            if !shared.lock().is_ok_and(|mut c|c.begin_directory()){break;}
            let entries=match std::fs::read_dir(&dir){Ok(v)=>v,Err(_)=>{issue("directory_unavailable");continue;}};
            if !active(){break;}
            if let Ok(mut c)=shared.lock(){c.success();}
            for entry in entries{
                if !active(){break 'walk;}
                if !shared.lock().is_ok_and(|mut c|c.count_raw(1)==1){break 'walk;}
                let entry=match entry{Ok(v)=>v,Err(_)=>{issue("entry_unavailable");continue;}};
                let path=entry.path();let meta=match std::fs::symlink_metadata(&path){Ok(v)=>v,Err(_)=>{issue("entry_unavailable");continue;}};
                if Self::link_or_reparse(&meta){issue("link_or_reparse_skipped");continue;}
                if meta.is_dir(){
                    if policy.include_subfolders&&depth<policy.max_depth{stack.push((path,depth+1));}
                    else if policy.include_subfolders{issue("depth_limit");}
                    continue;
                }
                if !meta.is_file(){continue;}
                let Some(path_str)=path.to_str().filter(|s|is_video_file(s))else{continue;};
                let parsed=parse_media_filename(path_str);
                let item=MediaItem{id:stable_id(&self.source_id,path_str),kind:parsed.inferred_kind,title:parsed.clean_title,
                    original_title:None,year:parsed.year,overview:None,genres:Vec::new(),rating:None,external_ids:ExternalIds::default(),
                    artwork:ArtworkSet::default(),season_number:parsed.season,episode_number:parsed.episode,runtime_sec:None,
                    source_id:self.source_id.clone(),source_path:path_str.to_owned(),updated_at:Utc::now()};
                if !active(){break 'walk;}
                if !shared.lock().is_ok_and(|mut c|c.add(item)){break 'walk;}
            }
        }
    }
    fn find_sidecar_subtitles(video_path: &Path) -> Vec<SubtitleTrack> {
        let Some(parent) = video_path.parent() else {
            return Vec::new();
        };
        let Some(video_stem) = video_path.file_stem().and_then(|s| s.to_str()) else {
            return Vec::new();
        };
        let mut tracks = Vec::new();
        let Ok(entries) = std::fs::read_dir(parent) else {
            return tracks;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(meta)=std::fs::symlink_metadata(&p)else{continue;};
            if !meta.is_file()||Self::link_or_reparse(&meta){continue;}
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_subtitle_file(name) || !name.starts_with(video_stem) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let is_bilingual = lower.contains("chs&eng")
                || lower.contains("zh-en")
                || lower.contains("双语")
                || lower.contains("bilingual");
            let lang = if lower.contains("chs") || lower.contains("zh") || lower.contains("sc") || lower.contains("简体") {
                "zh-CN"
            } else if lower.contains("cht") || lower.contains("tc") || lower.contains("繁体") {
                "zh-TW"
            } else if lower.contains("eng") || lower.contains(".en.") {
                "en"
            } else {
                "und"
            };
            let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
            tracks.push(SubtitleTrack {
                id: stable_id("sub", &p.to_string_lossy()),
                lang: lang.to_string(),
                label: name.to_string(),
                url: p.to_string_lossy().to_string(),
                format: ext,
                is_bilingual,
            });
        }
        // Sort bilingual/Chinese ASS subtitles first.
        tracks.sort_by_key(|t| {
            (
                !t.is_bilingual,
                t.lang != "zh-CN",
                t.format.as_deref() != Some("ass"),
            )
        });
        tracks
    }
}

pub(crate) fn stable_id(prefix: &str, key: &str) -> String {
    let hash = hex::encode(Sha256::digest(key.as_bytes()));
    format!("{prefix}:{}", &hash[..16])
}

#[async_trait]
impl MediaSource for LocalOrSmbSource {
    fn source_id(&self) -> &str {
        &self.source_id
    }

    fn kind(&self) -> SourceKind {
        self.kind
    }

    fn default_scan_policy(&self)->ScanPolicy{ScanPolicy{max_depth:self.max_depth,..ScanPolicy::local_default()}}

    async fn scan_library_report(&self,policy:ScanPolicy)->Result<ScanReport,SourceError>{
        static SCANNERS:OnceLock<Arc<tokio::sync::Semaphore>>=OnceLock::new();
        let policy=policy.bounded();let shared=Arc::new(Mutex::new(Collector::new(policy)));
        let cancel=Arc::new(AtomicBool::new(false));
        struct CancelOnDrop(Arc<AtomicBool>);impl Drop for CancelOnDrop{fn drop(&mut self){self.0.store(true,Ordering::Release);}}
        let _cancel=CancelOnDrop(cancel.clone());
        let limit=std::time::Duration::from_millis(policy.deadline_ms);
        let started=std::time::Instant::now();
        let permit=match tokio::time::timeout(limit,SCANNERS.get_or_init(||Arc::new(tokio::sync::Semaphore::new(2))).clone().acquire_owned()).await{
            Ok(Ok(p))=>p,_=>{let mut c=shared.lock().map_err(|_|SourceError::Protocol("scan unavailable".into()))?;c.issue("worker_unavailable");return Ok(c.snapshot());}
        };
        let source=self.clone();let shared_worker=shared.clone();let cancel_worker=cancel.clone();
        let job=tokio::task::spawn_blocking(move || {let _permit=permit;source.scan_worker(&shared_worker,&cancel_worker);});
        match tokio::time::timeout(limit.saturating_sub(started.elapsed()),job).await{
            Ok(Ok(()))=>{},Ok(Err(_))=>{if let Ok(mut c)=shared.lock(){c.issue("worker_failure");}},
            Err(_)=>{cancel.store(true,Ordering::Release);if let Ok(mut c)=shared.lock(){c.issue("deadline");}}
        }
        let c=shared.lock().map_err(|_|SourceError::Protocol("scan unavailable".into()))?;
        Ok(c.snapshot())
    }

    async fn resolve_streams(&self, item: &MediaItem) -> Result<Vec<StreamCandidate>, SourceError> {
        if item.source_id!=self.source_id{return Err(SourceError::Config("source identity mismatch".into()));}
        let path = Path::new(&item.source_path);
        let root=std::fs::canonicalize(&self.root_path)?;
        let meta=std::fs::symlink_metadata(path)?;
        let resolved=std::fs::canonicalize(path)?;
        if !meta.is_file()||Self::link_or_reparse(&meta)||!resolved.starts_with(&root){
            return Err(SourceError::Config("media path outside configured root".into()));
        }
        let parsed = parse_media_filename(&item.source_path);
        let subtitles = Self::find_sidecar_subtitles(path);
        let label = match (self.kind, &parsed.specs.resolution) {
            (SourceKind::Smb, Some(res)) => format!("NAS SMB · {res}"),
            (SourceKind::Smb, None) => "NAS SMB 直连".into(),
            (_, Some(res)) => format!("本地直连 · {res}"),
            _ => "本地直连".into(),
        };

        Ok(vec![StreamCandidate {
            id: stable_id("stream", &item.source_path),
            source_id: self.source_id.clone(),
            source_kind: self.kind,
            label,
            url: item.source_path.clone(),
            headers: BTreeMap::new(),
            specs: parsed.specs,
            subtitles,
            danmaku: None,
            skip_segments: Vec::new(),
            measured_ttfb_ms: Some(1),
        }])
    }
}
