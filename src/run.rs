//! Runs another program so that it can be stopped for real: when the person cancels, when it
//! takes too long, and when Hushnote ends. Stopping it stops everything it started too.

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often a running command is looked at.
const CHECK: Duration = Duration::from_millis(50);
/// How long a command has to end by itself once it is asked to.
const GRACE: Duration = Duration::from_secs(2);
/// How long the output may be quiet once the command ended before giving up on the rest:
/// something it left behind may keep it open for ever.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// Something being written, by a command or a server. Its clones are the same one, so that the
/// window can cancel what a thread is waiting for.
#[derive(Clone, Default)]
pub struct Job(Arc<Shared>);

#[derive(Default)]
struct Shared {
    canceled: AtomicBool,
    agent: Mutex<Option<ureq::Agent>>,
}

impl Job {
    /// Ends the command in [`run`], or cuts the connections of the agent in [`Job::uses`].
    pub fn cancel(&self) {
        let mut agent = self.0.agent.lock().unwrap();
        self.0.canceled.store(true, Ordering::SeqCst);
        if let Some(agent) = agent.take() {
            agent.shutdown();
        }
    }

    pub fn canceled(&self) -> bool {
        self.0.canceled.load(Ordering::SeqCst)
    }

    /// Whether both are the same job, not two that merely look alike.
    pub fn same(&self, other: &Job) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// The agent whose connections [`Job::cancel`] cuts. False if it was canceled already, and
    /// then nothing may be sent.
    pub fn uses(&self, agent: &ureq::Agent) -> bool {
        let mut held = self.0.agent.lock().unwrap();
        if self.canceled() {
            return false;
        }
        *held = Some(agent.clone());
        true
    }
}

#[derive(Clone, Copy)]
pub struct Limits {
    /// Without a sign of progress.
    pub silence: Duration,
    /// Since the last sign of progress, when all it does is try again.
    pub retrying: Duration,
    pub total: Duration,
}

/// What a line of the output says about how the command is doing.
#[derive(Clone, Copy)]
pub enum Sign {
    Progress,
    /// It failed and tries again. It may do that for ever, so it doesn't count as progress.
    Retry,
    /// It will try again, but too late to wait for it.
    RetryLater,
}

/// Why a command has no output.
#[derive(Debug, PartialEq)]
pub enum Stop {
    Canceled,
    Silent,
    Retrying,
    TooLong,
    /// It couldn't be started.
    Failed(String),
}

#[derive(Debug)]
pub struct Output {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `cmd` with `input` until it ends, `job` is canceled or a limit passes. `sign` gets each
/// line of both outputs. Afterwards nothing that it started is left, however it ended.
///
/// The kernel ends the command when the *thread* that started it does (see [`tie`]). This one
/// starts it and doesn't return until it has ended; never move the start to another thread.
pub fn run(cmd: &mut Command, input: Vec<u8>, limits: Limits, job: &Job, mut sign: impl FnMut(&str) -> Sign) -> Result<Output, Stop> {
    if job.canceled() {
        return Err(Stop::Canceled);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    tie(cmd, std::process::id());
    let mut child = cmd.spawn().map_err(|e| Stop::Failed(e.to_string()))?;
    let pid = child.id() as i32;
    let started = Instant::now();

    // Each pipe has its own thread: a command may answer before reading everything, or never read.
    let (tx, rx) = channel();
    if let Some(mut pipe) = child.stdin.take() {
        std::thread::spawn(move || {
            block_sigpipe();
            let _ = pipe.write_all(&input);
        });
    }
    let pipes = [child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>), child.stderr.take().map(|p| Box::new(p) as _)];
    for (which, mut pipe) in pipes.into_iter().enumerate().filter_map(|(n, p)| Some((n, p?))) {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = [0; 16 * 1024];
            while let Ok(got @ 1..) = pipe.read(&mut buf) {
                if tx.send((which, buf[..got].to_vec())).is_err() {
                    return;
                }
            }
        });
    }
    drop(tx);

    let mut outputs = [Vec::new(), Vec::new()];
    let mut read = [0, 0]; // up to where `sign` has seen each one
    let mut progress = started;
    let mut ended: Option<Instant> = None; // or when it last said something after that
    let stop = loop {
        match rx.recv_timeout(CHECK) {
            Ok((which, bytes)) => {
                let output: &mut Vec<u8> = &mut outputs[which];
                let mut from = output.len();
                output.extend(bytes);
                ended = ended.map(|_| Instant::now());
                let mut stuck = false;
                while let Some(len) = output[from..].iter().position(|b| *b == b'\n') {
                    let line = String::from_utf8_lossy(&output[read[which]..from + len]);
                    from += len + 1;
                    read[which] = from;
                    match sign(&line) {
                        Sign::Progress => (progress, stuck) = (Instant::now(), false),
                        Sign::Retry => stuck |= progress.elapsed() >= limits.retrying,
                        Sign::RetryLater => stuck = true,
                    }
                }
                if stuck {
                    break Some(Stop::Retrying);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) if ended.is_some() => break None,
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(5)),
        }
        if job.canceled() {
            break Some(Stop::Canceled);
        }
        if ended.is_none() && has_ended(pid) {
            ended = Some(Instant::now());
        }
        match ended {
            Some(at) if at.elapsed() >= LAST_WORDS => break None,
            _ if started.elapsed() >= limits.total => break Some(Stop::TooLong),
            Some(_) => {}
            None if progress.elapsed() >= limits.silence => break Some(Stop::Silent),
            None => {}
        }
    };
    end(pid);
    // Only now may its number go to another program.
    let status = child.wait().map_err(|e| Stop::Failed(e.to_string()))?;
    let [stdout, stderr] = outputs.map(|o| String::from_utf8_lossy(&o).into_owned());
    match stop {
        Some(stop) => Err(stop),
        None => Ok(Output { status, stdout, stderr }),
    }
}

