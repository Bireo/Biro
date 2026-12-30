//! Real Windows DXGI 1.6 + SystemMemory + Power hardware probe.
//! Handles hybrid laptops (e.g., iGPU wired to display + discrete RTX for compute),
//! extracts DXGI `AdapterLuid` + enumeration index for multi-GPU affinity, and
//! ignores software/virtual display drivers cleanly.

use crate::{compute_max_hw_tier, CodecTierSupport, HardwareDecodeMatrix};
use core_domain::{GpuVendor, HardwareProfile, NetworkKind, PlatformOs, ThermalState};
use serde::{Deserialize, Serialize};
#[cfg(target_os = "windows")]
use windows::core::{GUID, Interface};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::HMODULE;
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11VideoDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_VIDEO_DECODER_CONFIG, D3D11_VIDEO_DECODER_DESC,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput6,
    DXGI_ADAPTER_FLAG_SOFTWARE,
};
#[cfg(target_os = "windows")]
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
#[cfg(target_os = "windows")]
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Standard Microsoft D3D11 / DXVA2 Video Decoder Profile GUIDs (from Windows SDK `d3d11.h`).
#[cfg(target_os = "windows")]
pub const D3D11_DECODER_PROFILE_H264_VLD_NOFGT: GUID =
    GUID::from_u128(0x1b81be68_a0c7_11d3_b984_00c04f2e73c5);
#[cfg(target_os = "windows")]
pub const D3D11_DECODER_PROFILE_HEVC_VLD_MAIN: GUID =
    GUID::from_u128(0x5b11d51b_2f4c_4452_bcc3_09f2a1160cc0);
#[cfg(target_os = "windows")]
pub const D3D11_DECODER_PROFILE_HEVC_VLD_MAIN10: GUID =
    GUID::from_u128(0x107af0e0_ef1a_4d19_aba8_67a163073d13);
#[cfg(target_os = "windows")]
pub const D3D11_DECODER_PROFILE_VP9_VLD_PROFILE0: GUID =
    GUID::from_u128(0x463707f8_a1d0_4585_876d_83aa6d60b89e);
#[cfg(target_os = "windows")]
pub const D3D11_DECODER_PROFILE_VP9_VLD_10BIT_PROFILE2: GUID =
    GUID::from_u128(0xa4c749ef_6ecf_48aa_8448_50a7a1165ff7);
#[cfg(target_os = "windows")]
pub const D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0: GUID =
    GUID::from_u128(0xb8be4ccb_cf53_46ba_8d59_d6b8a6da5d2a);
#[cfg(target_os = "windows")]
pub const D3D11_DECODER_PROFILE_AV1_VLD_PROFILE1: GUID =
    GUID::from_u128(0x6936ff0f_45b1_4163_9cc1_646ef6946108);

/// DXGI `DXGI_ADAPTER_FLAG_SOFTWARE` bitmask value (kept platform-independent for unit tests).
const DXGI_SOFTWARE_FLAG_BIT: u32 = 2;

/// Preferred Windows DXGI adapter identity & LUID affinity for multi-GPU / hybrid laptops.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DxgiAdapterAffinity {
    /// DXGI `IDXGIFactory1::EnumAdapters1` enumeration index of the preferred compute GPU.
    pub adapter_index: u32,
    /// Packed 64-bit DXGI `AdapterLuid`: `((HighPart as u32 as u64) << 32) | (LowPart as u64)`.
    pub adapter_luid: u64,
    /// Raw Win32 `LUID` parts `(HighPart, LowPart)` for direct D3D12 / CUDA / Vulkan matching.
    pub luid_parts: (i32, u32),
    /// Packed 64-bit `AdapterLuid` of the primary display adapter (differs on Muxless/Optimus laptops).
    pub display_adapter_luid: Option<u64>,
    pub gpu_name: String,
    pub gpu_vendor: GpuVendor,
    pub is_discrete_gpu: bool,
    pub vram_mb: u64,
}

