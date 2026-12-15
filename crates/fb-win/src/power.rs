//! Whether Windows' battery saver is on. Ambient motion (the setup's drifting ground) stops while it is.

/// Battery saver is on. False when Windows could not say, or on a PC with no battery (the flag is then 0).
pub fn battery_saver() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: a plain query into a zeroed struct we own.
    unsafe {
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        GetSystemPowerStatus(&raw mut s) != 0 && s.SystemStatusFlag & 1 == 1
    }
}
