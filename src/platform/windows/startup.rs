//! Launch at sign-in, through the per-user `Run` registry key.
//!
//! The registry is the source of truth, not the config file, so the setting
//! stays correct if the user turns Chronos off in Task Manager's Startup apps
//! (which records that under `StartupApproved\Run` instead of deleting our
//! value). Only the current user's keys are touched; no admin rights needed.

use std::path::Path;

use ::windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use ::windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW,
    RegGetValueW, RegSetKeyValueW,
};
use ::windows::core::PCWSTR;

use super::super::{PlatformError, StartupState};
use super::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE_NAME: &str = "Chronos";

/// Whether Chronos is registered to start at sign-in.
pub fn startup_state() -> Result<StartupState, PlatformError> {
    let exe = current_exe()?;
    state_in(HKEY_CURRENT_USER, RUN_KEY, APPROVED_KEY, &exe)
}

/// Registers or unregisters the running executable to start at sign-in.
pub fn set_launch_at_startup(enabled: bool) -> Result<(), PlatformError> {
    let exe = current_exe()?;
    set_in(HKEY_CURRENT_USER, RUN_KEY, APPROVED_KEY, &exe, enabled)
}

fn current_exe() -> Result<String, PlatformError> {
    let path = std::env::current_exe()
        .map_err(|error| PlatformError(format!("can't find the Chronos program: {error}")))?;
    Ok(command_line(&path))
}

/// The value stored in `Run`: the quoted path, so spaces are safe.
fn command_line(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

fn state_in(
    root: HKEY,
    run_key: &str,
    approved_key: &str,
    exe: &str,
) -> Result<StartupState, PlatformError> {
    let Some(registered) = read_string(root, run_key, VALUE_NAME)? else {
        return Ok(StartupState::Off);
    };
    // Task Manager stores 12 bytes per app; an odd first byte means disabled.
    if let Some(approval) = read_binary(root, approved_key, VALUE_NAME)?
        && approval.first().is_some_and(|flag| flag & 1 == 1)
    {
        return Ok(StartupState::DisabledInTaskManager);
    }
    Ok(StartupState::On {
        current: registered.eq_ignore_ascii_case(exe),
    })
}

fn set_in(
    root: HKEY,
    run_key: &str,
    approved_key: &str,
    exe: &str,
    enabled: bool,
) -> Result<(), PlatformError> {
    if enabled {
        let data = wide(exe);
        let key = wide(run_key);
        let name = wide(VALUE_NAME);
        // SAFETY: all buffers are null-terminated UTF-16 and outlive the call;
        // `cbdata` is the exact byte length including the terminator.
        let status = unsafe {
            RegSetKeyValueW(
                root,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                (data.len() * 2) as u32,
            )
        };
        check(status, "register Chronos to start with Windows")?;
        // Turning it on here should win over an earlier "disable" in Task
        // Manager, which would otherwise keep it from starting.
        delete_value(root, approved_key, VALUE_NAME)?;
        Ok(())
    } else {
        delete_value(root, run_key, VALUE_NAME)
    }
}

fn read_string(root: HKEY, key: &str, name: &str) -> Result<Option<String>, PlatformError> {
    Ok(read_raw(root, key, name, RRF_RT_REG_SZ)?.map(|bytes| {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|&unit| unit != 0)
            .collect();
        String::from_utf16_lossy(&units)
    }))
}

fn read_binary(root: HKEY, key: &str, name: &str) -> Result<Option<Vec<u8>>, PlatformError> {
    read_raw(root, key, name, RRF_RT_REG_BINARY)
}

/// A registry value's bytes, or `None` if the key or value doesn't exist.
fn read_raw(
    root: HKEY,
    key: &str,
    name: &str,
    kind: ::windows::Win32::System::Registry::REG_ROUTINE_FLAGS,
) -> Result<Option<Vec<u8>>, PlatformError> {
    let key = wide(key);
    let name = wide(name);
    let mut size = 0u32;
    // SAFETY: first call asks only for the size; the second writes at most
    // `size` bytes into a buffer of that length.
    unsafe {
        let status = RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            kind,
            None,
            None,
            Some(&mut size),
        );
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(status, "read the startup setting")?;

        let mut buffer = vec![0u8; size as usize];
        let status = RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            kind,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        );
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(status, "read the startup setting")?;
        buffer.truncate(size as usize);
        Ok(Some(buffer))
    }
}

