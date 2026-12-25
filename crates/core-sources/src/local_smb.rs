//! Local disk & NAS SMB (Windows UNC / mounted share) recursive scanner + sidecar subtitle matcher.

use crate::{MediaSource, SourceError};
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

    fn walk_videos(&self, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<(), SourceError> {
        if depth > self.max_depth || !dir.exists() {
            return Ok(());
        }
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                self.walk_videos(&path, depth + 1, out)?;
            } else if path
                .to_str()
                .is_some_and(is_video_file)
            {
                out.push(path);
            }
        }
        Ok(())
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
            if !p.is_file() {
                continue;
            }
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

    async fn scan_library(&self) -> Result<Vec<MediaItem>, SourceError> {
        let mut files = Vec::new();
        self.walk_videos(&self.root_path, 0, &mut files)?;
        files.sort();

        let mut items = Vec::with_capacity(files.len());
        for file in files {
            let path_str = file.to_string_lossy().to_string();
            let parsed = parse_media_filename(&path_str);
            items.push(MediaItem {
                id: stable_id(&self.source_id, &path_str),
                kind: parsed.inferred_kind,
                title: parsed.clean_title,
                original_title: None,
                year: parsed.year,
                overview: None,
                genres: Vec::new(),
                rating: None,
                external_ids: ExternalIds::default(),
                artwork: ArtworkSet::default(),
                season_number: parsed.season,
                episode_number: parsed.episode,
                runtime_sec: None,
                source_id: self.source_id.clone(),
                source_path: path_str,
                updated_at: Utc::now(),
            });
        }
        Ok(items)
    }

    async fn resolve_streams(&self, item: &MediaItem) -> Result<Vec<StreamCandidate>, SourceError> {
        let path = Path::new(&item.source_path);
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
