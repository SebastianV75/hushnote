//! One Hushnote per home and settings: a second launch asks the first one to show its window.
//!
//! The first copy holds a socket name (Linux abstract namespace, so nothing is left on disk and the
//! kernel frees it when the process ends, however it ends). A later one connects, passes the
//! desktop's activation token and ends once the first one's window thread has answered.

use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_TOKEN: u64 = 4096;

/// What became of this launch.
pub enum Launch {
    /// No other copy: open the window, and [`serve`] with this. `None` when the name can't be had
    /// (another person's program holds it): better two copies than none.
    First(Option<UnixListener>),
    /// The open copy took it.
    Handed,
    /// Another copy is there and never answered.
    Stuck,
}

/// The name for the person at `home` with the settings in `config`: another home, or other
/// settings, is another Hushnote.
pub fn name(home: &Path, config: &Path) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    // SAFETY: getuid can't fail.
    let uid = unsafe { libc::getuid() };
    let mut hash = Sha256::new();
    // The settings file may not exist yet, or be a link; its folder decides.
    for dir in [home, config.parent().unwrap_or(config)] {
        hash.update(real(dir).as_os_str().as_encoded_bytes());
        hash.update([0]);
    }
    let hex: String = hash.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("hushnote-{uid}-{hex}").into_bytes()
}

/// `path` without links, the same before and after its last folders are created.
fn real(path: &Path) -> PathBuf {
    let found = path.ancestors().find_map(|a| Some(a.canonicalize().ok()?.join(path.strip_prefix(a).ok()?)));
    // Again by parts: joining nothing leaves a slash at the end.
    found.as_deref().unwrap_or(path).components().collect()
}

/// Claims `name`, or hands this launch to the copy that has it. A copy that is closing lets go
/// of the name when it ends, and then this one is the first. `slow` runs once, if the other has
/// not answered in `patience`; after `limit` it gives up.
pub fn claim(name: &[u8], token: &str, patience: Duration, limit: Duration, slow: impl FnOnce()) -> Launch {
    let Ok(addr) = SocketAddr::from_abstract_name(name) else { return Launch::First(None) };
    let started = Instant::now();
    let mut slow = Some(slow);
    loop {
        match UnixListener::bind_addr(&addr) {
            Ok(listener) => return Launch::First(Some(listener)),
            Err(e) if e.kind() == ErrorKind::AddrInUse => {}
            Err(_) => return Launch::First(None),
        }
        if let Ok(mut stream) = UnixStream::connect_addr(&addr) {
            if !same_user(&stream) {
                return Launch::First(None);
            }
            let _ = stream.write_all(token.as_bytes());
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let mut answer = [0u8; 1];
            loop {
                let until = if slow.is_some() { patience } else { limit };
                let left = until.saturating_sub(started.elapsed()).max(Duration::from_millis(1));
                let _ = stream.set_read_timeout(Some(left));
                match stream.read(&mut answer) {
                    Ok(1) => return Launch::Handed,
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => match slow.take() {
                        Some(slow) => slow(),
                        None => return Launch::Stuck,
                    },
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    _ => break, // it ended: the name is free, or soon will be
                }
            }
        }
        if started.elapsed() > limit {
            return Launch::Stuck;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Calls `open` with the token of each later launch, and the function that answers it.
pub fn serve(listener: UnixListener, open: impl Fn(String, Box<dyn FnOnce() + Send>) + Send + 'static) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            if !same_user(&stream) {
                continue;
            }
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut token = String::new();
            if (&stream).take(MAX_TOKEN).read_to_string(&mut token).is_err() {
                continue;
            }
            open(token, Box::new(move || drop(stream.write_all(b"1"))));
        }
    });
}

/// Whether the process at the other end is this person's: anyone here can reach the name.
fn same_user(stream: &UnixStream) -> bool {
    // SAFETY: a zeroed ucred is valid; getsockopt writes at most `len` bytes into it.
    unsafe {
        let mut cred: libc::ucred = std::mem::zeroed();
        let mut len = size_of::<libc::ucred>() as libc::socklen_t;
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) == 0
            && cred.uid == libc::getuid()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn scratch(tag: &str) -> Vec<u8> {
        format!("hushnote-test-{tag}-{}", std::process::id()).into_bytes()
    }
    fn quick(name: &[u8], token: &str) -> Launch {
        claim(name, token, Duration::from_millis(100), Duration::from_millis(400), || {})
    }

    #[test]
    fn a_second_launch_reaches_the_first_with_its_token() {
        let name = scratch("second");
        let Launch::First(Some(listener)) = quick(&name, "") else { panic!("nobody else has it") };
        let (tx, rx) = mpsc::channel();
        serve(listener, move |token, answer| { tx.send(token).unwrap(); answer() });
        assert!(matches!(quick(&name, "tok"), Launch::Handed));
        assert_eq!(rx.recv().unwrap(), "tok");
    }

    #[test]
    fn a_copy_that_never_answers_is_reported_and_one_that_ends_is_replaced() {
        let name = scratch("stuck");
        let Launch::First(first) = quick(&name, "") else { panic!() };
        let mut told = false;
        assert!(matches!(claim(&name, "", Duration::from_millis(50), Duration::from_millis(200), || told = true), Launch::Stuck));
        assert!(told);
        let ends = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(100)); drop(first) });
        assert!(matches!(claim(&name, "", Duration::from_secs(5), Duration::from_secs(10), || {}), Launch::First(Some(_))));
        ends.join().unwrap();
    }

    /// A copy opened with a throwaway home must never reach the one the person has open.
    #[test]
    fn another_home_is_another_hushnote() {
        let dir = std::env::temp_dir().join(format!("hushnote-test-homes-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(a.join("real config")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::os::unix::fs::symlink(a.join("real config"), a.join(".config")).unwrap();
        let settings = |home: &Path| home.join(".config/hushnote/config.json");

        let first = name(&a, &settings(&a));
        std::fs::create_dir_all(settings(&a).parent().unwrap()).unwrap();
        assert_eq!(first, name(&a, &settings(&a)), "the first run creates the folder");
        assert_eq!(first, name(&a, &a.join("real config/hushnote/config.json")), "a link is the same place");

        let other = name(&b, &settings(&b));
        // With XDG_CONFIG_HOME set, another HOME alone doesn't change where the settings are.
        let shared = name(&b, &settings(&a));
        let open = [&first, &other, &shared].map(|name| quick(name, ""));
        assert!(open.iter().all(|l| matches!(l, Launch::First(Some(_)))), "the three are open at once");
        assert!(matches!(quick(&first, ""), Launch::Stuck), "and each name is taken");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
