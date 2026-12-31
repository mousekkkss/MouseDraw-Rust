//! Local, read-only hints. Probe RAM from the existing paint loop and query
//! active display paths on one independent worker. There is no
//! portable Win32 thermal-severity signal here; keep that metric unknown.

use std::{
    mem,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    sync::mpsc::{SyncSender, sync_channel},
    thread,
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
    Graphics::Gdi::{GetMonitorInfoW, MONITORINFOEXW},
    System::{
        Memory::{
            CreateMemoryResourceNotification, LowMemoryResourceNotification,
            QueryMemoryResourceNotification,
        },
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
};
use winit::{monitor::MonitorHandle, platform::windows::MonitorHandleExtWindows};
use crate::cadence::Latest;

pub fn power_saver() -> Option<Event> {
    let mut status = mem::MaybeUninit::<SYSTEM_POWER_STATUS>::uninit();
    // SAFETY: the OS writes a complete structure on success. Preserve
    // the previous hint on error or an unknown future value.
    let status = unsafe {
        if GetSystemPowerStatus(status.as_mut_ptr()) == 0 {
            return None;
        }
        status.assume_init()
    };
    energy_hint(status.SystemStatusFlag, status.ACLineStatus, status.BatteryFlag,
        status.BatteryLifePercent).map(Event::PowerSaver)
}

// Yield speculative work on a low, discharging battery, even when the
// user has disabled OS saver. Never infer a battery from unknown flags.
fn energy_hint(saver: u8, ac: u8, flags: u8, percent: u8) -> Option<bool> {
    let discharging = ac == 0 && flags & (128 | 8) == 0;
    let low = discharging && (percent <= 15 || flags & 4 != 0);
    (saver <= 1).then_some(saver == 1 || low)
}

#[test]
fn background_energy_hint_preserves_unknown_and_charging_states() {
    assert_eq!(energy_hint(1, 1, 8, 91), Some(true));
    assert_eq!(energy_hint(0, 0, 2, 15), Some(true));
    assert_eq!(energy_hint(0, 0, 2, 16), Some(false));
    assert_eq!(energy_hint(0, 0, 4, 255), Some(true));
    for (ac, flags, percent) in [(1, 4, 3), (0, 128, 0), (0, 255, 0),
                                (255, 2, 3), (0, 8, 10), (0, 2, 255)] {
        assert_eq!(energy_hint(0, ac, flags, percent), Some(false));
    }
    assert_eq!(energy_hint(255, 0, 2, 5), None);
}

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

type Query = (u64, MonitorHandle);

pub struct RateProbe {
    sender: Option<SyncSender<Query>>,
    latest: Latest<MonitorHandle>,
}

impl RateProbe {
    pub fn new(report: impl Fn(u64, Option<u32>) -> bool + Send + 'static) -> Self {
        let (sender, receiver) = sync_channel::<Query>(1);
        // A failed worker start leaves the studio's safe default intact.
        // Dropping the only sender ends the worker without a UI thread join.
        let started = thread::Builder::new()
            .name("display-rate".into())
            .spawn(move || {
                while let Ok((id, monitor)) = receiver.recv() {
                    if !report(id, refresh_millihertz(&monitor)) {
                        break;
                    }
                }
            })
            .is_ok();
        Self {
            sender: started.then_some(sender),
            latest: Latest::default(),
        }
    }

    pub fn invalidate(&mut self) {
        self.latest.invalidate();
    }

    pub fn busy(&self) -> bool {
        self.latest.busy()
    }

    pub fn request(&mut self, monitor: MonitorHandle) {
        if self.sender.is_none() {
            return;
        }
        let next = self.latest.request(monitor);
        self.dispatch(next);
    }

    pub fn complete(&mut self, id: u64) -> bool {
        let (current, next) = self.latest.complete(id);
        self.dispatch(next);
        current
    }

    fn dispatch(&mut self, next: Option<Query>) {
        if let Some(query) = next
            && let Some(sender) = &self.sender
            && sender.try_send(query).is_err()
        {
            // At most one job can be in the channel. A failed send means
            // that the worker has stopped. Never wait on the window thread.
            self.sender = None;
        }
    }
}

/// Winit on Windows reports an integer Hz from DEVMODE. Match this monitor's
/// GDI name to an active display source for rational rates such as 60000/1001.
/// Mirrored outputs follow the path-priority order supplied by Windows.
fn refresh_millihertz(monitor: &MonitorHandle) -> Option<u32> {
    // A delayed task can see a disconnected monitor. In winit 0.30 the
    // Windows implementation of MonitorHandle::name unwraps that failure.
    // SAFETY: plain integer/UTF-16 record. GetMonitorInfoW checks HMONITOR
    // validity and writes at most the declared MONITORINFOEXW size.
    let mut info: MONITORINFOEXW = unsafe { mem::zeroed() };
    info.monitorInfo.cbSize = mem::size_of_val(&info) as u32;
    if unsafe { GetMonitorInfoW(monitor.hmonitor() as _, (&raw mut info).cast()) } == 0 {
        return None;
    }
    let name = info.szDevice.split(|&c| c == 0).next()?;
    active_rate(name).or_else(|| monitor.refresh_rate_millihertz().filter(|&v| v > 1000))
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
