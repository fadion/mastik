//! The system's open and save dialogs: the one door to them, so a test that
//! drives the app never opens one on the desktop of whoever runs it.

use std::path::{Path, PathBuf};

/// `rfd::FileDialog`, which a test answers instead of a person: with the paths
/// `answer` queued, else as cancelled.
pub(crate) struct FileDialog(rfd::FileDialog);

#[cfg(test)]
thread_local! {
    static ANSWERS: std::cell::RefCell<std::collections::VecDeque<Vec<PathBuf>>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// Answer the next dialog this thread's app opens with `paths`.
#[cfg(test)]
pub(crate) fn answer(paths: Vec<PathBuf>) {
    ANSWERS.with_borrow_mut(|a| a.push_back(paths));
}

/// The queued answer, `None` for a cancelled dialog.
#[cfg(test)]
fn answered() -> Option<Vec<PathBuf>> {
    ANSWERS.with_borrow_mut(|a| a.pop_front())
}

impl FileDialog {
    #[expect(clippy::disallowed_methods, reason = "the one door to the dialogs")]
    pub(crate) fn new() -> Self {
        Self(rfd::FileDialog::new())
    }

    pub(crate) fn add_filter(self, name: impl Into<String>, extensions: &[&str]) -> Self {
        Self(self.0.add_filter(name, extensions))
    }

    pub(crate) fn set_directory(self, path: impl AsRef<Path>) -> Self {
        Self(self.0.set_directory(path))
    }

    pub(crate) fn set_file_name(self, name: impl Into<String>) -> Self {
        Self(self.0.set_file_name(name))
    }

    pub(crate) fn set_title(self, title: impl Into<String>) -> Self {
        Self(self.0.set_title(title))
    }
}

#[cfg(not(test))]
impl FileDialog {
    pub(crate) fn pick_file(self) -> Option<PathBuf> {
        self.0.pick_file()
    }

    pub(crate) fn pick_files(self) -> Option<Vec<PathBuf>> {
        self.0.pick_files()
    }

    pub(crate) fn pick_folder(self) -> Option<PathBuf> {
        self.0.pick_folder()
    }

    pub(crate) fn save_file(self) -> Option<PathBuf> {
        self.0.save_file()
    }
}

#[cfg(test)]
impl FileDialog {
    pub(crate) fn pick_file(self) -> Option<PathBuf> {
        answered()?.into_iter().next()
    }

    pub(crate) fn pick_files(self) -> Option<Vec<PathBuf>> {
        answered()
    }

    pub(crate) fn pick_folder(self) -> Option<PathBuf> {
        self.pick_file()
    }

    pub(crate) fn save_file(self) -> Option<PathBuf> {
        self.pick_file()
    }
}
