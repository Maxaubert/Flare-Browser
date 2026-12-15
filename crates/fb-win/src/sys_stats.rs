//! A read-only look at the PC for the new tab's System widget (look N3): processor load, memory, the drive Windows is
//! on, the battery and the time since start. Nothing here writes, opens a process or reads a name: five numbers.

/// What one look gives. Every field is a plain number; `None` is "this PC does not say".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Processor busy share since the last look, 0 to 100 (`None` on the first look).
    pub cpu: Option<f64>,
    /// Memory in use, in bytes, and all of it.
    pub mem_used: u64,
    pub mem_total: u64,
    /// The system drive: free and all, in bytes.
    pub disk_free: u64,
    pub disk_total: u64,
    /// Battery charge 0 to 100 (`None`: no battery), and whether the PC is on mains power.
    pub battery: Option<u8>,
    pub plugged: bool,
    /// Seconds since Windows started.
    pub uptime: u64,
}

/// Keeps the last processor times so each look can give a share.
#[derive(Debug, Default)]
pub struct Sampler {
    last: Option<(u64, u64, u64)>,
}

/// The processor share between two readings (idle, kernel including idle, user), 0 to 100.
pub fn cpu_share(prev: (u64, u64, u64), now: (u64, u64, u64)) -> Option<f64> {
    let idle = now.0.checked_sub(prev.0)?;
    let kernel = now.1.checked_sub(prev.1)?;
    let user = now.2.checked_sub(prev.2)?;
    let total = kernel.checked_add(user)?;
    if total == 0 {
        return None;
    }
    Some((total.saturating_sub(idle) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

impl Sampler {
    #[cfg(windows)]
    pub fn look(&mut self) -> Stats {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        use windows_sys::Win32::System::SystemInformation::{
            GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
        };
        use windows_sys::Win32::System::Threading::GetSystemTimes;

        let mut s = Stats::default();
        let ft = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        // SAFETY: three out parameters the call fills in.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0 {
            let now = (ft(idle), ft(kernel), ft(user));
            if let Some(prev) = self.last {
                s.cpu = cpu_share(prev, now);
            }
            self.last = Some(now);
        }
        let mut m = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            dwMemoryLoad: 0,
            ullTotalPhys: 0,
            ullAvailPhys: 0,
            ullTotalPageFile: 0,
            ullAvailPageFile: 0,
            ullTotalVirtual: 0,
            ullAvailVirtual: 0,
            ullAvailExtendedVirtual: 0,
        };
        // SAFETY: a plain struct with its size set, filled in by the call.
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            s.mem_total = m.ullTotalPhys;
            s.mem_used = m.ullTotalPhys.saturating_sub(m.ullAvailPhys);
        }
        let (mut free, mut total, mut free_all) = (0u64, 0u64, 0u64);
        let root: Vec<u16> = "C:\\\0".encode_utf16().collect();
        // SAFETY: a NUL ended path and three out numbers.
        if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, &mut free_all) } != 0
        {
            s.disk_free = free;
            s.disk_total = total;
        }
        let mut p = SYSTEM_POWER_STATUS {
            ACLineStatus: 0,
            BatteryFlag: 0,
            BatteryLifePercent: 0,
            SystemStatusFlag: 0,
            BatteryLifeTime: 0,
            BatteryFullLifeTime: 0,
        };
        // SAFETY: a plain struct the call fills in.
        if unsafe { GetSystemPowerStatus(&mut p) } != 0 {
            s.plugged = p.ACLineStatus == 1;
            // 128: no battery; 255: unknown
            if p.BatteryFlag != 128 && p.BatteryFlag != 255 && p.BatteryLifePercent <= 100 {
                s.battery = Some(p.BatteryLifePercent);
            }
        }
        // SAFETY: no arguments.
        s.uptime = unsafe { GetTickCount64() } / 1000;
        s
    }

    #[cfg(not(windows))]
    pub fn look(&mut self) -> Stats {
        Stats::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_share_is_the_busy_part_of_the_time_between_two_looks() {
        // 100 ticks of kernel (60 of them idle) and 100 of user: 140 busy of 200
        let s = cpu_share((0, 0, 0), (60, 100, 100)).unwrap();
        assert!((s - 70.0).abs() < 1e-9);
        assert_eq!(cpu_share((5, 5, 5), (5, 5, 5)), None);
        assert_eq!(cpu_share((9, 9, 9), (1, 1, 1)), None);
        assert_eq!(cpu_share((0, 0, 0), (0, 10, 0)).unwrap(), 100.0);
    }

    #[cfg(windows)]
    #[test]
    fn a_real_look_gives_memory_a_drive_and_an_uptime() {
        let mut s = Sampler::default();
        let a = s.look();
        assert!(a.cpu.is_none());
        assert!(a.mem_total > 0 && a.mem_used <= a.mem_total);
        assert!(a.disk_total > 0 && a.disk_free <= a.disk_total);
        assert!(a.uptime > 0);
        std::thread::sleep(std::time::Duration::from_millis(80));
        let b = s.look();
        assert!(b.cpu.is_some_and(|c| (0.0..=100.0).contains(&c)));
    }
}