#[allow(dead_code)]
impl DxgiAdapterAffinity {
    /// Returns `true` when the active display panel is wired to a different GPU than the
    /// preferred discrete compute GPU (typical Muxless / Optimus hybrid laptop).
    pub fn is_hybrid_muxless(&self) -> bool {
        self.display_adapter_luid
            .is_some_and(|disp| disp != self.adapter_luid)
    }
}

/// Packs Win32 `LUID { HighPart, LowPart }` into a canonical 64-bit identifier without sign distortion.
#[allow(dead_code)]
pub fn pack_luid(high_part: i32, low_part: u32) -> u64 {
    ((high_part as u32 as u64) << 32) | (low_part as u64)
}

/// Unpacks a canonical 64-bit LUID back into `(HighPart, LowPart)`.
#[allow(dead_code)]
pub fn unpack_luid(packed: u64) -> (i32, u32) {
    (((packed >> 32) as u32) as i32, (packed & 0xFFFF_FFFF) as u32)
}

#[cfg(target_os = "windows")]
fn utf16_cstr_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn is_virtual_or_software_gpu(name: &str, vendor_id: u32, flags: u32) -> bool {
    #[cfg(target_os = "windows")]
    let sw_flag = DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32;
    #[cfg(not(target_os = "windows"))]
    let sw_flag = DXGI_SOFTWARE_FLAG_BIT;

    if (flags & (sw_flag | DXGI_SOFTWARE_FLAG_BIT)) != 0 {
        return true;
    }
    if vendor_id == 0x1414 {
        // Microsoft Basic Render Driver
        return true;
    }
    let lower = name.to_ascii_lowercase();
    lower.contains("microsoft basic")
        || lower.contains("virtual")
        || lower.contains("parsec")
        || lower.contains("oray")
        || lower.contains("asklink")
        || lower.contains("gameviewer")
        || lower.contains("idd")
}

fn detect_rtx_video_capable(vendor: GpuVendor, gpu_name: &str) -> bool {
    if vendor != GpuVendor::Nvidia {
        return false;
    }
    let upper = gpu_name.to_ascii_uppercase();
    // RTX 20/30/40/50 series and RTX Workstation cards support RTX VSR; RTX 30+ also supports RTX Video HDR.
    upper.contains("RTX")
}

fn score_dxgi_adapter(
    name: &str,
    vendor_id: u32,
    flags: u32,
    vram_mb: u64,
) -> Option<(u64, GpuVendor, bool)> {
    if is_virtual_or_software_gpu(name, vendor_id, flags) {
        return None;
    }

    let vendor = GpuVendor::from_pci_vendor_id(vendor_id);
    let lower = name.to_ascii_lowercase();
    let is_discrete = vram_mb >= 1024
        && !lower.contains("radeon(tm) graphics")
        && !lower.contains("uhd graphics")
        && !lower.contains("iris");

    // Score prefers discrete GPUs, NVIDIA RTX capabilities, and larger dedicated VRAM.
    let rtx_bonus = if detect_rtx_video_capable(vendor, name) {
        10_000
    } else {
        0
    };
    let discrete_bonus = if is_discrete { 50_000 } else { 0 };
    let score = discrete_bonus + rtx_bonus + vram_mb + 1;

    Some((score, vendor, is_discrete))
}

