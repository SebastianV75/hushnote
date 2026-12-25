//! The speech models Hushnote can download in one click: the exact files Hex pins (same
//! repositories, revisions and sha256), plus Silero VAD, which comes with every model.
//! Downloads resume from a `.part` file, which only an answer that is the model may change, and are
//! checked before they are renamed into place.

use crate::config;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

/// How long a download waits for the connection to give any sign of life. It counts from the
/// last bytes received, so a slow connection that keeps going is never cut.
const STALL: Duration = Duration::from_secs(30);
/// How often a waiting download looks at whether it was canceled.
const CANCEL_CHECK: Duration = Duration::from_millis(100);
const HOST: &str = "https://huggingface.co";
const CANCELED: &str = "Download canceled.";

pub struct Artifact {
    pub name: &'static str,
    /// What it is good for, for the picker.
    pub note: &'static str,
    pub repo: &'static str,
    pub rev: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub const PARAKEET_V3: Artifact = Artifact {
    name: "Parakeet v3",
    note: "25 European languages, incl. Spanish",
    repo: "handy-computer/parakeet-tdt-0.6b-v3-gguf",
    rev: "85ac09ea12fc4b1112fa76810059364bc6adc9de",
    file: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
    sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
    bytes: 739_508_576,
};

/// Hex's pick for English: more accurate on it than v3.
pub const PARAKEET_EN: Artifact = Artifact {
    name: "Parakeet English",
    note: "English only, the most accurate for it",
    repo: "handy-computer/parakeet-unified-en-0.6b-gguf",
    rev: "7e948f21b7bdbac698d3318db9d350f1096f3b6c",
    file: "parakeet-unified-en-0.6b-Q8_0.gguf",
    sha256: "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795",
    bytes: 731_357_568,
};

/// The models the app offers, one per language it supports for now. (Whisper large-v3-turbo,
/// Hex's pick for other languages, stays in `scripts/download-model.sh`.)
pub const SPEECH: [Artifact; 2] = [PARAKEET_V3, PARAKEET_EN];

/// The languages the app offers, with the model each one uses, as Hex recommends: Parakeet
/// Unified English for English, Parakeet v3 for Spanish.
pub const LANGUAGES: [(&str, &str); 2] = [("es", "Spanish"), ("en", "English")];

pub fn for_language(code: &str) -> &'static Artifact {
    if code == "en" { &PARAKEET_EN } else { &PARAKEET_V3 }
}

pub const VAD: Artifact = Artifact {
    name: "Silero VAD",
    note: "skips audio without speech",
    repo: "handy-computer/silero-vad-v6.2-gguf",
    rev: "a9b2d61c20ae4ddf3644edb34969e8185a485448",
    file: crate::vad::FILE,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
    bytes: 1_241_056,
};

pub fn dir() -> PathBuf {
    config::data_dir().join("models")
}

impl Artifact {
    pub fn path(&self) -> PathBuf {
        dir().join(self.file)
    }

    /// Downloaded (checked by size; the checksum was checked when it was downloaded).
    pub fn installed(&self) -> bool {
        self.installed_in(&dir())
    }

    fn installed_in(&self, dir: &Path) -> bool {
        std::fs::metadata(dir.join(self.file)).is_ok_and(|m| m.len() == self.bytes)
    }

    fn url(&self, host: &str) -> String {
        format!("{host}/{}/resolve/{}/{}", self.repo, self.rev, self.file)
    }

    /// Downloads the file, resuming a partial download, and checks its sha256. `progress`
    /// gets the bytes so far and the total. Returns early with an error if `cancel` is set.
    pub fn download(&self, cancel: &AtomicBool, progress: impl FnMut(u64, u64)) -> Result<PathBuf, String> {
        self.download_with(&VAD, HOST, &dir(), cancel, progress)
    }

