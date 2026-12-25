//! Real Windows DXGI 1.6 + SystemMemory + Power hardware probe.
//! Handles hybrid laptops (e.g., iGPU wired to display + discrete RTX for compute)
//! and ignores software/virtual display drivers cleanly.

use core_domain::{GpuVendor, HardwareProfile, NetworkKind, PlatformOs, ThermalState};
use windows::core::Interface;
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

fn utf16_cstr_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn is_virtual_or_software_gpu(name: &str, vendor_id: u32, flags: u32) -> bool {
    if (flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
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

pub fn probe_windows_hardware() -> HardwareProfile {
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
        return profile;
    };

    let mut best_score: u64 = 0;
    let mut found_display = false;
    let mut idx: u32 = 0;

    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        idx += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };

        let name = utf16_cstr_to_string(&desc.Description);
        if is_virtual_or_software_gpu(&name, desc.VendorId, desc.Flags) {
            continue;
        }

        let vendor = GpuVendor::from_pci_vendor_id(desc.VendorId);
        let vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);
        let is_discrete = vram_mb >= 1024
            && !name.to_ascii_lowercase().contains("radeon(tm) graphics")
            && !name.to_ascii_lowercase().contains("uhd graphics")
            && !name.to_ascii_lowercase().contains("iris");

        // Score prefers discrete GPUs, NVIDIA RTX capabilities, and larger dedicated VRAM.
        let rtx_bonus = if detect_rtx_video_capable(vendor, &name) {
            10_000
        } else {
            0
        };
        let discrete_bonus = if is_discrete { 50_000 } else { 0 };
        let score = discrete_bonus + rtx_bonus + vram_mb + 1;

        if score > best_score {
            best_score = score;
            profile.gpu_name = name.clone();
            profile.gpu_vendor = vendor;
            profile.is_discrete_gpu = is_discrete;
            profile.vram_mb = vram_mb;
            profile.supports_rtx_video = detect_rtx_video_capable(vendor, &name);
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
                        found_display = true;
                    }
                }
            }
        }
    }

    profile
}