#[cfg(target_os = "windows")]
fn probe_windows_snapshot() -> (HardwareProfile, Option<DxgiAdapterAffinity>) {
    let mut profile = HardwareProfile {
        os: PlatformOs::Windows,
        supports_d3d11: true,
        supports_vulkan: true,
        supports_metal: false,
        thermal_state: ThermalState::Nominal,
        network_kind: NetworkKind::Wifi,
        ..HardwareProfile::default()
    };

    // 1. System RAM
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
        profile.system_ram_mb = mem.ullTotalPhys / (1024 * 1024);
    }

    // 2. Power / Battery state
    let mut power = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut power) }.is_ok() {
        // ACLineStatus == 0 means running on battery.
        profile.on_battery = power.ACLineStatus == 0;
        if power.BatteryLifePercent <= 100 {
            profile.battery_percent = Some(power.BatteryLifePercent);
        }
    }

    // 3. DXGI physical GPU & display HDR/resolution enumeration
    let factory: Result<IDXGIFactory1, _> = unsafe { CreateDXGIFactory1() };
    let Ok(factory) = factory else {
        return (profile, None);
    };

    let mut best_score: u64 = 0;
    let mut preferred_affinity: Option<DxgiAdapterAffinity> = None;
    let mut display_adapter_luid: Option<u64> = None;
    let mut found_display = false;
    let mut idx: u32 = 0;

    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        let adapter_index = idx;
        idx += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };

        let name = utf16_cstr_to_string(&desc.Description);
        let vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);
        let Some((score, vendor, is_discrete)) =
            score_dxgi_adapter(&name, desc.VendorId, desc.Flags, vram_mb)
        else {
            continue;
        };

        let luid_parts = (desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart);
        let adapter_luid = pack_luid(luid_parts.0, luid_parts.1);

        if score > best_score {
            best_score = score;
            profile.gpu_name = name.clone();
            profile.gpu_vendor = vendor;
            profile.is_discrete_gpu = is_discrete;
            profile.vram_mb = vram_mb;
            profile.supports_rtx_video = detect_rtx_video_capable(vendor, &name);
            preferred_affinity = Some(DxgiAdapterAffinity {
                adapter_index,
                adapter_luid,
                luid_parts,
                display_adapter_luid: None,
                gpu_name: name.clone(),
                gpu_vendor: vendor,
                is_discrete_gpu: is_discrete,
                vram_mb,
            });
        }

        // Probe outputs across all physical adapters so hybrid laptops still detect the active panel.
        let mut out_idx: u32 = 0;
        while let Ok(output) = unsafe { adapter.EnumOutputs(out_idx) } {
            out_idx += 1;
            if let Ok(output6) = output.cast::<IDXGIOutput6>() {
                if let Ok(out_desc) = unsafe { output6.GetDesc1() } {
                    let rect = out_desc.DesktopCoordinates;
                    let width = (rect.right - rect.left).max(0) as u32;
                    let height = (rect.bottom - rect.top).max(0) as u32;
                    let is_hdr = out_desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;

                    if width >= 640 && height >= 480 && (!found_display || is_hdr) {
                        profile.display_width = width;
                        profile.display_height = height;
                        profile.display_hdr_enabled = is_hdr;
                        if out_desc.MaxLuminance > 0.0 {
                            profile.display_max_luminance_nits = out_desc.MaxLuminance;
                        }
                        display_adapter_luid = Some(adapter_luid);
                        found_display = true;
                    }
                }
            }
        }
    }

    if let Some(affinity) = preferred_affinity.as_mut() {
        affinity.display_adapter_luid = display_adapter_luid;
    }

    (profile, preferred_affinity)
}

#[cfg(target_os = "windows")]
pub fn probe_windows_hardware() -> HardwareProfile {
    probe_windows_snapshot().0
}

#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn probe_windows_hardware() -> HardwareProfile {
    HardwareProfile::default()
}

/// Probes the highest-priority physical DXGI GPU and returns its `AdapterLuid` + `adapter_index`
/// so multi-GPU / hybrid laptops can pin CUDA/TRT, DirectML, and D3D11 decode to the discrete GPU.
#[cfg(target_os = "windows")]
#[allow(dead_code)]
pub fn probe_preferred_dxgi_adapter() -> Option<DxgiAdapterAffinity> {
    probe_windows_snapshot().1
}

#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
pub fn probe_preferred_dxgi_adapter() -> Option<DxgiAdapterAffinity> {
    None
}

