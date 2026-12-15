//! Windows' battery saver: the page's animations hold still while it is on (new tab page, look N1).

/// Battery saver is on now (never on a PC without a battery that reports it, and never off Windows).
#[cfg(windows)]
pub fn battery_saver() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS {
        ACLineStatus: 0,
        BatteryFlag: 0,
        BatteryLifePercent: 0,
        SystemStatusFlag: 0,
        BatteryLifeTime: 0,
        BatteryFullLifeTime: 0,
    };
    // SAFETY: a plain struct the call fills in.
    let ok = unsafe { GetSystemPowerStatus(&mut s) } != 0;
    ok && s.SystemStatusFlag == 1
}

/// Off Windows there is no battery saver.
#[cfg(not(windows))]
pub fn battery_saver() -> bool {
    false
}
