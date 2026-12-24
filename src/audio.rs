//! Audio capture at 16 kHz mono f32: the microphone ("You") and the system audio ("Them") as
//! separate tracks, through PipeWire's `pw-record` (or `parec` as a fallback). Also reads WAV
//! files, for importing recordings and for tests.
//!
//! System capture follows Hex (`src/meeting/linux.rs`, MIT): `pw-record` with
//! `stream.capture.sink=true` records the monitor of the default output.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const RATE: u32 = 16_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Speaker {
    Me,
    Them,
    /// Audio imported from a file: we don't know who is speaking.
    Audio,
}

impl Speaker {
    pub fn name(self) -> &'static str {
        match self {
            Speaker::Me => "You",
            Speaker::Them => "Them",
            Speaker::Audio => "Audio",
        }
    }
    pub fn from_name(s: &str) -> Speaker {
        match s {
            "You" => Speaker::Me,
            "Them" => Speaker::Them,
            _ => Speaker::Audio,
        }
    }
}

/// A block of samples from one track.
pub struct Block {
    pub speaker: Speaker,
    pub pcm: Vec<f32>,
}

/// A capture that ended (no microphone, PipeWire restarted) is started again this often.
const RETRY: Duration = Duration::from_secs(2);
/// A working capture delivers a block every 100 ms, silent or not. After this long without one,
/// nothing is being recorded: `pw-record` stays open, waiting, when its device is unplugged.
const STALL: Duration = Duration::from_secs(3);
/// A shorter break is not worth a word, but the time it took still counts.
const BREAK: Duration = Duration::from_millis(500);

/// A muted microphone delivers blocks as usual, all of them exact zeros; the quietest room doesn't.
/// This long of nothing else is worth a word: longer than the silence some devices start with, and
/// early enough to unmute without losing the meeting.
const MUTED: Duration = Duration::from_secs(10);

/// What a track is delivering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Live,
    /// The microphone has sent exact zeros for [`MUTED`]. Never said of the system audio, which is
    /// zeros whenever nothing plays.
    Muted,
    /// No audio arrives at all.
    Lost,
}

/// Told when what a track delivers changes; it starts out [`Signal::Live`].
pub type Notice = Box<dyn Fn(Signal) + Send>;

/// A running capture; dropping it stops it.
pub struct Capture {
    /// The capture process, which changes when it has to be started again.
    child: Arc<Mutex<Option<Child>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Capture {
    pub fn stop(mut self) {
        self.shutdown();
    }
    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        end(&self.child);
        if let Some(t) = self.thread.take() {
            t.thread().unpark(); // it may be waiting to try again
            let _ = t.join();
        }
    }
}

/// Kills and reaps the process in `slot`, if any.
fn end(slot: &Mutex<Option<Child>>) {
    let Some(mut child) = slot.lock().unwrap().take() else { return };
    // The capture runs in its own process group: kill all of it, so a wrapper's children
    // can't keep the pipe open and leave the reader (and the transcript) waiting forever.
    if let Ok(pgid) = i32::try_from(child.id()) {
        // SAFETY: kill(2) with a negative pid only sends a signal to that process group.
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn has(cmd: &str) -> bool {
    Command::new("sh").arg("-c").arg(format!("command -v {cmd}")).stdout(Stdio::null()).status()
        .map(|s| s.success()).unwrap_or(false)
}

/// `pw-record` 1.3.81+ needs `--raw` to write headerless PCM to stdout; older versions reject
/// the flag and already write raw PCM. We read its `--help`, as Hex does.
fn pw_record_takes_raw() -> bool {
    Command::new("pw-record").arg("--help").output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("--raw") || String::from_utf8_lossy(&o.stderr).contains("--raw"))
        .unwrap_or(false)
}

/// The program that records `speaker`, with its arguments.
fn capture_command(speaker: Speaker) -> Result<Vec<&'static str>, String> {
    if has("pw-record") {
        let mut c = vec!["pw-record", "--rate", "16000", "--channels", "1", "--format", "s16"];
        if speaker == Speaker::Them {
            c.extend(["-P", "{ stream.capture.sink=true }"]);
        }
        if pw_record_takes_raw() {
            c.push("--raw");
        }
        c.push("-");
        return Ok(c);
    }
    if has("parec") {
        let mut c = vec!["parec", "--raw", "--format=s16le", "--rate=16000", "--channels=1", "--latency-msec=100"];
        if speaker == Speaker::Them {
            c.push("--device=@DEFAULT_MONITOR@");
        }
        return Ok(c);
    }
    Err("Found neither `pw-record` (PipeWire) nor `parec` to record audio. On Arch/Omarchy: `sudo pacman -S pipewire`.".into())
}