#[cfg(target_os = "windows")]
fn select_preferred_dxgi_adapter() -> Option<(IDXGIAdapter1, String)> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut best: Option<(u64, IDXGIAdapter1, String)> = None;
    let mut idx: u32 = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        idx += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let name = utf16_cstr_to_string(&desc.Description);
        let vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);
        let Some((score, _, _)) = score_dxgi_adapter(&name, desc.VendorId, desc.Flags, vram_mb)
        else {
            continue;
        };
        if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
            best = Some((score, adapter, name));
        }
    }
    best.map(|(_, adapter, name)| (adapter, name))
}

#[cfg(target_os = "windows")]
fn probe_profile_tiers(
    video_device: &ID3D11VideoDevice,
    profiles: &[GUID],
    guid: GUID,
    format: DXGI_FORMAT,
) -> CodecTierSupport {
    if !profiles.contains(&guid) {
        return CodecTierSupport::default();
    }
    let format_ok = unsafe { video_device.CheckVideoDecoderFormat(&guid, format) }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    if !format_ok {
        return CodecTierSupport::default();
    }

    let check_tier = |width: u32, height: u32, verify_create: bool| -> bool {
        let desc = D3D11_VIDEO_DECODER_DESC {
            Guid: guid,
            SampleWidth: width,
            SampleHeight: height,
            OutputFormat: format,
        };
        let Ok(cfg_count) = (unsafe { video_device.GetVideoDecoderConfigCount(&desc) }) else {
            return false;
        };
        if cfg_count == 0 {
            return false;
        }
        if !verify_create {
            return true;
        }
        // Create and immediately drop a probe decoder on 4K/8K tiers (trying up to 4 driver configs so
        // an encrypted/restricted config 0 on Intel/AMD drivers does not hide a working config 1).
        let max_try = cfg_count.min(4);
        for cfg_idx in 0..max_try {
            let mut config = D3D11_VIDEO_DECODER_CONFIG::default();
            if unsafe { video_device.GetVideoDecoderConfig(&desc, cfg_idx, &mut config) }.is_ok()
                && unsafe { video_device.CreateVideoDecoder(&desc, &config) }.is_ok()
            {
                return true;
            }
        }
        false
    };

    let p1080 = check_tier(1920, 1080, false);
    let p2k = p1080 && check_tier(2560, 1440, false);
    let p4k = p2k && check_tier(3840, 2160, true);
    let p8k = p4k && check_tier(7680, 4320, true);

    CodecTierSupport {
        p1080,
        p2k,
        p4k,
        p8k,
    }
}

