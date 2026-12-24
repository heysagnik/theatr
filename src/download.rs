//! The files the app needs, and a resumable, verified way to fetch them.
//! Transfer is Windows' own curl.exe; unpacking is its tar.exe.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{app_win, config, platform, settings};

/// Where a file ends up.
#[derive(Clone)]
pub enum Kind {
    /// Kept as it is, at this path under the models folder.
    File(String),
    /// An archive unpacked into the engine folder; `marker` proves it happened.
    Engine { marker: String },
    /// One member of a zip-style archive, moved to `to` under the models folder.
    Member { member: String, to: String },
}

#[derive(Clone)]
pub struct Item {
    pub url: String,
    pub size: u64,
    pub sha: String,
    pub kind: Kind,
}

#[derive(Clone)]
pub struct Group {
    pub name: &'static str, // beside its licence
    pub licence: &'static str,
    pub items: Vec<Item>,
}

impl Group {
    pub fn size(&self) -> u64 {
        self.items.iter().map(|i| i.size).sum()
    }
    pub fn installed(&self, models: &Path) -> bool {
        self.items.iter().all(|i| i.installed(models))
    }
}

fn item(url: &str, size: u64, sha: &str, kind: Kind) -> Item {
    Item { url: url.into(), size, sha: sha.into(), kind }
}

const HF: &str = "https://huggingface.co";
const LLAMA: &str = "https://github.com/ggml-org/llama.cpp/releases/download/b13638";
const PYPI: &str = "https://files.pythonhosted.org/packages";

pub fn catalogue() -> Vec<Group> {
    let file = |p: &str| Kind::File(p.into());
    let cohere =
        format!("{HF}/ggml-org/cohere-transcribe-2.0-nano-GGUF/resolve/b136349f147af4160b079e667e00601eda37a4a8");
    let lfm = format!("{HF}/LiquidAI/LFM3-VL-2B-GGUF/resolve/1add221a5ea6c047fcf1eaaf2d247939d7cf8849");
    vec![
        Group {
            name: "Speech",
            licence: "https://huggingface.co/ggml-org/cohere-transcribe-2.0-nano-GGUF",
            items: vec![
                item(&format!("{cohere}/cohere-transcribe-2.0-nano-Q8_0.gguf"), 89_564_544,
                    "f74c2d3aad7fd4d21a35d4f073c52f773174f23f08e45714310defbc5ca711b7",
                    file("stt/cohere/cohere-transcribe-2.0-nano-Q8_0.gguf")),
                item(&format!("{cohere}/mmproj-cohere-transcribe-2.0-nano-Q8_0.gguf"), 383_457_888,
                    "8d63b09ac86cea21f190e35a3e7dabd0a1357499590fa9c7984c6e72c51ef90c",
                    file("stt/cohere/mmproj-cohere-transcribe-2.0-nano-Q8_0.gguf")),
                // Silero VAD, taken from the faster-whisper wheel.
                item(&format!("{PYPI}/05/99/49ee85903dee060d9f08297b4a342e5e0bcfca2f027a07b4ee0a38ab13f9/faster_whisper-1.2.1-py3-none-any.whl"), 1_118_909,
                    "79a66ad50688c0b794dd501dc340a736992a6342f7f95e5811be60b5224a26a7",
                    Kind::Member { member: "faster_whisper/assets/silero_vad_v6.onnx".into(), to: "vad/silero_vad_v6.onnx".into() }),
            ],
        },
        Group {
            name: "Assistant",
            licence: "https://huggingface.co/LiquidAI/LFM3-VL-2B-GGUF",
            items: vec![
                item(&format!("{lfm}/LFM3-VL-2B-QAD-Q4_0.gguf"), 1_049_615_648,
                    "621c455376cb96a20891697deb9975c6fb47dd5ea98ed3ad1f3b7e8f24f0b1e6", file("lfm3-vl/model.gguf")),
                item(&format!("{lfm}/mmproj-LFM3-VL-2B-F16.gguf"), 378_996_032,
                    "1d8e6e58eefc093e09d6332f081516e1ddbd5b35cfca7f35463fb270db230b1e", file("lfm3-vl/mmproj.gguf")),
            ],
        },
        Group {
            name: "Engine",
            licence: "https://github.com/ggml-org/llama.cpp/blob/master/LICENSE",
            items: vec![
                item(&format!("{LLAMA}/llama-b13638-bin-win-cuda-13.5-x64.zip"), 241_000_617,
                    "fd48ef33c75a1e04cd74f54668caff12edf4119885ee41a0ee20237bea649c64",
                    Kind::Engine { marker: "llama-server.exe".into() }),
                item(&format!("{LLAMA}/cudart-llama-bin-win-cuda-13.5-x64.zip"), 426_314_199,
                    "c2bf4cc202bfbaaa7a0b75f5082457c3811326947bb216059b72839d844e9cba",
                    Kind::Engine { marker: "cudart64_13.dll".into() }),
                item(&format!("{PYPI}/a9/3e/27039badc39a1b01628b6b40b1ff1bf4a886e6dfb2f311c483606b7c86f7/onnxruntime-1.32.0-cp312-cp312-win_amd64.whl"), 16_698_767,
                    "efe7456952c243a05a53d5b8732953625144642c2f3989094277f6217f0c0c40",
                    Kind::Member { member: "onnxruntime/capi/onnxruntime.dll".into(), to: "runtime/onnxruntime.dll".into() }),
            ],
        },
    ]
}

