//! Operating-system integration. Phase 5 adds the Windows-specific window
//! behaviour (always-on-top, click-through, tray, startup) under `windows/`.

use std::io;
use std::path::Path;
use std::process::Command;

/// Opens `folder` in the system file manager.
#[cfg(windows)]
pub fn open_folder(folder: &Path) -> io::Result<()> {
    // Explorer doesn't understand forward slashes (which a `CHRONOS_CONFIG`
    // path may contain) and silently opens Documents instead.
    let folder = folder.as_os_str().to_string_lossy().replace('/', "\\");
    // Explorer's exit code is unreliable (it returns 1 on success), so only
    // a failure to start it counts as an error.
    Command::new("explorer").arg(folder).spawn().map(drop)
}

/// Opens `folder` in the system file manager.
#[cfg(not(windows))]
pub fn open_folder(folder: &Path) -> io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(folder).spawn().map(drop)
}
