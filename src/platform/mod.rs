#[cfg(windows)]
pub(crate) mod win;
#[cfg(not(windows))]
pub(crate) mod unix;


/// Holds the single-instance lock for as long as it lives.
///
/// Unix: flock(LOCK_EX|LOCK_NB) on a lock file — the kernel releases it
/// automatically when the process dies, so no stale-lock problem.
/// Windows: a named file-mapping object. If CreateFileMapping reports
/// ERROR_ALREADY_EXISTS, another instance holds the name; the object is
/// destroyed by the OS when the last handle closes, again no stale state.
pub(crate) struct Lock;
