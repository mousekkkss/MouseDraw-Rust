//! Local, read-only hints. Probe RAM from the existing paint loop and query
//! active display paths only on monitor/configuration changes. There is no
//! portable Win32 thermal-severity signal here; keep that metric unknown.

use std::{
    mem,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};

use mousedraw_studio::Event;
use windows_sys::Win32::{
    Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_RATIONAL, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
        QueryDisplayConfig,
    },
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
    System::{
        Memory::{
            CreateMemoryResourceNotification, LowMemoryResourceNotification,
            QueryMemoryResourceNotification,
        },
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
};
use winit::monitor::MonitorHandle;

pub struct MemoryProbe {
    notification: Option<OwnedHandle>,
    low: bool,
}

impl MemoryProbe {
    pub fn new() -> Self {
        // SAFETY: a successful call transfers ownership of an event handle.
        let raw = unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification) };
        Self {
            notification: if raw.is_null() {
                None
            } else {
                // SAFETY: the unique handle is closed once by OwnedHandle.
                Some(unsafe { OwnedHandle::from_raw_handle(raw) })
            },
            low: false,
        }
    }

    pub fn poll(&mut self) -> Option<Event> {
        let signaled = self.notification.as_ref().is_some_and(|handle| {
            let mut state = 0;
            // SAFETY: the handle is live, the output local is writable. This
            // is a nonblocking query; the drawing thread never waits here.
            let ok = unsafe { QueryMemoryResourceNotification(handle.as_raw_handle(), &mut state) };
            ok != 0 && state != 0
        });
        // SAFETY: MEMORYSTATUSEX consists of integer values. Set the required
        // size before passing the whole output record to Windows.
        let mut info: MEMORYSTATUSEX = unsafe { mem::zeroed() };
        info.dwLength = mem::size_of_val(&info) as u32;
        if unsafe { GlobalMemoryStatusEx(&mut info) } == 0 {
            return None;
        }
        self.budget(&info, signaled)
    }

    fn budget(&mut self, info: &MEMORYSTATUSEX, signaled: bool) -> Option<Event> {
        let mib = |bytes: u64| (bytes >> 20).min(u64::from(u32::MAX)) as u32;
        let total_mib = mib(info.ullTotalPhys);
        if total_mib == 0 || info.ullAvailPhys > info.ullTotalPhys {
            return None;
        }
        let available_mib = mib(info.ullAvailPhys);
        // Hysteresis avoids repeatedly purging caches as the load crosses
        // 90% while the first cache eviction is still taking effect.
        self.low = signaled
            || info.dwMemoryLoad >= 90
            || available_mib < 512
            || (self.low && (info.dwMemoryLoad >= 87 || available_mib < 640));
        Some(Event::MemoryBudget {
            available_mib,
            total_mib,
            low: self.low,
        })
    }
}

/// Winit on Windows reports an integer Hz from DEVMODE. Match this monitor's
/// GDI name to an active display source for rational rates such as 60000/1001.
/// Mirrored outputs follow the path-priority order supplied by Windows.
pub fn refresh_millihertz(monitor: &MonitorHandle) -> Option<u32> {
    monitor
        .name()
        .and_then(|name| active_rate(&name.encode_utf16().collect::<Vec<_>>()))
        .or_else(|| monitor.refresh_rate_millihertz().filter(|&v| v > 1000))
}

