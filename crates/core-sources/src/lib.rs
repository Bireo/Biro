//! Unified multi-source media abstraction:
//! Local / NAS SMB / WebDAV / Alist / Jellyfin / Emby + 100% Stremio-compatible superset addons.

pub mod jellyfin_emby;
pub mod local_smb;
pub mod stremio;
pub mod webdav_alist;
pub mod scan_policy;
pub use scan_policy::{ScanPolicy,ScanReport,ScanState};

use async_trait::async_trait;
use core_domain::{MediaItem, SourceKind, StreamCandidate};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SourceError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("XML parse error: {0}")]
    Xml(String),
    #[error("Protocol error: {0}")]
    Protocol(String),
    #[error("Configuration error: {0}")]
    Config(String),
}

#[async_trait]
pub trait MediaSource: Send + Sync {
    fn source_id(&self) -> &str;
    fn kind(&self) -> SourceKind;
    fn default_scan_policy(&self)->ScanPolicy {ScanPolicy::default()}
    async fn scan_library_report(&self,policy:ScanPolicy)->Result<ScanReport,SourceError>;
    async fn scan_library(&self) -> Result<Vec<MediaItem>, SourceError> {
      self.scan_library_report(self.default_scan_policy()).await?.into_legacy()
    }
    async fn resolve_streams(&self, item: &MediaItem) -> Result<Vec<StreamCandidate>, SourceError>;
}

#[cfg(test)]
mod tests {
    use super::local_smb::LocalOrSmbSource;
    use super::stremio::{parse_manifest_json, parse_streams_json};
    use super::webdav_alist::parse_propfind_xml;
    use super::MediaSource;
    use core_domain::{DynamicRange, SkipKind};

    #[tokio::test]
    async fn local_scanner_finds_videos_and_prioritizes_bilingual_ass_subtitles() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir
            .path()
            .join("Blade.Runner.2049.2017.2160p.DV.HDR10.Atmos.HEVC.mkv");
        std::fs::write(&video, b"fake video").unwrap();
        std::fs::write(
            dir.path()
                .join("Blade.Runner.2049.2017.2160p.DV.HDR10.Atmos.HEVC.en.srt"),
            b"1\n00:00:01,000 --> 00:00:02,000\nHi",
        )
        .unwrap();
        std::fs::write(
            dir.path()
                .join("Blade.Runner.2049.2017.2160p.DV.HDR10.Atmos.HEVC.chs&eng.ass"),
            b"[Script Info]",
        )
        .unwrap();

        let src = LocalOrSmbSource::local("local:test", dir.path());
        let items = src.scan_library().await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Blade Runner 2049");

        let streams = src.resolve_streams(&items[0]).await.unwrap();
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].subtitles.len(), 2);
        assert!(streams[0].subtitles[0].is_bilingual);
        assert_eq!(streams[0].subtitles[0].format.as_deref(), Some("ass"));

        let unc = LocalOrSmbSource::smb_uri_to_unc("smb://192.168.1.50/Movies/4K").unwrap();
        assert_eq!(unc.to_string_lossy(), r"\\192.168.1.50\Movies\4K");
    }

    #[test]
    fn parses_webdav_propfind_xml() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response>
            <D:href>/dav/movies/</D:href>
            <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/dav/movies/Interstellar.2014.2160p.HDR10.mkv</D:href>
            <D:propstat><D:prop><D:resourcetype/><D:getcontentlength>42000000</D:getcontentlength></D:prop></D:propstat>
          </D:response>
        </D:multistatus>"#;
        let entries = parse_propfind_xml(xml).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_collection);
        assert!(!entries[1].is_collection);
        assert_eq!(entries[1].content_length, Some(42_000_000));
    }

    #[test]
    fn parses_both_vanilla_stremio_and_xcinema_superset_addons() {
        // 1. Vanilla Stremio manifest & stream (zero xCinema fields)
        let vanilla_manifest = r#"{
            "id": "community.vanilla",
            "version": "1.0.0",
            "name": "Vanilla Addon",
            "resources": ["stream"],
            "types": ["movie"]
        }"#;
        let m1 = parse_manifest_json(vanilla_manifest).unwrap();
        assert!(m1.x_cinema.is_none());

        let vanilla_stream = r#"{
            "streams": [{
                "name": "1080p Fast",
                "title": "Demo.2025.1080p.WEB-DL.H265.mkv",
                "url": "https://cdn.example.com/demo.mkv"
            }]
        }"#;
        let s1 = parse_streams_json("community.vanilla", vanilla_stream).unwrap();
        assert_eq!(s1.len(), 1);
        assert_eq!(s1[0].specs.resolution.as_deref(), Some("1080p"));

        // 2. xCinema superset manifest & stream
        let ext_stream = r#"{
            "streams": [{
                "name": "4K DV 臻彩源",
                "url": "https://cdn.example.com/master.m3u8",
                "behaviorHints": {
                    "proxyHeaders": {
                        "request": { "Referer": "https://origin.example.com/" }
                    }
                },
                "xCinema": {
                    "mediaSpecs": {
                        "resolution": "2160p",
                        "dynamicRange": ["DV", "HDR10"],
                        "videoCodec": "HEVC",
                        "audioCodec": "EAC3-Atmos",
                        "bitrateKbps": 22000
                    },
                    "danmaku": { "dandanEpisodeId": 1008601 },
                    "skipSegments": [
                        { "kind": "intro", "startSec": 80.0, "endSec": 170.0 }
                    ]
                }
            }]
        }"#;
        let s2 = parse_streams_json("org.xcinema.test", ext_stream).unwrap();
        assert_eq!(s2.len(), 1);
        assert_eq!(s2[0].headers.get("Referer").map(String::as_str), Some("https://origin.example.com/"));
        assert!(s2[0].specs.dynamic_range.contains(&DynamicRange::DolbyVision));
        assert_eq!(s2[0].specs.bitrate_kbps, Some(22000));
        assert_eq!(s2[0].danmaku.as_ref().unwrap().dandan_episode_id, Some(1008601));
        assert_eq!(s2[0].skip_segments[0].kind, SkipKind::Intro);
    }
}

#[cfg(test)]
mod scan_policy_tests;
