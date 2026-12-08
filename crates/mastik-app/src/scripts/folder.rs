//! The script editor's hold on the library folder: the scripts listed from it,
//! and the open library script's typing written behind a rest, never over a
//! file changed outside Mastik meanwhile.

use super::sources as library;
use std::time::Instant;

/// How long typing in a library script rests before it is written to its file.
pub(crate) const WRITE_AFTER: std::time::Duration = std::time::Duration::from_millis(600);

/// The library folder as the editor last read it, and the open library
/// script's write-behind.
#[derive(Default)]
pub(crate) struct LibrarySync {
    /// The library folder's scripts, read when the window opens and after a write.
    pub(crate) listed: Vec<library::LibraryScript>,
    /// When the library script being typed in was last changed, until written.
    pending: Option<Instant>,
    /// The open library script's text as last read from or written to its
    /// file: a file that no longer reads so was changed outside Mastik.
    on_disk: Option<String>,
    /// When the open library script's file is looked at again, as the open
    /// document's is.
    pub(crate) watch: crate::library::disk::Watch,
}

/// What [`LibrarySync::flush`] came to.
pub(crate) enum Flush {
    /// Nothing waited, or it was written.
    Done,
    /// The write failed: the status line's words.
    Failed(String),
    /// The file changed outside Mastik since it was read, so nothing was
    /// written over it.
    Changed,
}

impl LibrarySync {
    /// Read the folder's listing again.
    pub(crate) fn reread(&mut self) {
        self.listed = library::list();
    }

    /// Typing in the open library script: it is written after a rest.
    pub(crate) fn store(&mut self) {
        self.pending = Some(Instant::now());
    }

    /// Whether typing waits to be written.
    pub(crate) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// Whether the typing waiting has rested long enough to be written.
    pub(crate) fn due(&self) -> bool {
        self.pending.is_some_and(|at| at.elapsed() >= WRITE_AFTER)
    }

    /// Drop the typing waiting: the open script is no library script.
    pub(crate) fn cancel(&mut self) {
        self.pending = None;
    }

    /// The pane now shows library script `name` (`None` for any other): its
    /// file as it reads now is what a later outside change is told by.
    pub(crate) fn open(&mut self, name: Option<&str>) {
        let fresh = name.and_then(|name| library::read(name).ok());
        if let (Some(name), Some(text)) = (name, &fresh)
            && let Some(listed) = self.listed.iter_mut().find(|s| s.name == *name)
        {
            listed.source = text.clone();
        }
        self.on_disk = fresh;
    }

    /// Write `typed` to library script `name` if it is waiting, unless its
    /// file changed outside Mastik since it was read.
    pub(crate) fn flush(&mut self, name: &str, typed: &str) -> Flush {
        if self.pending.take().is_none() {
            return Flush::Done;
        }
        let now = library::read(name).ok();
        if let (Some(now), Some(was)) = (&now, &self.on_disk)
            && now != was
        {
            return Flush::Changed;
        }
        match library::write(name, typed) {
            Ok(()) => {
                self.on_disk = Some(typed.to_owned());
                self.reread();
                Flush::Done
            }
            Err(e) => Flush::Failed(format!("Could not save {name}: {e}")),
        }
    }

    /// Library script `name`'s file as it now reads, when it was changed
    /// outside Mastik and nothing typed waits to be written: the listing takes
    /// it, and it is answered when it differs from `shown`, the pane's text.
    pub(crate) fn follow(&mut self, name: &str, shown: &str) -> Option<String> {
        if self.pending.is_some() {
            return None;
        }
        let Ok(now) = library::read_own(name) else {
            return None;
        };
        if self.on_disk.as_ref() == Some(&now) {
            return None;
        }
        self.on_disk = Some(now.clone());
        if let Some(listed) = self.listed.iter_mut().find(|s| s.name == name) {
            listed.source = now.clone();
        }
        (now != shown).then_some(now)
    }
}