/// Presence by size only, so starting up stays instant.
pub fn required_installed(models: &Path) -> bool {
    catalogue().iter().all(|g| g.installed(models))
}

impl Item {
    /// Where the finished file lives, or for an archive the file it must produce.
    pub fn target(&self, models: &Path) -> PathBuf {
        match &self.kind {
            Kind::File(to) | Kind::Member { to, .. } => models.join(to),
            Kind::Engine { marker } => models.join("engine").join(marker),
        }
    }

    pub fn installed(&self, models: &Path) -> bool {
        match &self.kind {
            Kind::File(_) => fs::metadata(self.target(models)).is_ok_and(|m| m.len() == self.size),
            // One pointed to by hand counts too, but not one in another models folder:
            // it would be missing once this folder is the one in use.
            Kind::Engine { marker } => {
                self.target(models).is_file()
                    || config::own_engine().is_some_and(|exe| exe.with_file_name(marker).is_file())
            }
            Kind::Member { to, .. } if to.ends_with("onnxruntime.dll") => {
                self.target(models).is_file() || config::own_runtime().is_some_and(|dll| dll.is_file())
            }
            Kind::Member { .. } => self.target(models).is_file(),
        }
    }

    fn archive(&self, models: &Path) -> PathBuf {
        match &self.kind {
            Kind::File(to) => models.join(to),
            _ => models.join("downloads").join(self.url.rsplit('/').next().unwrap_or("archive.zip")),
        }
    }

    /// Bytes already here, whole or in part.
    pub fn have(&self, models: &Path) -> u64 {
        if self.installed(models) {
            return self.size;
        }
        let archive = self.archive(models);
        let whole = fs::metadata(&archive).map(|m| m.len());
        whole.unwrap_or_else(|_| fs::metadata(with_part(&archive)).map_or(0, |m| m.len())).min(self.size)
    }

    /// Bytes of disk still wanted, counting room to unpack.
    pub fn still_needs(&self, models: &Path) -> u64 {
        if self.installed(models) {
            return 0;
        }
        let part = with_part(&self.archive(models));
        let have = fs::metadata(part).map_or(0, |m| m.len()).min(self.size);
        let unpack = match self.kind {
            Kind::File(_) => 0,
            _ => self.size * 2,
        };
        self.size - have + unpack
    }
}

fn with_part(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

pub fn sha256(path: &Path, stop: &dyn Fn() -> bool) -> std::io::Result<Option<String>> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            break;
        }
        if stop() {
            return Ok(None);
        }
        hash.update(&block[..n]);
    }
    Ok(Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}

// ------------------------------------------------- remembered verifications
fn stamp(path: &Path) -> Option<Value> {
    let m = fs::metadata(path).ok()?;
    let changed = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(json!([m.len(), changed]))
}

