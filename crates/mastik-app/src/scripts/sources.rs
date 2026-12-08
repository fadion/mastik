//! The library folder as the script editor and its commands use it: this machine's
//! scripts folder, and no scripts when there is no folder to keep them in.

pub(crate) use crate::scripts::library::LibraryScript;
use crate::scripts::library::{Library, ScriptError};

#[cfg(test)]
thread_local! {
    /// Under test, the folder this thread's editor keeps its library in;
    /// none until a test sets it, and never this machine's real folder.
    pub(crate) static TEST_DIR: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

fn open() -> Result<Library, ScriptError> {
    #[cfg(test)]
    let lib = TEST_DIR.with(|d| d.borrow().clone()).map(Library::new);
    #[cfg(not(test))]
    let lib = Library::open();
    lib.ok_or_else(|| ScriptError::Missing("the scripts folder".into()))
}

pub(crate) fn list() -> Vec<LibraryScript> {
    open().map(|l| l.list()).unwrap_or_default()
}

/// The script `name`'s file as it reads now.
pub(crate) fn read(name: &str) -> Result<String, ScriptError> {
    open()?.read(name)
}

/// The script whose file has exactly the name `name`, as [`read`] gives it.
/// The open script's name came from its file's: once that file is gone, a
/// neighbour differing in case alone is another person's script.
pub(crate) fn read_own(name: &str) -> Result<String, ScriptError> {
    let lib = open()?;
    if !lib.is_listed(name) {
        return Err(ScriptError::Missing(name.to_owned()));
    }
    lib.read(name)
}

/// Bring the folder's API definitions up to this version's.
pub(crate) fn write_definitions() -> Result<(), ScriptError> {
    open()?.write_definitions(&mastik_vm::definitions())
}

pub(crate) fn write(name: &str, source: &str) -> Result<(), ScriptError> {
    open()?.write(name, source).map(|_| ())
}

/// Rename the script whose file is exactly `from`, as [`read_own`] finds it.
pub(crate) fn rename(from: &str, to: &str) -> Result<(), ScriptError> {
    let lib = open()?;
    if !lib.is_listed(from) {
        return Err(ScriptError::Missing(from.to_owned()));
    }
    lib.rename(from, to).map(|_| ())
}

pub(crate) fn duplicate(name: &str) -> Result<String, ScriptError> {
    open()?.duplicate(name)
}

/// Delete the script whose file is exactly `name`, as [`read_own`] finds it.
pub(crate) fn delete(name: &str) -> Result<(), ScriptError> {
    let lib = open()?;
    if !lib.is_listed(name) {
        return Err(ScriptError::Missing(name.to_owned()));
    }
    lib.delete(name)
}

/// `wanted`, numbered past the library's scripts that have it.
pub(crate) fn unique_name(wanted: &str) -> String {
    open().map_or_else(|_| wanted.to_owned(), |l| l.unique_name(wanted))
}

/// Open the folder in the system's file manager.
pub(crate) fn show_folder() {
    if let Ok(l) = open() {
        l.reveal();
    }
}