/// Deletes a value; a value or key that doesn't exist is not an error.
fn delete_value(root: HKEY, key: &str, name: &str) -> Result<(), PlatformError> {
    let key = wide(key);
    let name = wide(name);
    // SAFETY: null-terminated buffers that outlive the call.
    let status = unsafe { RegDeleteKeyValueW(root, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr())) };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(status, "remove Chronos from startup")
}

fn check(status: WIN32_ERROR, action: &str) -> Result<(), PlatformError> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(PlatformError(format!(
            "couldn't {action}: {}",
            ::windows::core::Error::from(status.to_hresult()).message()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::windows::Win32::System::Registry::{RegDeleteKeyW, RegDeleteTreeW};

    const TEST_ROOT: &str = r"Software\ChronosTests";

    /// A throwaway key under HKCU\Software, so tests never touch the real
    /// Run key. Each test gets its own key, deleted when dropped, so tests
    /// running in parallel can't remove each other's.
    struct TestKeys {
        base: String,
        run: String,
        approved: String,
    }

    impl TestKeys {
        fn new(name: &str) -> Self {
            let base = format!(r"{TEST_ROOT}\{}-{name}", std::process::id());
            Self {
                run: format!(r"{base}\Run"),
                approved: format!(r"{base}\Approved"),
                base,
            }
        }
    }

    impl Drop for TestKeys {
        fn drop(&mut self) {
            let base = wide(&self.base);
            let root = wide(TEST_ROOT);
            // SAFETY: deletes only this test's key tree, then the shared
            // parent, which RegDeleteKeyW only removes once it is empty.
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(base.as_ptr()));
                let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(base.as_ptr()));
                let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(root.as_ptr()));
            }
        }
    }

    const EXE: &str = r#""C:\Program Files\Chronos\chronos.exe""#;

    #[test]
    fn command_line_is_quoted() {
        assert_eq!(
            command_line(Path::new(r"C:\Program Files\Chronos\chronos.exe")),
            EXE
        );
    }

    #[test]
    fn enable_and_disable_round_trip() {
        let keys = TestKeys::new("round-trip");
        let state = || state_in(HKEY_CURRENT_USER, &keys.run, &keys.approved, EXE);

        assert_eq!(state(), Ok(StartupState::Off));
        set_in(HKEY_CURRENT_USER, &keys.run, &keys.approved, EXE, true).expect("enable");
        assert_eq!(state(), Ok(StartupState::On { current: true }));
        set_in(HKEY_CURRENT_USER, &keys.run, &keys.approved, EXE, false).expect("disable");
        assert_eq!(state(), Ok(StartupState::Off));
        // Disabling twice is fine.
        set_in(HKEY_CURRENT_USER, &keys.run, &keys.approved, EXE, false).expect("disable again");
    }

    #[test]
    fn another_copy_is_reported_as_not_current() {
        let keys = TestKeys::new("other-copy");
        set_in(HKEY_CURRENT_USER, &keys.run, &keys.approved, EXE, true).expect("enable");
        let state = state_in(
            HKEY_CURRENT_USER,
            &keys.run,
            &keys.approved,
            r#""D:\elsewhere\chronos.exe""#,
        );
        assert_eq!(state, Ok(StartupState::On { current: false }));
    }

    #[test]
    fn task_manager_disable_is_respected_and_cleared_on_enable() {
        let keys = TestKeys::new("task-manager");
        set_in(HKEY_CURRENT_USER, &keys.run, &keys.approved, EXE, true).expect("enable");

        // What Task Manager writes when the user disables an app.
        let disabled = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let key = wide(&keys.approved);
        let name = wide(VALUE_NAME);
        // SAFETY: writes 12 bytes from a 12-byte array to our test key.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                ::windows::Win32::System::Registry::REG_BINARY.0,
                Some(disabled.as_ptr().cast()),
                disabled.len() as u32,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);

        let state = || state_in(HKEY_CURRENT_USER, &keys.run, &keys.approved, EXE);
        assert_eq!(state(), Ok(StartupState::DisabledInTaskManager));

        set_in(HKEY_CURRENT_USER, &keys.run, &keys.approved, EXE, true).expect("re-enable");
        assert_eq!(state(), Ok(StartupState::On { current: true }));
    }
}
