//! Windows: no system "No Disk" / "Insert a disk" message boxes (#5328).
//!
//! By default Windows answers a file-system call on a drive with no medium (an empty SD card
//! slot, a card reader, a charging music player's second volume) with a modal "Windows - No
//! Disk" box from the system, not with an error to the caller. The Media Browser lists and
//! probes every drive letter, so an empty slot raised that box again on every pass and it could
//! not be dismissed for good. With `SEM_FAILCRITICALERRORS` the call fails with an ordinary error
//! instead (the drive then lists as empty), as Explorer and most applications do.

use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetErrorMode, THREAD_ERROR_MODE};

/// Turn off the system's critical-error message boxes for this process, keeping the error-mode
/// flags already set (by the parent process, or by the C runtime). Call once, early in `main`.
pub fn suppress_critical_error_dialogs() {
    // SAFETY: `SetErrorMode` only reads and replaces the process's error-mode flags; it takes and
    // returns a plain flag set and has no memory-safety preconditions. The first call reads the
    // current flags (setting just the one we want), the second restores the others alongside it.
    unsafe {
        let previous = SetErrorMode(SEM_FAILCRITICALERRORS);
        SetErrorMode(THREAD_ERROR_MODE(previous.0 | SEM_FAILCRITICALERRORS.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Diagnostics::Debug::{GetErrorMode, SEM_NOGPFAULTERRORBOX};

    #[test]
    fn sets_fail_critical_errors_and_keeps_other_flags() {
        // SAFETY: as in `suppress_critical_error_dialogs`: replaces the process's flags only.
        let before = unsafe { SetErrorMode(SEM_NOGPFAULTERRORBOX) };
        suppress_critical_error_dialogs();
        // SAFETY: reads the process's error-mode flags.
        let now = unsafe { GetErrorMode() };
        // SAFETY: restores the flags this test found.
        unsafe { SetErrorMode(before) };
        assert_eq!(now & SEM_FAILCRITICALERRORS.0, SEM_FAILCRITICALERRORS.0);
        assert_eq!(now & SEM_NOGPFAULTERRORBOX.0, SEM_NOGPFAULTERRORBOX.0);
    }
}
