//! Smart media filename scraper, auto-categorizer, and free legal metadata API clients.

pub mod clients;
pub mod parser;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MetadataError {
    #[error("HTTP request error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::clients::{parse_dandan_comment, DandanplayClient};
    use super::parser::{is_subtitle_file, is_video_file, parse_media_filename};
    use core_domain::{DynamicRange, MediaKind};

    #[test]
    fn parses_4k_dolby_vision_movie() {
        let p = parse_media_filename(
            "/NAS/Movies/Dune.Part.Two.2024.2160p.BluRay.REMUX.DV.HDR10.TrueHD.7.1.Atmos.HEVC.mkv",
        );
        assert_eq!(p.clean_title, "Dune Part Two");
        assert_eq!(p.year, Some(2024));
        assert_eq!(p.inferred_kind, MediaKind::Movie);
        assert!(p.specs.is_4k());
        assert!(p.specs.dynamic_range.contains(&DynamicRange::DolbyVision));
        assert!(p.specs.dynamic_range.contains(&DynamicRange::Hdr10));
        assert_eq!(p.specs.video_codec.as_deref(), Some("HEVC"));
        assert_eq!(p.specs.audio_channels, Some(8));
    }

    #[test]
    fn parses_chinese_fansub_anime() {
        let p = parse_media_filename(
            "/动漫/[VCB-Studio] Frieren [04][Ma10p_1080p][x265_flac_chs_ass].mkv",
        );
        assert_eq!(p.release_group.as_deref(), Some("VCB-Studio"));
        assert_eq!(p.clean_title, "Frieren");
        assert_eq!(p.episode, Some(4));
        assert_eq!(p.inferred_kind, MediaKind::Anime);
        assert!(p.specs.has_embedded_ass);
    }

    #[test]
    fn parses_series_and_variety() {
        let s = parse_media_filename("/剧集/Shogun.2024.S01E03.2160p.WEB-DL.DDP5.1.H265.mkv");
        assert_eq!(s.inferred_kind, MediaKind::Series);
        assert_eq!(s.season, Some(1));
        assert_eq!(s.episode, Some(3));
        assert_eq!(s.specs.audio_channels, Some(6));

        let v = parse_media_filename("/综艺/歌手2026 第05期 1080p.mp4");
        assert_eq!(v.inferred_kind, MediaKind::Variety);
        assert_eq!(v.episode, Some(5));
        assert!(is_video_file("movie.mkv"));
        assert!(is_subtitle_file("movie.chs.ass"));
    }

    #[test]
    fn computes_dandanplay_16mb_hash_and_signature() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"hello cinema core").unwrap();
        let (hash, size) = DandanplayClient::compute_first_16mb_md5(tmp.path()).unwrap();
        assert_eq!(size, 17);
        assert_eq!(hash.len(), 32);

        let cli = DandanplayClient::new("demo-app", "demo-secret").unwrap();
        let sig = cli.compute_signature("/api/v2/comment/1001", 1700000000);
        assert!(!sig.is_empty());

        let c = parse_dandan_comment("12.5,1,16777215,u1", "名场面".into()).unwrap();
        assert!((c.time_sec - 12.5).abs() < f64::EPSILON);
        assert_eq!(c.text, "名场面");
    }
}
