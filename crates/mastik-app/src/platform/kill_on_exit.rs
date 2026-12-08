//! A child process put in a Windows job object with *kill on job close*, so the
//! child ends when the job's last handle closes: when the [`JobHandle`] drops,
//! or, for a leaked one, when this process ends, however it ends. Off Windows
//! nothing ties the child and [`tie`] answers `None`.
//!
//! Shared by the app and the `mastik-cli` twin, which includes this file by path.

/// Put `child` in a new job that ends it when the returned handle closes.
/// `None` when any step fails; the child then runs untied.
#[cfg(windows)]
pub(crate) fn tie(child: &std::process::Child) -> Option<JobHandle> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    // SAFETY: plain Win32 calls on a handle this function creates and on the
    // child's, borrowed for the call; the returned handle owns the job handle.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job == 0 {
            return None;
        }
        let handle = JobHandle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if set == 0 || AssignProcessToJobObject(job, child.as_raw_handle() as _) == 0 {
            return None;
        }
        Some(handle)
    }
}

/// Off Windows nothing ties the child.
#[cfg(not(windows))]
pub(crate) fn tie(_child: &std::process::Child) -> Option<JobHandle> {
    None
}

/// A job object's handle, closed on drop.
#[cfg(windows)]
pub(crate) struct JobHandle(windows_sys::Win32::Foundation::HANDLE);

/// Never made off Windows.
#[cfg(not(windows))]
pub(crate) enum JobHandle {}

impl JobHandle {
    /// Never close the handle, so the kernel closes it when this process ends and
    /// the child ends with it.
    // The app binary includes this module too and never leaks.
    #[allow(dead_code)]
    pub(crate) fn leak(self) {
        #[cfg(windows)]
        std::mem::forget(self);
        #[cfg(not(windows))]
        let _ = self;
    }
}

#[cfg(windows)]
impl Drop for JobHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from `CreateJobObjectW` and is closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}
