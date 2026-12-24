//! Battery sampling is opt-in. One cached sample serves all folders.
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) fn battery() -> bool {
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let Ok(mut cached) = CACHE.lock() else {
        return false;
    };
    if let Some((at, value)) = *cached
        && at.elapsed() < Duration::from_secs(30)
    {
        return value;
    }
    let value = sample();
    *cached = Some((Instant::now(), value));
    value
}
#[cfg(windows)]
fn sample() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: the output buffer is properly sized and valid for the call.
    unsafe { GetSystemPowerStatus(&mut status) != 0 && status.ACLineStatus == 0 }
}
#[cfg(target_os = "macos")]
fn sample() -> bool {
    std::process::Command::new("/usr/bin/pmset")
        .args(["-g", "batt"])
        .output()
        .is_ok_and(|p| {
            p.status.success() && String::from_utf8_lossy(&p.stdout).contains("Battery Power")
        })
}
#[cfg(not(any(windows, target_os = "macos")))]
fn sample() -> bool {
    let Ok(inputs) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    inputs.flatten().any(|e| {
        std::fs::read_to_string(e.path().join("status")).is_ok_and(|s| s.trim() == "Discharging")
    })
}
