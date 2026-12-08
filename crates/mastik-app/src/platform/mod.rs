//! The app's ties to the operating system: its window's own chrome, one window
//! per machine and the files handed to it, the file type, the updater and the
//! other processes it waits for, and the system's secret store.

pub(crate) mod chrome;
#[cfg(windows)]
pub(crate) mod file_type;
pub(crate) mod instances;
pub(crate) mod keychain;
pub(crate) mod kill_on_exit;
pub(crate) mod one_window;
#[cfg(target_os = "macos")]
pub(crate) mod open_event;
pub(crate) mod opens;
#[cfg(target_os = "macos")]
pub(crate) mod quit;
#[cfg(target_os = "macos")]
pub(crate) mod traffic_lights;
pub(crate) mod update;
