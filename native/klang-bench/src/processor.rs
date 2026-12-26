//! Timing on a machine that has other things to do.

use std::process::Command;

/// Time the calling thread has spent on a processor, in microseconds, where the system tells.
pub fn time() -> Option<f64> {
    #[cfg(target_os = "macos")]
    {
        const THREAD_CPUTIME: u32 = 16;
        unsafe extern "C" {
            fn clock_gettime_nsec_np(clock: u32) -> u64;
        }
        // SAFETY: takes and returns plain numbers.
        Some(unsafe { clock_gettime_nsec_np(THREAD_CPUTIME) } as f64 / 1_000.0)
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// What a command prints, if there is such a command.
fn said(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program).args(arguments).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Name of the processor, and how busy it was in the last 1, 5 and 15 minutes. Belongs next to every
/// figure that was timed.
pub fn machine() -> String {
    let name = said("sysctl", &["-n", "machdep.cpu.brand_string"]);
    let load = said("uptime", &[]).and_then(|text| {
        let (_, load) = text.rsplit_once("average")?;
        Some(load.trim_start_matches(['s', ':', ' ']).to_owned())
    });
    format!(
        "{} ({}), load {}",
        name.as_deref().unwrap_or("unknown processor"),
        std::env::consts::ARCH,
        load.as_deref().unwrap_or("unknown")
    )
}