fn spawn(command: &[&str]) -> Result<(Child, ChildStdout), String> {
    let mut child = Command::new(command[0])
        .args(&command[1..])
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let out = child.stdout.take().ok_or("no stdout")?;
    Ok((child, out))
}

/// Whether `out` has something to read (or was closed) within `timeout`.
fn readable(out: &ChildStdout, timeout: Duration) -> bool {
    let mut fd = libc::pollfd { fd: out.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: one valid pollfd, on a descriptor that `out` keeps open.
    unsafe { libc::poll(&mut fd, 1, timeout.as_millis() as i32) != 0 }
}

/// Starts capturing one track; blocks (~100 ms) arrive on `tx`. A capture that ends or goes
/// quiet is reported through `notice` and picked up again on its own. So is a muted microphone.
pub fn start(speaker: Speaker, tx: Sender<Block>, notice: Notice) -> Result<Capture, String> {
    capture(speaker, capture_command(speaker)?, tx, notice, RETRY, STALL, MUTED)
}

fn capture(speaker: Speaker, command: Vec<&'static str>, tx: Sender<Block>, notice: Notice, retry: Duration, stall: Duration, muted: Duration) -> Result<Capture, String> {
    let (first, mut out) = spawn(&command).map_err(|e| format!("could not start capturing {}: {e}", speaker.name()))?;
    let child = Arc::new(Mutex::new(Some(first)));
    let stop = Arc::new(AtomicBool::new(false));
    let (slot, flag) = (child.clone(), stop.clone());
    let thread = std::thread::spawn(move || {
        let began = Instant::now();
        let mut sent = 0u64;
        let mut signal = Signal::Live;
        let mut zeros = 0; // samples in a row that were exactly zero, as they arrived
        let muted = (muted.as_secs_f64() * RATE as f64) as usize;
        let mut broken = false; // there was a break: what comes next does not follow what was sent
        let mut heard = began;
        let send = |pcm: Vec<f32>| tx.send(Block { speaker, pcm }).is_ok();
        let mut buf = vec![0u8; 3200]; // 100 ms of s16 mono at 16 kHz
        loop {
            let mut reader = PcmReader::default();
            while !flag.load(Ordering::Relaxed) {
                if !readable(&out, BREAK.min(stall)) {
                    broken = true;
                    if signal != Signal::Lost && heard.elapsed() >= stall {
                        signal = Signal::Lost;
                        zeros = 0;
                        notice(signal);
                    }
                    continue;
                }
                let n = match out.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let pcm = reader.push(&buf[..n]);
                if pcm.is_empty() {
                    continue;
                }
                heard = Instant::now();
                if broken {
                    // Positions in the track are times in the meeting: fill in what was missed.
                    let due = (began.elapsed().as_secs_f64() * RATE as f64) as u64;
                    let mut gap = due.saturating_sub(sent + pcm.len() as u64);
                    while gap > 0 {
                        let n = gap.min(RATE as u64);
                        if !send(vec![0.0; n as usize]) {
                            return;
                        }
                        sent += n;
                        gap -= n;
                    }
                    broken = false;
                }
                zeros = if pcm.iter().all(|&s| s == 0.0) { zeros + pcm.len() } else { 0 };
                let now = if speaker == Speaker::Me && zeros >= muted { Signal::Muted } else { Signal::Live };
                if signal != now {
                    signal = now;
                    notice(signal);
                }
                sent += pcm.len() as u64;
                if !send(pcm) {
                    return;
                }
            }
            // It ended on its own (or was stopped): try again until it works or is stopped.
            end(&slot);
            broken = true;
            zeros = 0;
            if !flag.load(Ordering::Relaxed) && signal != Signal::Lost {
                signal = Signal::Lost;
                notice(signal);
            }
            loop {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::park_timeout(retry);
                // Under the lock `shutdown` takes, so it can't miss the new process.
                let mut slot = slot.lock().unwrap();
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok((c, o)) = spawn(&command) {
                    *slot = Some(c);
                    out = o;
                    break;
                }
            }
        }
    });
    Ok(Capture { child, stop, thread: Some(thread) })
}

/// Turns s16le bytes into f32, skipping a WAV header if the program writes one.
#[derive(Default)]
pub struct PcmReader {
    header: Vec<u8>,
    header_done: bool,
    odd: Option<u8>,
}

impl PcmReader {
    pub fn push(&mut self, mut bytes: &[u8]) -> Vec<f32> {
        if !self.header_done {
            self.header.extend_from_slice(bytes);
            if self.header.len() < 44 {
                return Vec::new();
            }
            self.header_done = true;
            let data = std::mem::take(&mut self.header);
            let start = if data.starts_with(b"RIFF") {
                // Find the "data" chunk and skip its 8-byte header.
                data.windows(4).position(|w| w == b"data").map(|p| p + 8).unwrap_or(44)
            } else {
                0
            };
            return self.samples(&data[start.min(data.len())..]);
        }
        if bytes.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(bytes.len() / 2 + 1);
        if let Some(lo) = self.odd.take() {
            out.push(i16::from_le_bytes([lo, bytes[0]]) as f32 / 32768.0);
            bytes = &bytes[1..];
        }
        out.extend(self.samples(bytes));
        out
    }

    fn samples(&mut self, bytes: &[u8]) -> Vec<f32> {
        let mut chunks = bytes.chunks_exact(2);
        let out = chunks.by_ref().map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        self.odd = chunks.remainder().first().copied();
        out
    }
}

/// Reads a WAV (any rate, mono or stereo) as 16 kHz mono f32.
pub fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(Result::ok).collect(),
        hound::SampleFormat::Int => {
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().filter_map(Result::ok).map(|s| s as f32 / scale).collect()
        }
    };
    let mono: Vec<f32> = raw.chunks(channels).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect();
    Ok(resample(&mono, spec.sample_rate, RATE))
}

