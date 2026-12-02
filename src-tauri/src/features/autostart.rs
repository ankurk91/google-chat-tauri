//! Launch at login. Ported from electron `src/main/features/openAtLogin.ts`.
//!
//! The entry is registered with `--hidden`, so starting with the session lands
//! the app in the tray rather than throwing a window at the user mid-login;
//! `lib.rs` honours that flag at startup.
//!
//! Registration is skipped in debug builds. The plugin would otherwise point the
//! autostart entry at `target/debug/`, which follows you around after the
//! checkout moves and launches a development build at every login.
//!
//! On Windows the choice is also kept in our preferences, because an upgrade
//! deletes the entry: see [`reconcile`].

use tauri::{AppHandle, Runtime};
use tauri_plugin_autostart::ManagerExt;

/// Reflects the OS, not our preferences file: the user may have removed the
/// entry through their desktop's startup-applications tool.
pub fn is_enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    app.autolaunch().is_enabled().unwrap_or(false)
}

pub fn set<R: Runtime>(app: &AppHandle<R>, enabled: bool) {
    if cfg!(debug_assertions) {
        log::warn!("autostart: ignoring set({enabled}) in a debug build");
        return;
    }

    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };

    if let Err(e) = result {
        log::warn!("autostart: failed to set to {enabled}: {e}");
    }
}

/// Preferences → Launch at Login.
pub fn toggle(app: &AppHandle) {
    set(app, !is_enabled(app));

    // Record what the OS ended up with rather than what was asked for, so a
    // failed `set` does not leave a choice behind that `reconcile` would act on.
    if cfg!(target_os = "windows") && !cfg!(debug_assertions) {
        let now = is_enabled(app);
        crate::config::update_and_save(app, |p| p.launch_at_login = now);
    }
}

/// Put back an entry that an upgrade deleted (Windows only). Run at startup,
/// before the menu reads the checkbox.
///
/// Tauri's NSIS uninstaller deletes our `Run` value unless it is passed
/// `/UPDATE`, which only Tauri's own updater does. We don't use that updater,
/// so every upgrade is a manual run of the installer, whose pre-selected
/// "Uninstall before installing" runs the old uninstaller without the flag.
/// App data survives that, so the choice kept in our preferences says whether
/// the missing entry was wanted.
///
/// Windows has two ways to turn a login item off, and only one deletes the
/// entry. Task Manager and Settings → Startup leave the `Run` value in place
/// and mark it off under `StartupApproved`, which the uninstaller does not
/// touch. So a missing `Run` value is taken as the uninstaller's work, and a
/// `StartupApproved` switch-off is respected, even when it outlived a reinstall.
pub fn reconcile(app: &AppHandle) {
    #[cfg(target_os = "windows")]
    if !cfg!(debug_assertions) {
        registry::reconcile(app);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = app;
}

#[derive(Debug, PartialEq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum Action {
    Nothing,
    /// The OS state is the user's choice; store it.
    Remember(bool),
    /// The entry was wanted and is gone; register it again.
    Register,
}

/// `wanted` is the stored choice, `registered` whether the `Run` value exists,
/// and `switched_off` whether `StartupApproved` marks it off.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn decide(wanted: bool, registered: bool, switched_off: bool) -> Action {
    if registered {
        // The entry is there, so the OS has the user's current choice,
        // including a switch-off made in Task Manager since the last launch.
        // This is also what fills in the choice the first time a version that
        // stores it runs.
        let on = !switched_off;
        return if on == wanted {
            Action::Nothing
        } else {
            Action::Remember(on)
        };
    }

    match (wanted, switched_off) {
        (false, _) => Action::Nothing,
        (true, false) => Action::Register,
        // Turned off in Task Manager and then lost to a reinstall: enabling
        // would overwrite the switch-off, so take it as the user's answer.
        (true, true) => Action::Remember(false),
    }
}

#[cfg(target_os = "windows")]
mod registry {
    use tauri::{AppHandle, Manager};
    use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

    use super::{Action, decide};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const STARTUP_APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// `HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)`: no such key, or no such value.
    const NOT_FOUND: i32 = 0x8007_0002_u32 as i32;

    pub fn reconcile(app: &AppHandle) {
        // The value name the plugin registers under, and the one the
        // uninstaller deletes: both are the product name.
        let name = &app.package_info().name;

        let facts = registered(name).and_then(|r| Ok((r, switched_off(name)?)));
        let (registered, switched_off) = match facts {
            Ok(facts) => facts,
            Err(e) => {
                log::warn!("autostart: cannot read the registry, leaving it alone: {e}");
                return;
            }
        };

        let wanted = app.state::<crate::config::Config>().get().launch_at_login;
        match decide(wanted, registered, switched_off) {
            Action::Nothing => {}
            Action::Remember(on) => {
                log::info!("autostart: recording launch at login as {on}");
                crate::config::update_and_save(app, |p| p.launch_at_login = on);
            }
            Action::Register => {
                log::info!(
                    "autostart: entry missing though it was on (removed by an upgrade?); registering again"
                );
                super::set(app, true);
            }
        }
    }

    fn value(root: &Key, path: &str, name: &str) -> windows_registry::Result<Option<Vec<u8>>> {
        match root.open(path).and_then(|key| key.get_value(name)) {
            Ok(value) => Ok(Some(value.to_vec())),
            Err(e) if e.code().0 == NOT_FOUND => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Either hive, as the plugin's own `is_enabled` checks both.
    fn registered(name: &str) -> windows_registry::Result<bool> {
        Ok(value(CURRENT_USER, RUN, name)?.is_some() || value(LOCAL_MACHINE, RUN, name)?.is_some())
    }

    /// The same reading as the auto-launch crate's: a switch-off stores the time
    /// it was made in the last eight bytes, and an enabled entry stores zeros
    /// there or has no value at all.
    fn switched_off(name: &str) -> windows_registry::Result<bool> {
        for root in [CURRENT_USER, LOCAL_MACHINE] {
            if let Some(data) = value(root, STARTUP_APPROVED, name)?
                && data.len() >= 8
                && data.iter().rev().take(8).any(|b| *b != 0)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, decide};

    #[test]
    fn present_entry_is_the_users_choice() {
        assert_eq!(decide(true, true, false), Action::Nothing);
        assert_eq!(decide(false, false, false), Action::Nothing);
        // First run of a version that stores the choice: fill it in.
        assert_eq!(decide(false, true, false), Action::Remember(true));
        // Switched off in Task Manager since the last launch.
        assert_eq!(decide(true, true, true), Action::Remember(false));
    }

    #[test]
    fn entry_removed_by_an_upgrade_comes_back() {
        assert_eq!(decide(true, false, false), Action::Register);
    }

    #[test]
    fn a_task_manager_switch_off_is_not_overwritten() {
        assert_eq!(decide(true, false, true), Action::Remember(false));
        assert_eq!(decide(false, false, true), Action::Nothing);
    }
}