/// Asks the kernel to end the command if Hushnote dies without a chance to do it: killed, or
/// crashed. The kernel looks at the thread that started the command, not at the whole process.
fn tie(cmd: &mut Command, parent: u32) {
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // Hushnote died before the call above, so that signal will never come.
            if libc::getppid() != parent as i32 {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

/// A command that ends without reading its input must not take Hushnote with it. Rust ignores
/// this signal, but a failed `exec` (restarting after an update) leaves it on.
fn block_sigpipe() {
    // SAFETY: a zeroed set is valid; it only changes this thread.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigaddset(&mut set, libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

/// Whether a child ended. It stays unreaped, so its number and its group's are still its own.
fn has_ended(pid: i32) -> bool {
    // SAFETY: waitid fills a zeroed siginfo, which says pid 0 while the child runs.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_PID, pid as u32, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) == 0 && info.si_pid() == pid
    }
}

/// Ends an unreaped child and everything it started: asks first, and forces what is left after
/// [`GRACE`]. The child stays unreaped, so its number and its group's stay its own even when
/// looking the family up fails.
fn end(pid: i32) {
    let mut family = Vec::new();
    find_family(pid, &mut family);
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        // SAFETY: `pid` is not reaped yet, so neither it nor its group can be anybody else's.
        unsafe {
            libc::kill(-pid, signal);
            libc::kill(pid, signal);
        }
        family.iter().for_each(|p| p.signal(signal));
        let asked = Instant::now();
        while asked.elapsed() < GRACE && still_running(pid, &family) {
            std::thread::sleep(Duration::from_millis(10));
        }
        // They may have started others meanwhile.
        find_family(pid, &mut family);
        if !still_running(pid, &family) {
            return;
        }
    }
}

/// Whether the unreaped child, or anything found with it, is still running. An empty family is
/// not proof that the child ended: looking it up may have failed.
fn still_running(pid: i32, family: &[Process]) -> bool {
    !has_ended(pid) || family.iter().any(Process::alive)
}

/// A process held by a descriptor. Its number may go to another program as soon as its parent
/// reaps it; the descriptor never means another one.
struct Process {
    pid: i32,
    fd: OwnedFd,
}

impl Process {
    /// The process `pid`, if it is still the one that started at `start`.
    fn open(pid: i32, start: u64) -> Option<Process> {
        // SAFETY: pidfd_open returns a new descriptor, or -1.
        let fd = unsafe {
            let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32;
            (fd >= 0).then(|| OwnedFd::from_raw_fd(fd))?
        };
        (stat(pid)?.start == start).then_some(Process { pid, fd })
    }

    fn signal(&self, signal: i32) {
        // SAFETY: the descriptor is open; without a siginfo it is like kill(2).
        unsafe { libc::syscall(libc::SYS_pidfd_send_signal, self.fd.as_raw_fd(), signal, std::ptr::null::<libc::siginfo_t>(), 0) };
    }

    fn alive(&self) -> bool {
        let mut poll = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd; it is readable once the process ended.
        unsafe { libc::poll(&mut poll, 1, 0) == 0 }
    }
}

/// Adds to `family` the live processes in the group `pid` and all their descendants. OpenCode's
/// server, for one, has a group and a session of its own.
fn find_family(pid: i32, family: &mut Vec<Process>) {
    #[cfg(test)]
    if tests::skip_family() {
        return;
    }
    let numbers = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok());
    let all: Vec<(i32, Stat)> = numbers.filter_map(|n| Some((n, stat(n)?))).collect();
    loop {
        let known = family.len();
        for (n, s) in &all {
            let ours = *n == pid || s.group == pid || s.parent == pid || family.iter().any(|p| p.pid == s.parent && p.alive());
            if ours && !family.iter().any(|p| p.pid == *n) {
                family.extend(Process::open(*n, s.start));
            }
        }
        if family.len() == known {
            return;
        }
    }
}