fn marks() -> Value {
    let text = fs::read_to_string(settings::dir().join("verified.json")).unwrap_or_default();
    serde_json::from_str(&text).ok().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn mark(path: &Path) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _turn = LOCK.lock().unwrap();
    let mut all = marks();
    if let Some(s) = stamp(path) {
        all[path.to_string_lossy().as_ref()] = s;
        let _ = fs::create_dir_all(settings::dir());
        let _ = fs::write(settings::dir().join("verified.json"), all.to_string());
    }
}

fn marked(path: &Path) -> bool {
    stamp(path).is_some_and(|s| marks()[path.to_string_lossy().as_ref()] == s)
}

// --------------------------------------------------------------------- a job
const FAILED: &str = "The download did not finish.";
const NO_WRITE: &str = "A file could not be saved to the folder.";
pub const RUN: u8 = 0;
pub const PAUSE: u8 = 1;

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Waiting,
    Downloading,
    Checking,
    Unpacking,
    Done,
    Paused,
    Failed(String),
}

#[derive(Clone)]
pub struct Progress {
    pub have: u64,
    pub size: u64,
    pub state: State,
}

pub struct Job {
    pub control: AtomicU8,
    progress: Mutex<(Vec<Progress>, bool)>, // and whether the worker has ended
}

impl Job {
    pub fn snapshot(&self) -> (Vec<Progress>, bool) {
        self.progress.lock().unwrap().clone()
    }

    fn set(&self, i: usize, state: State, have: Option<u64>) {
        let mut p = self.progress.lock().unwrap();
        p.0[i].state = state;
        if let Some(have) = have {
            p.0[i].have = have;
        }
    }

    fn stopped(&self) -> bool {
        self.control.load(Ordering::SeqCst) != RUN
    }
}

/// Fetch every file of these groups, in order, on a worker thread.
pub fn start(groups: Vec<Group>, models: PathBuf) -> Arc<Job> {
    let items: Vec<Item> = groups.into_iter().flat_map(|g| g.items).collect();
    let progress = items.iter().map(|i| Progress { have: i.have(&models), size: i.size, state: State::Waiting });
    let job = Arc::new(Job { control: AtomicU8::new(RUN), progress: Mutex::new((progress.collect(), false)) });
    let worker = job.clone();
    std::thread::spawn(move || {
        run(&worker, &items, &models);
        worker.progress.lock().unwrap().1 = true;
    });
    job
}

fn run(job: &Job, items: &[Item], models: &Path) {
    // files already here need no space and no network, only a check
    let need: u64 = items.iter().map(|i| i.still_needs(models)).sum();
    if let Some(free) = app_win::free_space(models).filter(|free| *free < need) {
        let why = format!("Not enough disk space: {} needed, {} free.", size_text(need), size_text(free));
        return job.set(0, State::Failed(why), None);
    }
    for (n, item) in items.iter().enumerate() {
        if job.stopped() {
            break;
        }
        match one(job, n, item, models) {
            Ok(true) => job.set(n, State::Done, Some(item.size)),
            Ok(false) => break,
            Err(why) => return job.set(n, State::Failed(why), None),
        }
    }
    if job.stopped() {
        let mut p = job.progress.lock().unwrap();
        for item in p.0.iter_mut().filter(|i| i.state != State::Done) {
            item.state = State::Paused;
        }
    }
}