    /// [`Artifact::download`] from `host` to `dir`, with `detector` as the voice detector. It goes
    /// first: the app offers the download only while the model is missing, so a download canceled
    /// after the model would leave no way to get the detector.
    fn download_with(
        &self,
        detector: &Artifact,
        host: &str,
        dir: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(u64, u64),
    ) -> Result<PathBuf, String> {
        let dest = dir.join(self.file);
        if self.installed_in(dir) {
            return Ok(dest);
        }
        if self.file != detector.file && !detector.installed_in(dir) {
            let result = detector.fetch(&detector.url(host), &dir.join(detector.file), STALL, free_space, cancel, |_, _| {});
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCELED.into());
            }
            // Recording works without the detector, so its failure doesn't hold up the model.
            if let Err(e) = result {
                eprintln!("{}: {e}", detector.name);
            }
        }
        self.fetch(&self.url(host), &dest, STALL, free_space, cancel, progress)?;
        Ok(dest)
    }

    /// [`Artifact::download`] from `url` to `dest`. The partial file stays when it fails, for the
    /// next try, unless it is complete and its checksum is wrong.
    fn fetch(
        &self,
        url: &str,
        dest: &Path,
        stall: Duration,
        free_space: fn(&Path) -> Option<u64>,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<(), String> {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.into());
        }
        let folder = dest.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder).map_err(|e| self.disk_error(e, folder, self.bytes))?;
        let part = dest.with_extension("gguf.part");
        let mut have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if have > self.bytes {
            let _ = std::fs::remove_file(&part);
            have = 0;
        }
        let missing = self.bytes - have;
        if let Some(free) = free_space(folder).filter(|free| *free < missing) {
            return Err(format!(
                "Not enough disk space: {} needs {}{} and only {} is free. Free some space and try again.",
                self.name,
                megabytes(missing),
                if have > 0 { " more" } else { "" },
                megabytes(free)
            ));
        }
        if have < self.bytes {
            let messages = receive(url, have, self, stall);
            let Some(Message::Start { resumed }) = next(&messages, cancel)? else {
                return Err("Download interrupted. Try again to resume it.".into());
            };
            if !resumed {
                have = 0; // the server ignored the range: start over
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(have > 0)
                .truncate(have == 0)
                .open(&part)
                .map_err(|e| self.disk_error(e, &part, self.bytes - have))?;
            while let Some(message) = next(&messages, cancel)? {
                let Message::Data(data) = message else { continue };
                file.write_all(&data).map_err(|e| self.disk_error(e, &part, self.bytes.saturating_sub(have)))?;
                have += data.len() as u64;
                progress(have, self.bytes);
            }
            if have < self.bytes {
                return Err("Download interrupted: the connection was closed early. Try again to resume it.".into());
            }
        }
        if sha256_unless(&part, cancel)? != self.sha256 {
            let _ = std::fs::remove_file(&part);
            return Err(format!("{} came out corrupted; it was deleted. Try again.", self.name));
        }
        std::fs::rename(&part, dest).map_err(|e| e.to_string())
    }

    /// What to tell the person when `path` can't be written with `missing` bytes to go.
    fn disk_error(&self, e: std::io::Error, path: &Path, missing: u64) -> String {
        match e.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => format!(
                "The disk is full: {} still needs {}. Free some space and try again to resume the download.",
                self.name,
                megabytes(missing)
            ),
            _ => format!("{}: {e}", path.display()),
        }
    }
}

/// What the connection's thread tells the download.
enum Message {
    /// The server answered with the model; `resumed` if it goes on from where the partial file ends.
    Start { resumed: bool },
    Data(Vec<u8>),
}

/// Asks for `url` from byte `have` on, in a thread of its own: connecting and reading block, and
/// the download has to answer Cancel meanwhile. The thread never touches the file, so one left
/// behind by a canceled download can't get in the way of the next; it ends within `stall`.
fn receive(url: &str, have: u64, model: &Artifact, stall: Duration) -> Receiver<Result<Message, String>> {
    let (tx, rx) = sync_channel(4);
    let (url, name, bytes) = (url.to_string(), model.name, model.bytes);
    std::thread::spawn(move || {
        if let Err(e) = send_all(&url, have, name, bytes, stall, &tx) {
            let _ = tx.send(Err(e));
        }
    });
    rx
}