/// Probes authentic D3D11VA hardware decode capabilities (1080P / 2K / 4K / 8K) directly on the
/// preferred physical DXGI adapter via `D3D11CreateDevice` -> `ID3D11VideoDevice`.
#[cfg(target_os = "windows")]
pub fn probe_windows_decode_matrix() -> HardwareDecodeMatrix {
    let fallback = |gpu_name: String| HardwareDecodeMatrix {
        probed: false,
        backend: "d3d11va".to_string(),
        gpu_name,
        max_hw_tier: "SW".to_string(),
        h264: CodecTierSupport::default(),
        hevc_8bit: CodecTierSupport::default(),
        hevc_10bit: CodecTierSupport::default(),
        vp9: CodecTierSupport::default(),
        av1: CodecTierSupport::default(),
    };

    let Some((adapter1, gpu_name)) = select_preferred_dxgi_adapter() else {
        return fallback(String::new());
    };
    let Ok(adapter) = adapter1.cast::<IDXGIAdapter>() else {
        return fallback(gpu_name);
    };

    let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    let create_flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    let created = unsafe {
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            create_flags,
            Some(&feature_levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    };
    if created.is_err() {
        let retry = unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        };
        if retry.is_err() {
            return fallback(gpu_name);
        }
    }

    let Some(device) = device else {
        return fallback(gpu_name);
    };
    let Ok(video_device) = device.cast::<ID3D11VideoDevice>() else {
        return fallback(gpu_name);
    };

    let profile_count = unsafe { video_device.GetVideoDecoderProfileCount() };
    let mut profiles = Vec::with_capacity(profile_count as usize);
    for i in 0..profile_count {
        if let Ok(guid) = unsafe { video_device.GetVideoDecoderProfile(i) } {
            profiles.push(guid);
        }
    }

    let h264 = probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_H264_VLD_NOFGT,
        DXGI_FORMAT_NV12,
    );
    let hevc_8bit = probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_HEVC_VLD_MAIN,
        DXGI_FORMAT_NV12,
    );
    let hevc_10bit = probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_HEVC_VLD_MAIN10,
        DXGI_FORMAT_P010,
    );
    let vp9 = probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_VP9_VLD_PROFILE0,
        DXGI_FORMAT_NV12,
    )
    .merge(probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_VP9_VLD_10BIT_PROFILE2,
        DXGI_FORMAT_P010,
    ));
    let av1 = probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0,
        DXGI_FORMAT_NV12,
    )
    .merge(probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0,
        DXGI_FORMAT_P010,
    ))
    .merge(probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_AV1_VLD_PROFILE1,
        DXGI_FORMAT_NV12,
    ))
    .merge(probe_profile_tiers(
        &video_device,
        &profiles,
        D3D11_DECODER_PROFILE_AV1_VLD_PROFILE1,
        DXGI_FORMAT_P010,
    ));

    let max_hw_tier = compute_max_hw_tier(h264, hevc_8bit, hevc_10bit, vp9, av1);

    HardwareDecodeMatrix {
        probed: true,
        backend: "d3d11va".to_string(),
        gpu_name,
        max_hw_tier,
        h264,
        hevc_8bit,
        hevc_10bit,
        vp9,
        av1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn decoder_profile_guids_match_windows_sdk_d3d11_h() {
        assert_eq!(
            D3D11_DECODER_PROFILE_H264_VLD_NOFGT,
            GUID::from_values(0x1b81be68, 0xa0c7, 0x11d3, [0xb9, 0x84, 0x00, 0xc0, 0x4f, 0x2e, 0x73, 0xc5])
        );
        assert_eq!(
            D3D11_DECODER_PROFILE_HEVC_VLD_MAIN,
            GUID::from_values(0x5b11d51b, 0x2f4c, 0x4452, [0xbc, 0xc3, 0x09, 0xf2, 0xa1, 0x16, 0x0c, 0xc0])
        );
        assert_eq!(
            D3D11_DECODER_PROFILE_HEVC_VLD_MAIN10,
            GUID::from_values(0x107af0e0, 0xef1a, 0x4d19, [0xab, 0xa8, 0x67, 0xa1, 0x63, 0x07, 0x3d, 0x13])
        );
        assert_eq!(
            D3D11_DECODER_PROFILE_VP9_VLD_PROFILE0,
            GUID::from_values(0x463707f8, 0xa1d0, 0x4585, [0x87, 0x6d, 0x83, 0xaa, 0x6d, 0x60, 0xb8, 0x9e])
        );
        assert_eq!(
            D3D11_DECODER_PROFILE_VP9_VLD_10BIT_PROFILE2,
            GUID::from_values(0xa4c749ef, 0x6ecf, 0x48aa, [0x84, 0x48, 0x50, 0xa7, 0xa1, 0x16, 0x5f, 0xf7])
        );
        assert_eq!(
            D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0,
            GUID::from_values(0xb8be4ccb, 0xcf53, 0x46ba, [0x8d, 0x59, 0xd6, 0xb8, 0xa6, 0xda, 0x5d, 0x2a])
        );
        assert_eq!(
            D3D11_DECODER_PROFILE_AV1_VLD_PROFILE1,
            GUID::from_values(0x6936ff0f, 0x45b1, 0x4163, [0x9c, 0xc1, 0x64, 0x6e, 0xf6, 0x94, 0x61, 0x08])
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn live_windows_d3d11_decode_matrix_probe_runs_cleanly() {
        let matrix = crate::probe_hardware_decode_matrix();
        eprintln!("[probe_windows] live D3D11VA matrix: {matrix:?}");
        assert_eq!(matrix.backend, "d3d11va");
        assert!(matches!(
            matrix.max_hw_tier.as_str(),
            "8K" | "4K" | "2K" | "1080P" | "SW"
        ));
        if matrix.probed {
            assert!(!matrix.gpu_name.is_empty());
        }
    }

    #[test]
    fn luid_pack_unpack_roundtrip_handles_signed_high_part() {
        for (hi, lo) in [
            (0i32, 0u32),
            (0, 0x0001_4A2B),
            (42, 0xDEAD_BEEF),
            (-1, 0xFFFF_FFFF),
            (i32::MIN, 1),
            (i32::MAX, u32::MAX),
        ] {
            let packed = pack_luid(hi, lo);
            assert_eq!(unpack_luid(packed), (hi, lo));
        }
    }

    #[test]
    fn adapter_scoring_prefers_discrete_rtx_over_igpu_and_skips_virtual() {
        assert!(score_dxgi_adapter("Microsoft Basic Render Driver", 0x1414, 0, 0).is_none());
        assert!(score_dxgi_adapter("Parsec Virtual Display Adapter", 0x1234, 0, 4096).is_none());
        assert!(score_dxgi_adapter("Software Adapter", 0x10DE, DXGI_SOFTWARE_FLAG_BIT, 8192).is_none());

        let (igpu_score, igpu_vendor, igpu_discrete) =
            score_dxgi_adapter("AMD Radeon(TM) Graphics", 0x1002, 0, 2048).unwrap();
        assert_eq!(igpu_vendor, GpuVendor::Amd);
        assert!(!igpu_discrete);

        let (rtx_score, rtx_vendor, rtx_discrete) =
            score_dxgi_adapter("NVIDIA GeForce RTX 3060 Laptop GPU", 0x10DE, 0, 6144).unwrap();
        assert_eq!(rtx_vendor, GpuVendor::Nvidia);
        assert!(rtx_discrete);
        assert!(rtx_score > igpu_score);
    }

    #[test]
    fn hybrid_muxless_flag_detects_cross_adapter_display() {
        let luid_dgpu = pack_luid(0, 0x10A0);
        let luid_igpu = pack_luid(0, 0x20B0);
        let hybrid = DxgiAdapterAffinity {
            adapter_index: 1,
            adapter_luid: luid_dgpu,
            luid_parts: unpack_luid(luid_dgpu),
            display_adapter_luid: Some(luid_igpu),
            gpu_name: "NVIDIA GeForce RTX 4070 Laptop GPU".into(),
            gpu_vendor: GpuVendor::Nvidia,
            is_discrete_gpu: true,
            vram_mb: 8192,
        };
        assert!(hybrid.is_hybrid_muxless());

        let direct = DxgiAdapterAffinity {
            display_adapter_luid: Some(luid_dgpu),
            ..hybrid
        };
        assert!(!direct.is_hybrid_muxless());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn probe_preferred_dxgi_adapter_matches_probe_windows_hardware() {
        let (profile, affinity) = probe_windows_snapshot();
        if let Some(aff) = affinity {
            assert_eq!(aff.gpu_name, profile.gpu_name);
            assert_eq!(aff.gpu_vendor, profile.gpu_vendor);
            assert_eq!(aff.is_discrete_gpu, profile.is_discrete_gpu);
            assert_eq!(aff.vram_mb, profile.vram_mb);
            assert_eq!(pack_luid(aff.luid_parts.0, aff.luid_parts.1), aff.adapter_luid);
            // Sanity check public entrypoint succeeds identically
            let pub_aff = probe_preferred_dxgi_adapter().expect("expected DXGI adapter on Windows");
            assert_eq!(pub_aff.adapter_luid, aff.adapter_luid);
            assert_eq!(pub_aff.adapter_index, aff.adapter_index);
        }
    }
}
