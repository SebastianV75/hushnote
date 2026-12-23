//! Being told to end from outside: `kill`, logout and shutdown (SIGTERM), Ctrl+C (SIGINT) or a
//! closed terminal (SIGHUP). By default they end the process at once, losing what is not on disk
//! yet; here they only wake the window, which saves and quits.

use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

static REQUESTED: AtomicBool = AtomicBool::new(false);
static PIPE: AtomicI32 = AtomicI32::new(-1);

/// Whether one of the signals arrived.
pub fn requested() -> bool {
    REQUESTED.load(Ordering::Relaxed)
}

/// Only what is allowed in a signal handler: a flag, and a byte to wake the thread in [`watch`].
extern "C" fn on_signal(_: libc::c_int) {
    REQUESTED.store(true, Ordering::Relaxed);
    // SAFETY: write(2) is async-signal-safe and the byte outlives the call; errno is put back
    // for whatever call this interrupted.
    unsafe {
        let errno = *libc::__errno_location();
        libc::write(PIPE.load(Ordering::Relaxed), [0u8].as_ptr().cast(), 1);
        *libc::__errno_location() = errno;
    }
}

/// From now on the signals call `wake` instead of ending the process. If it is still running
/// `limit` after the first one (the window is stuck), it ends anyway.
pub fn watch(wake: impl Fn() + Send + 'static, limit: Duration) {
    let mut fds: [RawFd; 2] = [-1; 2];
    // SAFETY: pipe2 fills the two descriptors of a valid array. They are closed on exec.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return; // the signals keep ending the process
    }
    PIPE.store(fds[1], Ordering::Relaxed);
    std::thread::spawn(move || {
        let mut byte = 0u8;
        // SAFETY: reads one byte into a valid buffer; interrupted reads are tried again.
        while unsafe { libc::read(fds[0], (&raw mut byte).cast(), 1) } != 1 {}
        wake();
        std::thread::sleep(limit);
        // SAFETY: ends the process without running anything else.
        unsafe { libc::_exit(1) };
    });
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: a zeroed sigaction is valid, and the handler is async-signal-safe.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut old);
            if old.sa_sigaction == libc::SIG_IGN {
                continue; // started with nohup
            }
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            new.sa_flags = libc::SA_RESTART;
            libc::sigaction(signal, &new, std::ptr::null_mut());
        }
    }
}