/// Says [`Message::Start`], which lets the partial file be touched, only once the answer is known to
/// be the model: it has its size (`bytes`) and, if sent from the beginning, starts like one.
fn send_all(
    url: &str,
    have: u64,
    name: &str,
    bytes: u64,
    stall: Duration,
    tx: &SyncSender<Result<Message, String>>,
) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_resolve(Some(stall))
        .timeout_connect(Some(stall))
        .timeout_per_read(Some(stall))
        .timeout_per_write(Some(stall))
        .build()
        .into();
    // Not compressed: the length has to be the file's.
    let mut request = agent.get(url).header("Accept-Encoding", "identity");
    if have > 0 {
        request = request.header("Range", &format!("bytes={have}-"));
    }
    let something_else = || {
        let kept = if have > 0 { " What was already downloaded is kept." } else { "" };
        format!("huggingface.co sent something that isn't {name}.{kept} Try again later.")
    };
    let response = request.call().map_err(|e| match e {
        ureq::Error::Timeout(_) => "huggingface.co isn't answering. Check your connection and try again.".to_string(),
        ureq::Error::StatusCode(416) => something_else(),
        e => format!("Couldn't reach huggingface.co: {e}"),
    })?;
    let resumed = match response.status().as_u16() {
        206 if have > 0 => true,
        200 => false,
        _ => return Err(something_else()),
    };
    let expected = if resumed { bytes - have } else { bytes };
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    let right_length = header("content-length").is_none_or(|n| n == expected.to_string());
    let right_size = right_length
        && (!resumed
            || header("content-range")
                .is_some_and(|r| r.eq_ignore_ascii_case(&format!("bytes {have}-{}/{bytes}", bytes.saturating_sub(1)))));
    if !right_size {
        return Err(something_else());
    }
    let mut body = response.into_body().into_with_config().limit(expected).reader();
    let interrupted = |e: std::io::Error| match ureq::Error::from(e) {
        ureq::Error::Timeout(_) => "The download stopped: huggingface.co went quiet. Try again to resume it.".to_string(),
        ureq::Error::BodyExceedsLimit(_) => something_else(),
        e => format!("Download interrupted ({e}). Try again to resume it."),
    };
    // Some proxies leave the length out, so an answer from the beginning also has to start as
    // every model does.
    let mut start = Vec::new();
    if !resumed {
        body.by_ref().take(4).read_to_end(&mut start).map_err(interrupted)?;
        if start != b"GGUF" {
            return Err(something_else());
        }
    }
    if tx.send(Ok(Message::Start { resumed })).is_err() || tx.send(Ok(Message::Data(start))).is_err() {
        return Ok(()); // canceled
    }
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = body.read(&mut buf).map_err(interrupted)?;
        if n == 0 || tx.send(Ok(Message::Data(buf[..n].to_vec()))).is_err() {
            return Ok(());
        }
    }
}

/// The next message, or None at the end. An error as soon as `cancel` is set.
fn next(messages: &Receiver<Result<Message, String>>, cancel: &AtomicBool) -> Result<Option<Message>, String> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.into());
        }
        match messages.recv_timeout(CANCEL_CHECK) {
            Ok(message) => return message.map(Some),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}