fn active_rate(name: &[u16]) -> Option<u32> {
    if name.is_empty() {
        return None;
    }
    let flags = QDC_ONLY_ACTIVE_PATHS;
    // A hot-plug can change the array sizes between the two calls. Retry
    // once; use the normal monitor API on an RDP session or a second race.
    for _ in 0..2 {
        let (mut n, mut m) = (0, 0);
        // SAFETY: writable disjoint counters, no display state is modified.
        if unsafe { GetDisplayConfigBufferSizes(flags, &mut n, &mut m) } != ERROR_SUCCESS
            || !(1..=256).contains(&n)
            || !(1..=1024).contains(&m)
        {
            return None;
        }
        // SAFETY: the Win32 display records contain only integers and unions
        // of plain data. Both output arrays are bounded to the sizes above.
        let mut paths = vec![unsafe { mem::zeroed::<DISPLAYCONFIG_PATH_INFO>() }; n as usize];
        let mut modes = vec![unsafe { mem::zeroed::<DISPLAYCONFIG_MODE_INFO>() }; m as usize];
        // SAFETY: lengths match both allocated buffers. No topology output
        // is allowed for QDC_ONLY_ACTIVE_PATHS.
        match unsafe {
            QueryDisplayConfig(
                flags,
                &mut n,
                paths.as_mut_ptr(),
                &mut m,
                modes.as_mut_ptr(),
                ptr::null_mut(),
            )
        } {
            ERROR_INSUFFICIENT_BUFFER => continue,
            ERROR_SUCCESS => {}
            _ => return None,
        }
        for path in paths.get(..n as usize)? {
            // SAFETY: plain zeroed record. The header describes the entire
            // backing allocation; only request this active source's GDI name.
            let mut source: DISPLAYCONFIG_SOURCE_DEVICE_NAME = unsafe { mem::zeroed() };
            source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size = mem::size_of_val(&source) as u32;
            source.header.adapterId = path.sourceInfo.adapterId;
            source.header.id = path.sourceInfo.id;
            // SAFETY: the C-layout packet begins with its fixed-size header.
            if unsafe { DisplayConfigGetDeviceInfo((&raw mut source).cast()) } == 0
                && same_monitor(name, &source.viewGdiDeviceName)
                && let Some(rate) = millihertz(path.targetInfo.refreshRate)
            {
                return Some(rate);
            }
        }
        break;
    }
    None
}

fn same_monitor(name: &[u16], device: &[u16]) -> bool {
    !name.is_empty() && device.split(|&ch| ch == 0).next() == Some(name)
}

fn millihertz(rate: DISPLAYCONFIG_RATIONAL) -> Option<u32> {
    let den = u64::from(rate.Denominator);
    let value = (u64::from(rate.Numerator) * 1000 + den / 2).checked_div(den)?;
    u32::try_from(value).ok().filter(|&v| v > 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_refresh_is_rounded_once_without_overflow() {
        let rate = |n, d| {
            millihertz(DISPLAYCONFIG_RATIONAL {
                Numerator: n,
                Denominator: d,
            })
        };
        assert_eq!(rate(60_000, 1001), Some(59_940));
        assert_eq!(rate(120_000, 1001), Some(119_880));
        assert_eq!(rate(144, 1), Some(144_000));
        assert_eq!(rate(0, 0), None);
        assert_eq!(rate(0, 1), None);
        assert_eq!(rate(u32::MAX, 1), None);
    }

    #[test]
    fn display_source_requires_a_complete_match_and_ignores_padding() {
        let first = [65, 49];
        assert!(same_monitor(&first, &[65, 49, 0, 99]));
        assert!(!same_monitor(&first, &[65, 49, 48, 0]));
        assert!(!same_monitor(&first, &[65, 50, 0]));
        assert!(!same_monitor(&[], &[0]));
    }

    #[test]
    fn ram_uses_physical_mib_and_recovery_has_hysteresis() {
        let mut probe = MemoryProbe {
            notification: None,
            low: false,
        };
        // SAFETY: synthetic plain-data snapshot; no host memory query.
        let mut info: MEMORYSTATUSEX = unsafe { mem::zeroed() };
        assert!(probe.budget(&info, false).is_none());
        info.ullTotalPhys = 16 << 30;
        info.ullAvailPhys = 1600 << 20;
        info.dwMemoryLoad = 90;
        assert!(matches!(
            probe.budget(&info, false),
            Some(Event::MemoryBudget {
                available_mib: 1600,
                total_mib: 16384,
                low: true,
            })
        ));
        info.dwMemoryLoad = 89;
        assert!(matches!(
            probe.budget(&info, false),
            Some(Event::MemoryBudget { low: true, .. })
        ));
        info.dwMemoryLoad = 82;
        assert!(matches!(
            probe.budget(&info, false),
            Some(Event::MemoryBudget { low: false, .. })
        ));
        assert!(matches!(
            probe.budget(&info, true),
            Some(Event::MemoryBudget { low: true, .. })
        ));
    }

    #[test]
    fn low_absolute_headroom_and_invalid_snapshots() {
        let mut probe = MemoryProbe {
            notification: None,
            low: false,
        };
        // SAFETY: all fields are integer data.
        let mut info: MEMORYSTATUSEX = unsafe { mem::zeroed() };
        info.ullTotalPhys = 2 << 30;
        info.ullAvailPhys = 511 << 20;
        info.dwMemoryLoad = 75;
        assert!(matches!(
            probe.budget(&info, false),
            Some(Event::MemoryBudget { low: true, .. })
        ));
        info.ullAvailPhys = 3 << 30;
        assert!(probe.budget(&info, false).is_none());
    }
}
