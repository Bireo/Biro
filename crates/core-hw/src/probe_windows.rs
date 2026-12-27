//! Real Windows DXGI 1.6 + SystemMemory + Power hardware probe.
//! Handles hybrid laptops (e.g., iGPU wired to display + discrete RTX for compute),
//! extracts DXGI `AdapterLuid` + enumeration index for multi-GPU affinity, and
//! ignores software/virtual display drivers cleanly.

use core_domain::{GpuVendor, HardwareProfile, NetworkKind, PlatformOs, ThermalState};
use serde::{Deserialize, Serialize};
#[cfg(target_os = "windows")]
use windows::core::Interface;
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6, DXGI_ADAPTER_FLAG_SOFTWARE,
};
#[cfg(target_os = "windows")]
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
#[cfg(target_os = "windows")]
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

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

#[cfg(test)]
mod tests {
    use super::*;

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