struct Stat {
    parent: i32,
    group: i32,
    /// When it started, in clock ticks: with the number, it tells two processes apart.
    start: u64,
}

fn stat(pid: i32) -> Option<Stat> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name goes in parentheses and may have anything in it; the fields come after.
    let fields: Vec<&str> = text[text.rfind(')')? + 1..].split_whitespace().collect();
    Some(Stat { parent: fields.get(1)?.parse().ok()?, group: fields.get(2)?.parse().ok()?, start: fields.get(19)?.parse().ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    const LONG: Duration = Duration::from_secs(60);
    const NO_LIMITS: Limits = Limits { silence: LONG, retrying: LONG, total: LONG };

    fn sign(line: &str) -> Sign {
        match line {
            "retry" => Sign::Retry,
            "retry tomorrow" => Sign::RetryLater,
            _ => Sign::Progress,
        }
    }

    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]);
        cmd
    }

    fn go(script: &str, input: Vec<u8>, limits: Limits) -> Result<Output, Stop> {
        run(&mut sh(script), input, limits, &Job::default(), sign)
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hushnote-run-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The processes that the script wrote in `dir/pids`, once there are `count`.
    fn processes(dir: &Path, count: usize) -> Vec<Process> {
        let started = Instant::now();
        loop {
            let text = std::fs::read_to_string(dir.join("pids")).unwrap_or_default();
            if text.lines().count() == count && text.ends_with('\n') {
                return text.lines().filter_map(|l| l.parse().ok()).filter_map(|pid| Process::open(pid, stat(pid)?.start)).collect();
            }
            assert!(started.elapsed() < Duration::from_secs(10), "the script didn't start: {text:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Cancels the script once it wrote `count` process numbers in `$PIDS`, and checks that none
    /// is left. Returns how long Cancel took.
    fn cancel(name: &str, script: &str, count: usize) -> Duration {
        let dir = folder(name);
        let job = Job::default();
        let mut cmd = sh(script);
        cmd.env("PIDS", dir.join("pids"));
        let running = {
            let job = job.clone();
            std::thread::spawn(move || run(&mut cmd, vec![b'a'; 3_000_000], NO_LIMITS, &job, sign).unwrap_err())
        };
        let left = processes(&dir, count);
        assert_eq!(left.len(), count);
        let asked = Instant::now();
        job.cancel();
        assert_eq!(running.join().unwrap(), Stop::Canceled);
        let took = asked.elapsed();
        assert!(!left.iter().any(Process::alive), "{name}: something is still running");
        let _ = std::fs::remove_dir_all(&dir);
        took
    }

    #[test]
    fn a_long_input_and_output_do_not_block_each_other() {
        let big = vec![b'a'; 3_000_000];
        let echo = go("cat", big.clone(), NO_LIMITS).unwrap();
        assert!(echo.status.success() && echo.stdout.len() == big.len());
        // More than a pipe holds, before reading.
        let first = go("head -c 1000000 /dev/zero | tr '\\0' b >&2; wc -c", big.clone(), NO_LIMITS).unwrap();
        assert_eq!((first.stdout.trim(), first.stderr.len()), ("3000000", 1_000_000));
        let unread = go("echo 'not signed in' >&2; exit 3", big, NO_LIMITS).unwrap();
        assert_eq!((unread.status.code(), unread.stderr.as_str()), (Some(3), "not signed in\n"));
    }

    #[test]
    fn cancel_ends_the_command_and_what_it_started() {
        // It never reads its input either.
        assert!(cancel("child", "sleep 60 & echo $! >> $PIDS; echo $$ >> $PIDS; wait", 2) < GRACE);
    }

    #[test]
    fn cancel_forces_what_does_not_want_to_end() {
        let took = cancel("stubborn", "trap '' TERM; echo $$ >> $PIDS; while :; do sleep 0.05; done", 1);
        assert!(took >= GRACE, "it was given time first");
    }

    #[test]
    fn cancel_reaches_a_child_in_another_session() {
        cancel("session", "setsid sh -c 'trap \"\" TERM; echo $$ >> $PIDS; while :; do sleep 0.05; done' & echo $$ >> $PIDS; wait", 2);
    }

    #[test]
    fn nothing_starts_once_canceled() {
        let dir = folder("before");
        let job = Job::default();
        job.cancel();
        assert_eq!(run(sh("touch ran").current_dir(&dir), vec![], NO_LIMITS, &job, sign).unwrap_err(), Stop::Canceled);
        assert!(!dir.join("ran").exists());
        assert!(!job.uses(&ureq::Agent::new_with_defaults()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_cuts_a_silent_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let job = Job::default();
        let agent = ureq::Agent::new_with_defaults();
        assert!(job.uses(&agent));
        let request = std::thread::spawn(move || agent.get(&url).call().is_err());
        let (mut connection, _) = listener.accept().unwrap();
        let mut buf = [0; 4096];
        assert!(connection.read(&mut buf).unwrap() > 0);
        job.cancel();
        assert!(request.join().unwrap());
        assert_eq!(connection.read(&mut buf).unwrap_or(0), 0, "the server sees it close");
    }

    #[test]
    fn what_a_finished_command_leaves_behind_ends_too() {
        let dir = folder("left");
        let output = run(sh("sleep 60 & echo $! >> $PIDS; echo answer").env("PIDS", dir.join("pids")), vec![], NO_LIMITS, &Job::default(), sign).unwrap();
        assert_eq!(output.stdout, "answer\n");
        assert!(!processes(&dir, 1).iter().any(Process::alive));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_that_is_still_coming_is_not_cut() {
        let output = go("(for i in 1 2 3 4 5 6 7 8; do sleep 0.3; echo $i; done) & exit 0", vec![], NO_LIMITS).unwrap();
        assert_eq!(output.stdout.lines().count(), 8);
        // Not for ever either.
        let limits = Limits { total: Duration::from_millis(500), ..NO_LIMITS };
        assert_eq!(go("(while :; do sleep 0.05; echo more; done) & exit 0", vec![], limits).unwrap_err(), Stop::TooLong);
    }

    /// In another process, because the signal is the same for all the tests.
    #[test]
    fn a_command_that_does_not_read_can_not_end_hushnote() {
        const CHILD: &str = "HUSHNOTE_TEST_RUN_SIGPIPE";
        if std::env::var_os(CHILD).is_some() {
            // SAFETY: as a failed `exec` leaves it.
            unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
            let output = go("exit 3", vec![b'a'; 3_000_000], NO_LIMITS).unwrap();
            assert_eq!(output.status.code(), Some(3));
            return;
        }
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["run::tests::a_command_that_does_not_read_can_not_end_hushnote", "--exact"])
            .env(CHILD, "1")
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
    }

    #[test]
    fn a_silent_command_is_stopped_but_a_slow_one_is_not() {
        let limits = Limits { silence: Duration::from_millis(1000), ..NO_LIMITS };
        let started = Instant::now();
        assert_eq!(go("sleep 60", vec![], limits).unwrap_err(), Stop::Silent);
        assert!(started.elapsed() < Duration::from_secs(5), "the silent command was not stopped promptly");
        let slow = go("for i in 1 2 3 4 5 6 7 8; do echo $i; sleep 0.2; done", vec![], limits).unwrap();
        assert_eq!(slow.stdout.lines().count(), 8);
    }

    thread_local! {
        static SKIP_FAMILY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub(super) fn skip_family() -> bool {
        SKIP_FAMILY.with(|skip| skip.get())
    }

    /// Looking the family up can fail (`pidfd_open`, `/proc`). The child and its group still
    /// have to get SIGKILL, or `wait` never returns on a command that ignores SIGTERM.
    #[test]
    fn a_command_is_killed_even_if_its_family_can_not_be_found() {
        let started = Instant::now();
        let stop = std::thread::spawn(|| {
            SKIP_FAMILY.with(|skip| skip.set(true));
            let limits = Limits { silence: Duration::from_millis(200), ..NO_LIMITS };
            go("trap '' TERM; while :; do sleep 0.05; done", vec![], limits)
        })
        .join()
        .unwrap();
        assert_eq!(stop.unwrap_err(), Stop::Silent);
        assert!(started.elapsed() < GRACE + Duration::from_secs(3), "waited {:?}", started.elapsed());
    }

    #[test]
    fn progress_does_not_go_on_for_ever() {
        let limits = Limits { total: Duration::from_millis(500), ..NO_LIMITS };
        assert_eq!(go("while :; do echo more; sleep 0.05; done", vec![], limits).unwrap_err(), Stop::TooLong);
    }

    #[test]
    fn retrying_is_not_progress() {
        let limits = Limits { retrying: Duration::from_millis(500), ..NO_LIMITS };
        assert_eq!(go("echo start; while :; do echo retry; sleep 0.1; done", vec![], limits).unwrap_err(), Stop::Retrying);
        assert_eq!(go("echo retry tomorrow; sleep 60", vec![], limits).unwrap_err(), Stop::Retrying);
        // The try that works may be silent for longer than that.
        assert_eq!(go("echo retry; sleep 1; echo done", vec![], limits).unwrap().stdout, "retry\ndone\n");
    }

    #[test]
    fn a_command_that_is_not_there_says_so() {
        let result = run(&mut Command::new("/nowhere/claude"), vec![], NO_LIMITS, &Job::default(), sign);
        assert!(matches!(result, Err(Stop::Failed(_))), "{result:?}");
    }

    /// The kernel looks at the thread that started the command: had it been a helper that ended
    /// first, the command would get a SIGTERM halfway.
    #[test]
    fn the_command_is_not_cut_by_a_thread_that_ends() {
        let running = std::thread::spawn(|| {
            // Its own threads (the input, the first output closed) end long before the command.
            std::thread::spawn(|| go("exec 2>&-; sleep 1; echo whole", vec![], NO_LIMITS)).join().unwrap()
        });
        let output = running.join().unwrap().unwrap();
        assert!(output.status.success(), "{}", output.status);
        assert_eq!(output.stdout, "whole\n");
    }

    /// Runs itself in another process, kills it as a crash would, and looks at the command.
    #[test]
    fn the_command_ends_when_hushnote_is_killed() {
        const DIR: &str = "HUSHNOTE_TEST_RUN_KILLED";
        if let Some(dir) = std::env::var_os(DIR) {
            let _ = run(sh("echo $$ >> $PIDS; exec sleep 60").env("PIDS", Path::new(&dir).join("pids")), vec![], NO_LIMITS, &Job::default(), sign);
            return;
        }
        let dir = folder("killed");
        let mut hushnote = Command::new(std::env::current_exe().unwrap())
            .args(["run::tests::the_command_ends_when_hushnote_is_killed", "--exact"])
            .env(DIR, &dir)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let command = processes(&dir, 1);
        assert_eq!(command.len(), 1);
        hushnote.kill().unwrap();
        hushnote.wait().unwrap();
        let started = Instant::now();
        while command[0].alive() {
            assert!(started.elapsed() < Duration::from_secs(5), "the command outlived Hushnote");
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Hushnote gone between fork and `prctl`: the command finds that its parent is another one.
    #[test]
    fn the_command_does_not_start_if_hushnote_died_before() {
        let dir = folder("gone");
        let mut cmd = sh("touch ran");
        cmd.current_dir(&dir);
        tie(&mut cmd, std::process::id() + 1);
        assert_eq!(cmd.status().unwrap().code(), Some(1));
        assert!(!dir.join("ran").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_number_that_is_now_another_process_is_not_ours() {
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let pid = child.id() as i32;
        let start = stat(pid).unwrap().start;
        assert!(Process::open(pid, start + 1).is_none());
        let held = Process::open(pid, start).unwrap();
        assert!(held.alive());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!held.alive());
        held.signal(libc::SIGKILL); // reaches nobody, whoever has the number now
        assert!(Process::open(pid, start).is_none());
    }
}
