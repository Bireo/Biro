//! PlayerBackend Trait, multi-source ranking & seamless failover coordinator,
//! auto-skip intro/outro, cellular-aware next-episode preloader, and Windows enhancer pack verifier.

use crate::PlayerError;
use async_trait::async_trait;
use core_domain::{
    AutomationPolicy, DynamicRange, EnhancementConfig, HardwareProfile, NetworkKind,
    PlaybackTelemetry, SkipSegment, SourceKind, StreamCandidate,
};
use core_hw::compute_capabilities;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayRequest {
    pub media_id: String,
    pub candidate: StreamCandidate,
    pub start_position_ms: u64,
    pub enhancement: EnhancementConfig,
}

/// Stage-agnostic player engine trait decoupling Flutter/Rust orchestration from libmpv bindings.
#[async_trait]
pub trait PlayerBackend: Send + Sync {
    async fn play(&self, request: PlayRequest) -> Result<(), PlayerError>;
    async fn seek(&self, position_ms: u64) -> Result<(), PlayerError>;
    async fn set_paused(&self, paused: bool) -> Result<(), PlayerError>;
    async fn apply_enhancement(&self, config: EnhancementConfig) -> Result<(), PlayerError>;
    async fn current_telemetry(&self) -> Result<PlaybackTelemetry, PlayerError>;
}

/// Ranks multiple stream candidates by visual fidelity, reliability, and measured TTFB latency.
pub fn rank_stream_candidates(candidates: &[StreamCandidate]) -> Vec<StreamCandidate> {
    let mut ranked = candidates.to_vec();
    ranked.sort_by(|a, b| score_candidate(b).cmp(&score_candidate(a)));
    ranked
}

fn score_candidate(c: &StreamCandidate) -> i64 {
    let mut score: i64 = 0;

    // 1. Source locality / stability preference
    score += match c.source_kind {
        SourceKind::Local => 300,
        SourceKind::Smb => 260,
        SourceKind::Jellyfin | SourceKind::Emby => 240,
        SourceKind::WebDav | SourceKind::Alist => 200,
        SourceKind::StremioAddon => 150,
    };

    // 2. Resolution & Dynamic Range
    if c.specs.is_4k() {
        score += 400;
    } else if c.specs.height.is_some_and(|h| h >= 1080)
        || c.specs.resolution.as_deref() == Some("1080p")
    {
        score += 250;
    } else if c.specs.height.is_some_and(|h| h >= 720) {
        score += 120;
    }

    if c.specs.dynamic_range.contains(&DynamicRange::DolbyVision) {
        score += 120;
    } else if c.specs.dynamic_range.contains(&DynamicRange::Hdr10Plus)
        || c.specs.dynamic_range.contains(&DynamicRange::Hdr10)
    {
        score += 90;
    }

    // 3. Bitrate & surround audio
    if let Some(kbps) = c.specs.bitrate_kbps {
        score += (kbps.min(60_000) / 250) as i64;
    }
    if c.specs.audio_channels.is_some_and(|ch| ch >= 6) {
        score += 40;
    }

    // 4. Penalize high measured TTFB latency
    if let Some(ttfb) = c.measured_ttfb_ms {
        score -= (ttfb.min(5000) / 10) as i64;
    }

    score
}

/// Measures TTFB latency for remote HTTP stream candidates using lightweight HEAD/Range probes.
pub async fn probe_candidate_ttfb_ms(candidate: &StreamCandidate, timeout: Duration) -> Option<u32> {
    if !candidate.url.starts_with("http://") && !candidate.url.starts_with("https://") {
        return Some(1);
    }
    let client = Client::builder().timeout(timeout).build().ok()?;
    let mut req = client.get(&candidate.url).header("Range", "bytes=0-0");
    for (k, v) in &candidate.headers {
        req = req.header(k, v);
    }
    let start = Instant::now();
    let resp = req.send().await.ok()?;
    if resp.status().is_success() || resp.status().as_u16() == 206 {
        Some(start.elapsed().as_millis().min(u32::MAX as u128) as u32)
    } else {
        None
    }
}

/// Coordinates automatic failover to the next highest-ranked candidate while preserving millisecond progress.
#[derive(Debug, Clone)]
pub struct FailoverSession {
    ranked: Vec<StreamCandidate>,
    active_index: usize,
}

impl FailoverSession {
    pub fn new(candidates: Vec<StreamCandidate>) -> Self {
        Self {
            ranked: rank_stream_candidates(&candidates),
            active_index: 0,
        }
    }

    pub fn active(&self) -> Option<&StreamCandidate> {
        self.ranked.get(self.active_index)
    }

    /// Advances to the next backup candidate and constructs a seamless resume PlayRequest.
    pub fn failover_to_next(
        &mut self,
        media_id: &str,
        resume_position_ms: u64,
        enhancement: EnhancementConfig,
    ) -> Option<PlayRequest> {
        let next_idx = self.active_index + 1;
        if next_idx >= self.ranked.len() {
            return None;
        }
        self.active_index = next_idx;
        let candidate = self.ranked[next_idx].clone();
        Some(PlayRequest {
            media_id: media_id.to_string(),
            candidate,
            start_position_ms: resume_position_ms,
            enhancement,
        })
    }
}

/// Returns the target skip-to timestamp (in seconds) if current playback enters an intro/outro segment.
pub fn check_auto_skip(position_sec: f64, segments: &[SkipSegment], policy: &AutomationPolicy) -> Option<f64> {
    if !policy.auto_skip_intro_outro {
        return None;
    }
    segments
        .iter()
        .find(|s| position_sec >= s.start_sec && position_sec < (s.end_sec - 0.5))
        .map(|s| s.end_sec)
}

/// Decides whether to preload next episode metadata/stream cleanly respecting cellular limits.
pub fn should_preload_next_episode(
    remaining_sec: f64,
    profile: &HardwareProfile,
    policy: &AutomationPolicy,
) -> bool {
    if !policy.preload_next_episode || remaining_sec > 90.0 || remaining_sec < 0.0 {
        return false;
    }
    if policy.limit_preload_on_cellular && profile.network_kind == NetworkKind::Cellular {
        return false;
    }
    compute_capabilities(profile).allow_next_episode_preload
}

/// Manifest & SHA256 integrity verifier for the optional Windows VapourSynth + vs-mlrt RIFE module pack.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnhancerPackManifest {
    pub version: String,
    pub download_url: String,
    pub expected_sha256: String,
    pub compressed_size_bytes: u64,
    pub min_vram_mb: u64,
}

pub fn verify_pack_sha256(file_path: impl AsRef<Path>, expected_hex: &str) -> Result<bool, PlayerError> {
    let bytes = std::fs::read(file_path)?;
    let actual = hex::encode(Sha256::digest(&bytes));
    Ok(actual.eq_ignore_ascii_case(expected_hex.trim()))
}