/// Ok(false) means paused.
fn one(job: &Job, n: usize, item: &Item, models: &Path) -> Result<bool, String> {
    let say = |_: std::io::Error| NO_WRITE.to_string();
    let target = item.target(models);
    if item.installed(models) {
        // Only plain files can be checked again; unpacked ones were checked as archives.
        if !matches!(item.kind, Kind::File(_)) || marked(&target) {
            return Ok(true);
        }
        job.set(n, State::Checking, Some(item.size));
        match sha256(&target, &|| job.stopped()).map_err(say)? {
            None => return Ok(false),
            Some(found) if found == item.sha => {
                mark(&target);
                return Ok(true);
            }
            Some(_) => fs::remove_file(&target).map_err(say)?,
        }
    }
    let archive = item.archive(models);
    let part = with_part(&archive);
    fs::create_dir_all(part.parent().ok_or("bad path")?).map_err(say)?;
    if !archive.is_file() || matches!(item.kind, Kind::File(_)) {
        if !transfer(job, n, item, &part)? {
            return Ok(false);
        }
        job.set(n, State::Checking, Some(item.size));
        match sha256(&part, &|| job.stopped()).map_err(say)? {
            None => return Ok(false),
            Some(found) if found != item.sha => {
                let _ = fs::remove_file(&part);
                return Err("A file arrived damaged, so it was removed.".into());
            }
            Some(_) => fs::rename(&part, &archive).map_err(say)?,
        }
    }
    if matches!(item.kind, Kind::File(_)) {
        mark(&archive);
        return Ok(true);
    }
    job.set(n, State::Unpacking, Some(item.size));
    unpack(item, &archive, models)?;
    let _ = fs::remove_file(&archive);
    Ok(true)
}

fn transfer(job: &Job, n: usize, item: &Item, part: &Path) -> Result<bool, String> {
    let length = || fs::metadata(part).map_or(0, |m| m.len());
    let mut restarted = false;
    loop {
        if length() > item.size {
            let _ = fs::remove_file(part);
        }
        if length() == item.size {
            return Ok(true);
        }
        job.set(n, State::Downloading, Some(length()));
        let mut child = app_win::quiet(app_win::system32("curl.exe"))
            .args(["-sS", "-L", "--fail", "-C", "-", "--connect-timeout", "20", "--retry", "2"])
            .args(["--speed-limit", "1", "--speed-time", "60", "-o"])
            .arg(part)
            .arg(&item.url)
            .spawn()
            .map_err(|_| "Windows' download tool could not start.".to_string())?;
        platform::tie(&child);
        let status = loop {
            if job.stopped() {
                let _ = child.kill();
                let _ = child.wait();
                job.set(n, State::Paused, Some(length()));
                return Ok(false);
            }
            if let Some(status) = child.try_wait().map_err(|_| FAILED.to_string())? {
                break status;
            }
            job.set(n, State::Downloading, Some(length()));
            std::thread::sleep(Duration::from_millis(100));
        };
        if status.success() && length() == item.size {
            return Ok(true);
        }
        match status.code() {
            // the server cannot resume: start this file again, once
            Some(33) | Some(36) if !restarted => {
                restarted = true;
                let _ = fs::remove_file(part);
            }
            Some(6 | 7 | 28 | 52 | 56) => return Err("There is no internet connection.".into()),
            _ => return Err(FAILED.into()),
        }
    }
}

fn unpack(item: &Item, archive: &Path, models: &Path) -> Result<(), String> {
    const BROKEN: &str = "A downloaded file could not be unpacked.";
    let say = |_: std::io::Error| NO_WRITE.to_string();
    let into = match item.kind {
        Kind::Engine { .. } => models.join("engine"),
        _ => models.join("downloads").join("unpack"),
    };
    fs::create_dir_all(&into).map_err(say)?;
    let mut tar = app_win::quiet(app_win::system32("tar.exe"));
    tar.arg("-xf").arg(archive).arg("-C").arg(&into);
    if let Kind::Member { member, .. } = &item.kind {
        tar.arg(member);
    }
    if !tar.status().is_ok_and(|s| s.success()) {
        return Err(BROKEN.into());
    }
    if let Kind::Member { member, to } = &item.kind {
        let target = models.join(to);
        fs::create_dir_all(target.parent().ok_or("bad path")?).map_err(say)?;
        fs::rename(into.join(member), &target).map_err(say)?;
        let _ = fs::remove_dir_all(&into);
    }
    if !item.target(models).is_file() {
        return Err(BROKEN.into());
    }
    Ok(())
}

pub fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1_000_000_000 => format!("{:.2} GB", b as f64 / 1e9),
        b => format!("{:.0} MB", b as f64 / 1e6),
    }
}

#[cfg(test)]
#[path = "app_download_tests.rs"]
mod tests;