/// Linear resampling: good enough for speech.
pub fn resample(pcm: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || pcm.is_empty() {
        return pcm.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let n = (pcm.len() as f64 / ratio) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * ratio;
            let j = x as usize;
            let f = (x - j as f64) as f32;
            let a = pcm[j];
            let b = *pcm.get(j + 1).unwrap_or(&a);
            a + (b - a) * f
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_the_wav_header_and_joins_split_bytes() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend_from_slice(&[0u8; 20]);
        wav.extend_from_slice(b"data\0\0\0\0");
        wav.extend_from_slice(&16384i16.to_le_bytes());
        wav.extend_from_slice(&(-16384i16).to_le_bytes());
        let mut r = PcmReader::default();
        let mut out = r.push(&wav[..wav.len() - 1]);
        out.extend(r.push(&wav[wav.len() - 1..]));
        assert_eq!(out, vec![0.5, -0.5]);
    }

    #[test]
    fn raw_pcm_without_header() {
        let bytes: Vec<u8> = (0..30).flat_map(|_| 8192i16.to_le_bytes()).collect();
        let out = PcmReader::default().push(&bytes);
        assert_eq!(out.len(), 30);
        assert!(out.iter().all(|&s| s == 0.25));
    }

    const SHORT: Duration = Duration::from_millis(300);
    const WAIT: Duration = Duration::from_secs(20);

    /// Runs `script` as a capture with short waits, and returns it with its blocks and notices.
    fn fake(script: String, stall: Duration) -> (Capture, std::sync::mpsc::Receiver<Block>, std::sync::mpsc::Receiver<Signal>) {
        fake_track(Speaker::Me, script, stall, MUTED)
    }

    fn fake_track(speaker: Speaker, script: String, stall: Duration, muted: Duration) -> (Capture, std::sync::mpsc::Receiver<Block>, std::sync::mpsc::Receiver<Signal>) {
        let (tx, blocks) = std::sync::mpsc::channel();
        let (ntx, notices) = std::sync::mpsc::channel();
        let command = vec!["sh", "-c", &*script.leak()];
        let c = capture(speaker, command, tx, Box::new(move |signal| ntx.send(signal).unwrap_or(())), SHORT, stall, muted).unwrap();
        (c, blocks, notices)
    }

    #[test]
    fn a_capture_that_ends_is_reported_and_started_again_in_time() {
        // Like `pw-record` with no microphone: it exits at once until one is plugged in.
        let plugged = std::env::temp_dir().join(format!("hushnote-test-mic-{}", std::process::id()));
        let _ = std::fs::remove_file(&plugged);
        let began = Instant::now();
        let (c, blocks, notices) = fake(format!("[ -e '{}' ] || exit 1; exec tr '\\0' @ < /dev/zero", plugged.display()), SHORT);
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Lost), "nothing is being recorded");
        std::thread::sleep(Duration::from_millis(700));
        assert!(notices.try_recv().is_err(), "said once, not on every try");
        assert!(blocks.try_recv().is_err());
        let missed = began.elapsed();
        std::fs::write(&plugged, "").unwrap();
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Live), "it is back");
        let back = began.elapsed();
        // The missed time arrives first, so the sound is at its real time in the meeting.
        let mut at = 0;
        loop {
            let block = blocks.recv_timeout(WAIT).unwrap().pcm;
            match block.iter().position(|&s| s != 0.0) {
                Some(i) => break at += i,
                None => at += block.len(),
            }
        }
        let at = Duration::from_secs_f64(at as f64 / RATE as f64);
        assert!(at + Duration::from_millis(150) >= missed && at <= back, "{at:?}, plugged in at {missed:?}, back by {back:?}");
        c.stop();
        let _ = std::fs::remove_file(&plugged);
    }

    #[test]
    fn short_breaks_keep_the_time_without_a_word() {
        // Like a headset changing profile: too short to report, but the breaks would add up.
        let sound = "head -c 6400 /dev/zero | tr '\\0' @";
        let began = Instant::now();
        let (c, blocks, notices) = fake(format!("{sound}; sleep 0.9; {sound}; sleep 0.9; {sound}; exec sleep 60"), WAIT);
        let (mut heard, mut at) = (0, 0);
        while heard < 3 * 3200 {
            let block = blocks.recv_timeout(WAIT).unwrap().pcm;
            heard += block.iter().filter(|&&s| s != 0.0).count();
            at += block.len();
        }
        let (at, now) = (at as f64 / RATE as f64, began.elapsed().as_secs_f64());
        assert!(at >= 1.8 && at <= now + 0.2, "the last sound ends at {at} s, {now} s after the start");
        assert!(notices.try_recv().is_err());
        c.stop();
    }

    #[test]
    fn a_capture_that_goes_quiet_is_reported() {
        // Like `pw-record` when its device is unplugged: it stays open and sends nothing.
        let (c, blocks, notices) = fake("head -c 6400 /dev/zero; sleep 1; head -c 6400 /dev/zero; exec sleep 60".into(), SHORT);
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Lost));
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Live));
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Lost));
        let before = Instant::now();
        c.stop();
        assert!(before.elapsed() < Duration::from_secs(5), "stopping does not wait for it");
        let samples: usize = blocks.iter().map(|b| b.pcm.len()).sum();
        assert!(samples >= RATE as usize * 9 / 10, "the quiet second is filled in: {samples}");
    }

    #[test]
    fn stopping_while_waiting_to_try_again_returns() {
        let (c, _blocks, notices) = fake("exit 1".into(), SHORT);
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Lost));
        c.stop();
    }

    /// Shell that writes `tenths` of a second of the same byte: `\0` is exact silence, `@` is loud.
    fn play(tenths: usize, byte: &str) -> String {
        format!("head -c {} /dev/zero | tr '\\0' '{byte}'", tenths * 3200)
    }

    /// One second of exact zeros counts as muted here.
    const ZEROS: Duration = Duration::from_secs(1);

    #[test]
    fn a_microphone_muted_from_the_start_is_reported_until_sound_is_back() {
        let script = format!("{}; sleep 0.4; {}; exec sleep 60", play(12, "\\0"), play(2, "@"));
        let (c, _blocks, notices) = fake_track(Speaker::Me, script, WAIT, ZEROS);
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Muted));
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Live));
        c.stop();
        assert!(notices.try_recv().is_err(), "each said once");
    }

    #[test]
    fn a_microphone_muted_halfway_is_reported_after_enough_zeros_in_a_row() {
        let (sound, short, long) = (play(2, "@"), play(8, "\\0"), play(12, "\\0"));
        let (c, blocks, notices) = fake_track(Speaker::Me, format!("{sound}; {short}; {sound}; {short}; {sound}; {long}; exec sleep 60"), WAIT, ZEROS);
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Muted));
        c.stop();
        let samples: usize = blocks.iter().map(|b| b.pcm.len()).sum();
        assert!(samples >= RATE as usize * 32 / 10, "not in the shorter silences before: {samples}");
        assert!(notices.try_recv().is_err());
    }

    #[test]
    fn a_very_quiet_microphone_is_not_muted() {
        // One sample in a hundred at the smallest value there is, the rest zeros.
        let script = "{ printf 0; yes \"$(printf '%0199d')\"; } | head -c 200000 | tr '0\\n' '\\0\\001'; exec sleep 60";
        let (c, blocks, notices) = fake_track(Speaker::Me, script.into(), WAIT, ZEROS);
        let mut pcm = Vec::new();
        while pcm.len() < 100_000 {
            pcm.extend(blocks.recv_timeout(WAIT).unwrap().pcm);
        }
        c.stop();
        assert_eq!(pcm.iter().filter(|s| **s != 0.0).count(), 999, "nearly all of it is zeros");
        assert!(notices.try_recv().is_err());
    }

    #[test]
    fn silent_system_audio_is_not_muted() {
        let (c, blocks, notices) = fake_track(Speaker::Them, format!("{}; exec sleep 60", play(30, "\\0")), WAIT, ZEROS);
        let mut samples = 0;
        while samples < RATE as usize * 3 {
            samples += blocks.recv_timeout(WAIT).unwrap().pcm.len();
        }
        c.stop();
        assert!(notices.try_recv().is_err());
    }

    #[test]
    fn a_lost_microphone_is_not_taken_for_a_muted_one() {
        // Zeros, a break long enough to be filled in with more than `ZEROS`, and zeros again.
        let (c, blocks, notices) = fake_track(Speaker::Me, format!("{}; sleep 2; {0}; exec sleep 60", play(6, "\\0")), SHORT, ZEROS);
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Lost));
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Live), "back, and not muted because of the filling");
        assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Lost));
        c.stop();
        assert!(blocks.iter().map(|b| b.pcm.len()).sum::<usize>() >= RATE as usize * 2);

        // A muted microphone that is then unplugged is lost, whichever way its capture ends.
        for end in ["exec sleep 60", "exit 1"] {
            let (c, _blocks, notices) = fake_track(Speaker::Me, format!("{}; sleep 0.1; {end}", play(12, "\\0")), SHORT, ZEROS);
            assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Muted));
            assert_eq!(notices.recv_timeout(WAIT), Ok(Signal::Lost));
            c.stop();
        }
    }

    #[test]
    fn resamples_to_16k() {
        let pcm = vec![0.0; 48_000];
        assert_eq!(resample(&pcm, 48_000, 16_000).len(), 16_000);
    }
}