/// The bytes this user can still write in `folder`'s disk, or None if the system doesn't say.
fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs is plain numbers, so all zeros is a valid value.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` ends in NUL and `stat` is ours; both outlive the call.
    let ok = unsafe { libc::statvfs(path.as_ptr(), &mut stat) } == 0;
    // Some network and FUSE folders answer with zeros instead of an error.
    (ok && stat.f_blocks > 0).then(|| (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

/// The artifact for a configured model path, if it is one of the catalog's.
pub fn for_path(path: &std::path::Path) -> Option<&'static Artifact> {
    let file = path.file_name()?.to_str()?;
    SPEECH.iter().find(|a| a.file == file)
}

/// Whether the model at `path` can be used: one of the catalog's must have its full size (a
/// copy cut short by a full disk doesn't load), any other just has to be there.
pub fn ready(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| for_path(path).is_none_or(|a| m.len() == a.bytes))
}

pub fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    sha256_unless(path, &AtomicBool::new(false))
}

/// [`sha256_file`], which takes seconds for a whole model, until `cancel` is set.
fn sha256_unless(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.into());
        }
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// "312 MB", "1.2 MB".
pub fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb < 10.0 { format!("{mb:.1} MB") } else { format!("{mb:.0} MB") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_paths_are_recognised() {
        assert_eq!(for_path(&PARAKEET_V3.path()).map(|a| a.name), Some("Parakeet v3"));
        assert!(for_path(std::path::Path::new("/x/custom.gguf")).is_none());
        assert_eq!(megabytes(VAD.bytes), "1.2 MB");
        assert_eq!(megabytes(PARAKEET_V3.bytes), "740 MB");
        assert_eq!(for_language("en").name, "Parakeet English");
        assert_eq!(for_language("es").name, "Parakeet v3");
    }

    #[test]
    fn a_model_cut_short_is_not_ready() {
        let dir = std::env::temp_dir().join(format!("hushnote-test-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cut, custom) = (dir.join(PARAKEET_V3.file), dir.join("custom.gguf"));
        assert!(!ready(&cut), "missing");
        std::fs::write(&cut, "GGUF").unwrap();
        std::fs::write(&custom, "GGUF").unwrap();
        assert!(!ready(&cut));
        assert!(ready(&custom), "a model of the user's own is trusted");
        std::fs::File::options().write(true).open(&cut).unwrap().set_len(PARAKEET_V3.bytes).unwrap(); // sparse
        assert!(ready(&cut));
        let _ = std::fs::remove_dir_all(&dir);
    }

    const LONG: Duration = Duration::from_secs(20);
    const SHORT: Duration = Duration::from_millis(400);

    /// How the fake server treats one connection. By default it sends the whole file.
    #[derive(Clone, Copy)]
    struct Reply {
        /// Sends the response headers at all.
        answers: bool,
        /// Honors `Range`.
        resumes: bool,
        /// Says how long the body is.
        length: bool,
        /// Body bytes it sends before it closes or goes silent.
        sends: usize,
        /// Goes silent instead of closing. For 3 s, so a download without a limit fails its
        /// test instead of hanging it.
        silent: bool,
        /// Pieces the body goes in, and the pause after each.
        pieces: (usize, Duration),
        /// Answers a `Range` with a 206 starting at this byte instead of the one asked for.
        range_from: Option<usize>,
        /// Sends this HTTP status line instead of 200/206.
        status: Option<&'static str>,
        /// Has this instead of the model.
        other: Option<&'static [u8]>,
    }

    const ALL: Reply = Reply {
        answers: true,
        resumes: true,
        length: true,
        sends: usize::MAX,
        silent: false,
        pieces: (1, Duration::ZERO),
        range_from: None,
        status: None,
        other: None,
    };

    /// An error page sent as if all went well.
    const PAGE: Reply = Reply { resumes: false, other: Some(b"<html><body>Too many requests</body></html>"), ..ALL };

    impl Reply {
        fn serve(self, mut socket: std::net::TcpStream, body: &[u8], seen: &std::sync::Mutex<Vec<String>>) {
            use std::io::{BufRead, BufReader};
            let mut range = String::new();
            for line in BufReader::new(&socket).lines().map_while(Result::ok).take_while(|l| !l.is_empty()) {
                if let Some(asked) = line.to_lowercase().strip_prefix("range: ") {
                    range = asked.to_string();
                }
            }
            let from = range.strip_prefix("bytes=").and_then(|r| r.strip_suffix('-')?.parse().ok());
            seen.lock().unwrap().push(range);
            let asked: usize = from.filter(|_| self.resumes).unwrap_or(0);
            let from = if self.status.is_some() { 0 } else { self.range_from.unwrap_or(asked) };
            let body = self.other.unwrap_or(body);
            if self.answers {
                let total = body.len();
                let status = if let Some(status) = self.status {
                    status.to_string()
                } else if asked > 0 || self.range_from.is_some() {
                    format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{total}", total - 1)
                } else {
                    "200 OK".to_string()
                };
                let length = if self.length { format!("Content-Length: {}\r\n", body.len() - from) } else { String::new() };
                let _ = write!(socket, "HTTP/1.1 {status}\r\n{length}Connection: close\r\n\r\n");
                let rest = &body[from..];
                let rest = &rest[..self.sends.min(rest.len())];
                for piece in rest.chunks(rest.len().div_ceil(self.pieces.0).max(1)) {
                    let _ = socket.write_all(piece);
                    std::thread::sleep(self.pieces.1);
                }
            }
            if self.silent {
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    }

    /// A made-up model file. One of another length starts the same.
    fn gguf(len: u32) -> Vec<u8> {
        b"GGUF".iter().copied().chain((4..len).map(|i| (i * 7 % 251) as u8)).collect()
    }

    /// A model that isn't in the catalog, a folder of its own and a server that has it.
    struct Fake {
        artifact: Artifact,
        data: Vec<u8>,
        url: String,
        dir: PathBuf,
        /// The `Range` of each request it got, or "".
        ranges: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl Fake {
        /// Answers one connection with each reply, in order.
        fn new(name: &str, replies: &[Reply]) -> Fake {
            use sha2::{Digest, Sha256};
            let data = gguf(300_000);
            let sha: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
            let artifact = Artifact { name: "Fake", bytes: data.len() as u64, sha256: sha.leak(), ..VAD };
            let dir = std::env::temp_dir().join(format!("hushnote-test-fetch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/model", listener.local_addr().unwrap());
            let ranges = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let (body, seen, replies) = (data.clone(), ranges.clone(), replies.to_vec());
            std::thread::spawn(move || {
                for reply in replies {
                    let (socket, _) = listener.accept().unwrap();
                    let (body, seen) = (body.clone(), seen.clone());
                    // Apart, so a silent connection doesn't hold up the next one.
                    std::thread::spawn(move || reply.serve(socket, &body, &seen));
                }
            });
            Fake { artifact, data, url, dir, ranges }
        }

        fn dest(&self) -> PathBuf {
            self.dir.join("fake.gguf")
        }

        fn part(&self) -> PathBuf {
            self.dir.join("fake.gguf.part")
        }

        fn part_len(&self) -> u64 {
            std::fs::metadata(self.part()).map_or(0, |m| m.len())
        }

        fn fetch(&self, stall: Duration, free: fn(&Path) -> Option<u64>) -> Result<(), String> {
            self.artifact.fetch(&self.url, &self.dest(), stall, free, &AtomicBool::new(false), |_, _| {})
        }

        /// The error of a download canceled after 300 ms, and how long Cancel took.
        fn cancel(&self) -> (String, Duration) {
            let cancel = AtomicBool::new(false);
            std::thread::scope(|scope| {
                let pressed = scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(300));
                    cancel.store(true, Ordering::Relaxed);
                    std::time::Instant::now()
                });
                let result = self.artifact.fetch(&self.url, &self.dest(), LONG, |_| None, &cancel, |_, _| {});
                let answered = std::time::Instant::now();
                (result.unwrap_err(), answered - pressed.join().unwrap())
            })
        }

        /// Downloads the first part, gets `reply` when it goes on, and checks that the first part
        /// is still there and that the next try finishes from it.
        fn assert_kept(name: &str, reply: Reply) {
            let fake = Fake::new(name, &[Reply { sends: 100_000, ..ALL }, reply, ALL]);
            fake.fetch(LONG, |_| None).unwrap_err();
            let error = fake.fetch(LONG, |_| None).unwrap_err();
            assert!(std::fs::read(fake.part()).unwrap() == fake.data[..100_000], "what came before is kept, untouched");
            assert_eq!(error, "huggingface.co sent something that isn't Fake. What was already downloaded is kept. Try again later.");
            assert!(!fake.dest().exists());
            fake.fetch(LONG, |_| None).unwrap();
            assert_eq!(*fake.ranges.lock().unwrap(), ["", "bytes=100000-", "bytes=100000-"]);
            fake.assert_complete();
        }

        /// The model with a detector of its own, from the fake server.
        fn download_with_detector(&self, cancel: &AtomicBool) -> Result<PathBuf, String> {
            let host = self.url.strip_suffix("/model").unwrap();
            let detector = Artifact { file: "detector.gguf", ..self.artifact };
            Artifact { file: "fake.gguf", ..self.artifact }.download_with(&detector, host, &self.dir, cancel, |_, _| {})
        }

        fn assert_complete(&self) {
            assert!(std::fs::read(self.dest()).unwrap() == self.data, "the model is the server's, byte for byte");
            assert!(!self.part().exists());
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_stalled_download_gives_up_and_resumes() {
        let fake = Fake::new("stall", &[Reply { sends: 100_000, silent: true, ..ALL }, ALL]);
        let start = std::time::Instant::now();
        let error = fake.fetch(SHORT, |_| None).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
        assert!(error.contains("went quiet") && error.contains("resume"), "{error}");
        assert_eq!(fake.part_len(), 100_000, "what came is kept");
        assert!(!fake.dest().exists());
        fake.fetch(SHORT, |_| None).unwrap();
        assert_eq!(*fake.ranges.lock().unwrap(), ["", "bytes=100000-"]);
        fake.assert_complete();
    }

    #[test]
    fn a_server_that_never_answers_gives_up() {
        let fake = Fake::new("mute", &[Reply { answers: false, silent: true, ..ALL }]);
        let start = std::time::Instant::now();
        let error = fake.fetch(SHORT, |_| None).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
        assert!(error.contains("isn't answering"), "{error}");
    }

    #[test]
    fn a_slow_download_that_keeps_going_is_not_cut() {
        let fake = Fake::new("slow", &[Reply { pieces: (12, Duration::from_millis(100)), ..ALL }]);
        let start = std::time::Instant::now();
        fake.fetch(SHORT, |_| None).unwrap();
        assert!(start.elapsed() > SHORT * 2, "it has to last longer than the limit to prove anything");
        fake.assert_complete();
    }

    #[test]
    fn cancel_answers_while_the_connection_is_stalled() {
        let fake = Fake::new("cancel", &[Reply { sends: 100_000, silent: true, ..ALL }]);
        let (error, took) = fake.cancel();
        assert_eq!(error, CANCELED);
        assert!(took < Duration::from_secs(1), "took {took:?}");
        assert_eq!(fake.part_len(), 100_000, "what came is kept");
    }

    #[test]
    fn cancel_answers_before_the_server_does() {
        let fake = Fake::new("cancel-mute", &[Reply { answers: false, silent: true, ..ALL }]);
        let (error, took) = fake.cancel();
        assert_eq!(error, CANCELED);
        assert!(took < Duration::from_secs(1), "took {took:?}");
    }

    #[test]
    fn cancel_answers_while_the_checksum_is_checked() {
        let fake = Fake::new("cancel-sum", &[]);
        std::fs::write(fake.part(), &fake.data).unwrap();
        let canceled = AtomicBool::new(true);
        let error = fake.artifact.fetch(&fake.url, &fake.dest(), LONG, |_| None, &canceled, |_, _| {}).unwrap_err();
        assert_eq!(error, CANCELED);
        assert!(!fake.dest().exists());
        fake.fetch(LONG, |_| None).unwrap(); // the next try has nothing left to download
        fake.assert_complete();
    }

    #[test]
    fn a_download_cut_halfway_is_never_the_model() {
        // Without a length, the end of the connection looks like the end of the file.
        let cut = Reply { sends: 100_000, length: false, ..ALL };
        let fake = Fake::new("cut", &[cut, Reply { sends: 50_000, ..ALL }, Reply { resumes: false, ..ALL }]);
        for kept in [100_000, 150_000] {
            let error = fake.fetch(LONG, |_| None).unwrap_err();
            assert!(error.contains("interrupted") && error.contains("resume"), "{error}");
            assert_eq!(fake.part_len(), kept, "what came is kept");
            assert!(!fake.dest().exists());
        }
        fake.fetch(LONG, |_| None).unwrap(); // this time the server ignores the range
        assert_eq!(*fake.ranges.lock().unwrap(), ["", "bytes=100000-", "bytes=150000-"]);
        fake.assert_complete();
    }

    #[test]
    fn a_corrupted_download_is_never_the_model() {
        let fake = Fake::new("corrupted", &[ALL]);
        std::fs::write(fake.part(), [0; 1000]).unwrap();
        let error = fake.fetch(LONG, |_| None).unwrap_err();
        assert!(error.contains("corrupted"), "{error}");
        assert!(!fake.dest().exists() && !fake.part().exists());
    }

    #[test]
    fn an_error_page_leaves_the_partial_file_alone() {
        Fake::assert_kept("page", PAGE);
    }

    #[test]
    fn an_error_page_without_a_length_leaves_the_partial_file_alone() {
        Fake::assert_kept("page-chunked", Reply { length: false, ..PAGE });
    }

    #[test]
    fn a_whole_file_of_another_size_leaves_the_partial_file_alone() {
        Fake::assert_kept("other-whole", Reply { resumes: false, other: Some(gguf(200_000).leak()), ..ALL });
    }

    #[test]
    fn the_rest_of_a_file_of_another_size_leaves_the_partial_file_alone() {
        Fake::assert_kept("other-rest", Reply { other: Some(gguf(310_000).leak()), ..ALL });
    }

    #[test]
    fn a_rest_that_starts_elsewhere_leaves_the_partial_file_alone() {
        Fake::assert_kept("elsewhere-zero", Reply { range_from: Some(0), ..ALL });
        Fake::assert_kept("elsewhere-mid", Reply { range_from: Some(50_000), ..ALL });
    }

    #[test]
    fn a_416_leaves_the_partial_file_alone() {
        Fake::assert_kept("range-416", Reply { status: Some("416 Range Not Satisfiable"), other: Some(b""), ..ALL });
    }

    #[test]
    fn a_206_without_a_range_is_rejected() {
        let html = vec![b'<'; 300_000].leak();
        let fake = Fake::new("unexpected-206", &[Reply { range_from: Some(0), other: Some(html), ..ALL }, ALL]);
        let error = fake.fetch(LONG, |_| None).unwrap_err();
        assert_eq!(error, "huggingface.co sent something that isn't Fake. Try again later.");
        assert!(!fake.part().exists());
        fake.fetch(LONG, |_| None).unwrap();
        fake.assert_complete();
    }

    #[test]
    fn an_oversized_partial_file_checks_space_and_starts_over() {
        let fake = Fake::new("oversized", &[ALL]);
        std::fs::write(fake.part(), gguf(310_000)).unwrap();
        let error = fake.fetch(LONG, |_| Some(200_000)).unwrap_err();
        assert_eq!(error, "Not enough disk space: Fake needs 0.3 MB and only 0.2 MB is free. Free some space and try again.");
        assert!(!fake.part().exists(), "the oversized file was removed");
        assert!(fake.ranges.lock().unwrap().is_empty(), "nothing was asked for");
        fake.fetch(LONG, |_| Some(300_000)).unwrap();
        assert_eq!(*fake.ranges.lock().unwrap(), [""]);
        fake.assert_complete();
    }

    #[test]
    fn canceling_before_the_model_starts_sends_no_request() {
        let fake = Fake::new("cancel-between", &[ALL]);
        std::fs::write(fake.dir.join("detector.gguf"), &fake.data).unwrap();
        let error = fake.download_with_detector(&AtomicBool::new(true)).unwrap_err();
        assert_eq!(error, CANCELED);
        assert!(!fake.dest().exists());
        assert!(fake.ranges.lock().unwrap().is_empty());
    }

    #[test]
    fn an_error_page_is_never_the_start_of_the_model() {
        let fake = Fake::new("page-first", &[PAGE, Reply { length: false, ..PAGE }, ALL]);
        for _ in 0..2 {
            let error = fake.fetch(LONG, |_| None).unwrap_err();
            assert!(!fake.part().exists(), "the next try would go on from the page");
            assert_eq!(error, "huggingface.co sent something that isn't Fake. Try again later.");
        }
        fake.fetch(LONG, |_| None).unwrap();
        fake.assert_complete();
    }

    /// The app offers the download while the model is missing, so the model has to be the last
    /// to arrive: canceled at any point, the button is still there to get what is missing.
    #[test]
    fn canceling_the_detector_leaves_the_download_on_offer() {
        // Canceled during the first file, and then during the second.
        for before in 0..2 {
            let stall = Reply { sends: 100_000, silent: true, ..ALL };
            let replies = [&vec![ALL; before][..], &[stall, ALL, ALL]].concat();
            let fake = Fake::new(&format!("detector-{before}"), &replies);
            let cancel = AtomicBool::new(false);
            let error = std::thread::scope(|scope| {
                scope.spawn(|| {
                    while fake.ranges.lock().unwrap().len() <= before {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    std::thread::sleep(Duration::from_millis(200)); // let its first part arrive
                    cancel.store(true, Ordering::Relaxed);
                });
                fake.download_with_detector(&cancel).unwrap_err()
            });
            assert_eq!(error, CANCELED);
            assert!(!fake.dest().exists(), "the app would say Ready and take the button away");
            fake.download_with_detector(&AtomicBool::new(false)).unwrap();
            assert!(std::fs::read(fake.dir.join("detector.gguf")).unwrap() == fake.data);
            fake.assert_complete();
        }
    }

    #[test]
    fn a_detector_that_fails_does_not_hold_up_the_model() {
        let fake = Fake::new("detector-fails", &[PAGE, ALL]);
        fake.download_with_detector(&AtomicBool::new(false)).unwrap();
        assert!(!fake.dir.join("detector.gguf").exists());
        fake.assert_complete();
    }

    #[test]
    fn missing_space_is_said_before_downloading() {
        let fake = Fake::new("space", &[ALL]);
        let error = fake.fetch(LONG, |_| Some(200_000)).unwrap_err();
        assert_eq!(error, "Not enough disk space: Fake needs 0.3 MB and only 0.2 MB is free. Free some space and try again.");
        assert!(fake.ranges.lock().unwrap().is_empty(), "nothing was asked for");
        // With part of it there, only the rest has to fit.
        std::fs::write(fake.part(), &fake.data[..60_000]).unwrap();
        let error = fake.fetch(LONG, |_| Some(100_000)).unwrap_err();
        assert!(error.contains("Fake needs 0.2 MB more and only 0.1 MB is free"), "{error}");
        fake.fetch(LONG, |_| Some(240_000)).unwrap();
        fake.assert_complete();
    }

    #[test]
    fn a_disk_that_fills_up_halfway_says_so() {
        let fake = Fake::new("full", &[ALL]);
        std::os::unix::fs::symlink("/dev/full", fake.part()).unwrap(); // every write fails: no space left
        let error = fake.fetch(LONG, |_| None).unwrap_err();
        assert_eq!(error, "The disk is full: Fake still needs 0.3 MB. Free some space and try again to resume the download.");
        assert!(!fake.dest().exists());
    }

    #[test]
    fn free_space_is_known_or_unknown_but_never_wrong() {
        assert!(free_space(&std::env::temp_dir()).is_some());
        assert_eq!(free_space(Path::new("/nonexistent/folder")), None);
    }

    /// Downloads Silero VAD (1.2 MB) into a scratch data dir, interrupted once and resumed.
    /// `cargo test download -- --ignored`
    #[test]
    #[ignore = "uses the network"]
    fn download_resumes_and_checks_the_checksum() {
        let tmp = std::env::temp_dir().join(format!("hushnote-dl-{}", std::process::id()));
        // SAFETY: the test sets the variable before any thread reads it.
        unsafe { std::env::set_var("XDG_DATA_HOME", &tmp) };
        let cancel = AtomicBool::new(false);
        let err = VAD.download(&cancel, |have, _| {
            if have > 300_000 {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert!(err.is_err(), "the first try is canceled");
        let part = VAD.path().with_extension("gguf.part");
        let partial = std::fs::metadata(&part).unwrap().len();
        assert!(partial > 0 && partial < VAD.bytes);
        let cancel = AtomicBool::new(false);
        let mut first = None;
        let path = VAD.download(&cancel, |have, _| {
            first.get_or_insert(have);
        })
        .unwrap();
        assert!(first.unwrap() > partial, "it resumed instead of starting over");
        assert!(VAD.installed() && path.exists() && !part.exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
