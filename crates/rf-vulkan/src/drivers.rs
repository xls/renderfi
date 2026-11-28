//! Do not load Vulkan drivers for GPUs that are not in the machine.
//!
//! The Vulkan loader loads every installed driver when an instance is
//! made, to ask each for its GPUs. A driver for hardware that is not there
//! finds nothing, but loading it can take long: the NVIDIA driver takes
//! about 150 ms on a machine that has only an AMD GPU, which is most of
//! the start of an app.
//!
//! So before the first instance, on Linux on x86, this looks at the PCI
//! bus (`/sys/bus/pci/devices/*/vendor`) and tells the loader to leave out
//! the drivers of GPU makers with no device on it. The loader's own
//! setting does that: the environment variable
//! `VK_LOADER_DRIVERS_DISABLE`, a list of patterns for the names of the
//! driver manifests (loader 1.3.234 and newer; older loaders do not read
//! it and load everything, as before).
//!
//! It never changes which GPU is used:
//! - only drivers for hardware that is not there are left out, so the
//!   list of GPUs the loader gives is the same;
//! - only the three makers whose GPUs are always PCI devices on x86
//!   (NVIDIA, AMD, Intel) are looked at; every other driver (software
//!   renderers, virtual GPUs, layered drivers) is loaded as before;
//! - any PCI device of a maker counts, not only display devices;
//! - if the bus cannot be read, nothing is left out;
//! - if the user set any of the loader's driver settings
//!   (`VK_LOADER_DRIVERS_SELECT`, `VK_LOADER_DRIVERS_DISABLE`,
//!   `VK_DRIVER_FILES`, `VK_ICD_FILENAMES`, `VK_ADD_DRIVER_FILES`), or
//!   `RF_VULKAN_ALL_DRIVERS=1`, nothing is done.
//!
//! Other systems: on Windows the loader takes its drivers from the
//! registry entries of the display adapters that are present, and on
//! Apple systems there is one driver, so there is nothing to leave out.

/// (pattern for the driver manifests' file names, PCI vendor id)
#[cfg(all(target_os = "linux", any(target_arch = "x86", target_arch = "x86_64")))]
const MAKERS: &[(&str, u16)] = &[("*nvidia*", 0x10de), ("*radeon*", 0x1002), ("*amd_icd*", 0x1002), ("*intel*", 0x8086)];

/// The patterns of the drivers to leave out, given the vendor ids on the
/// PCI bus (empty: unknown, leave nothing out).
#[cfg(all(target_os = "linux", any(target_arch = "x86", target_arch = "x86_64")))]
fn absent(vendors: &[u16]) -> Vec<&'static str> {
    if vendors.is_empty() {
        return Vec::new();
    }
    MAKERS.iter().filter(|(_, id)| !vendors.contains(id)).map(|(pattern, _)| *pattern).collect()
}

/// The vendor ids of the devices on the PCI bus (empty when it cannot be read).
#[cfg(all(target_os = "linux", any(target_arch = "x86", target_arch = "x86_64")))]
fn pci_vendors() -> Vec<u16> {
    let Ok(dir) = std::fs::read_dir("/sys/bus/pci/devices") else { return Vec::new() };
    let mut out = Vec::new();
    for entry in dir.flatten() {
        // "0x10de\n"
        let Ok(text) = std::fs::read_to_string(entry.path().join("vendor")) else { return Vec::new() };
        let Ok(id) = u16::from_str_radix(text.trim().trim_start_matches("0x"), 16) else { return Vec::new() };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Tell the loader to leave out the drivers of absent GPUs (see the
/// module's docs). Call it before the first use of the Vulkan library,
/// with no other thread starting Vulkan at the same time.
pub(crate) fn skip_absent() {
    #[cfg(all(target_os = "linux", any(target_arch = "x86", target_arch = "x86_64")))]
    {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            const SET_BY_USER: &[&str] = &["VK_LOADER_DRIVERS_SELECT", "VK_LOADER_DRIVERS_DISABLE", "VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES"];
            if rf_util::env::on("RF_VULKAN_ALL_DRIVERS") || SET_BY_USER.iter().any(|name| std::env::var_os(name).is_some()) {
                return;
            }
            let patterns = absent(&pci_vendors());
            if patterns.is_empty() {
                return;
            }
            // SAFETY: changing the environment is unsafe when another
            // thread reads or writes it at the same moment. This runs once
            // per process, at the first use of Vulkan (the start of an
            // app, before it makes threads that use the environment), and
            // the variable is one only the Vulkan loader reads, which is
            // not running yet (`Gpu::new` holds its lock).
            unsafe { std::env::set_var("VK_LOADER_DRIVERS_DISABLE", patterns.join(",")) };
        });
    }
}

#[cfg(all(test, target_os = "linux", any(target_arch = "x86", target_arch = "x86_64")))]
mod tests {
    use super::absent;

    #[test]
    fn only_drivers_of_absent_makers_are_left_out() {
        // an AMD GPU in an AMD machine: no NVIDIA, no Intel
        assert_eq!(absent(&[0x1022, 0x1002]), ["*nvidia*", "*intel*"]);
        // an Intel machine with an NVIDIA card
        assert_eq!(absent(&[0x8086, 0x10de]), ["*radeon*", "*amd_icd*"]);
        // all three
        assert!(absent(&[0x8086, 0x10de, 0x1002]).is_empty());
        // the bus could not be read: nothing is left out
        assert!(absent(&[]).is_empty());
    }
}
