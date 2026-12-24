//! The updater against a pretend GitHub on localhost that lives for one test.
//! Stand-ins for the program are copies of Windows' own cmd.exe and where.exe.
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU32, Ordering};

use sha2::{Digest, Sha256};

#[derive(Clone)]
struct Release {
    tag: &'static str,
    body: Vec<u8>,
    sha: Option<String>,
    cut: bool,                       // the connection drops half way through the file
    elsewhere: Option<&'static str>, // the file is sent for from here instead
}

impl Release {
    fn of(tag: &'static str) -> Release {
        let body: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let sha = Some(hex(&body));
        Release { tag, body, sha, cut: false, elsewhere: None }
    }
}

fn hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Serves one release the way GitHub lays it out, redirects and all.
fn github(release: Release) -> (Source, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let base = format!("http://{host}");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, here) = (seen.clone(), base.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let request: Vec<String> =
                std::iter::from_fn(|| lines.next()?.ok()).take_while(|l| !l.is_empty()).collect();
            let path = request[0].split(' ').nth(1).unwrap_or_default().to_string();
            log.lock().unwrap().extend(request);
            let redirect = |to: String| {
                format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .into_bytes()
            };
            let ok = |body: &[u8], claimed: usize| {
                let mut out =
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {claimed}\r\nConnection: close\r\n\r\n").into_bytes();
                out.extend(body);
                out
            };
            let missing = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
            let tag = release.tag;
            let reply = if path == "/o/r/releases/latest" {
                redirect(format!("{here}/o/r/releases/tag/{tag}"))
            } else if path == format!("/o/r/releases/download/{tag}/theatr.exe") {
                redirect(release.elsewhere.map_or(format!("{here}/files/exe"), String::from))
            } else if path == format!("/o/r/releases/download/{tag}/theatr.exe.sha256") {
                release.sha.as_ref().map_or(missing, |s| ok(format!("{s}  theatr.exe\n").as_bytes(), s.len() + 13))
            } else if path == "/files/exe" {
                let sent = if release.cut { release.body.len() / 2 } else { release.body.len() };
                ok(&release.body[..sent], release.body.len())
            } else {
                missing
            };
            let _ = stream.write_all(&reply);
        }
    });
    let source = Source { base, repo: "o/r".into(), hosts: vec![host], protocols: "=http" };
    (source, seen)
}

fn folder() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("theatr-update-test-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("theatr.exe"), b"the old program").unwrap();
    dir
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> =
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn untouched(dir: &Path) {
    assert_eq!(listing(dir), ["theatr.exe"]);
    assert_eq!(fs::read(dir.join("theatr.exe")).unwrap(), b"the old program");
}

#[test]
fn versions_compare_as_numbers() {
    assert!(version("v0.10.0") > version("v0.9.9"));
    assert_eq!(version("1.2"), Some([1, 2, 0]));
    assert!(version("v1.2.3.4").is_none() && version("nightly").is_none() && version("v1.0-rc1").is_none());
}

#[test]
fn offers_only_a_newer_release() {
    for (tag, offered) in [("v0.2.0", true), ("v0.1.0", false), ("v0.0.9", false)] {
        let (source, seen) = github(Release::of(tag));
        assert_eq!(check(&source, "0.1.0").unwrap(), offered.then(|| tag.to_string()), "{tag}");
        let sent = seen.lock().unwrap().join("\n").to_lowercase();
        assert!(!sent.contains("cookie") && !sent.contains("authorization"), "{sent}");
    }
    let (source, _) = github(Release::of("nightly"));
    assert!(check(&source, "0.1.0").unwrap_err().contains("version number"));
}

#[test]
fn downloads_and_verifies_beside_the_program() {
    let (dir, release) = (folder(), Release::of("v0.2.0"));
    let (source, _) = github(release.clone());
    let (new, sha) = fetch_release(&source, "v0.2.0", &dir.join("theatr.exe"), &|_, _| {}).unwrap();
    assert_eq!(fs::read(&new).unwrap(), release.body);
    assert_eq!(Some(sha), release.sha);
    assert_eq!(listing(&dir), ["theatr.exe", "theatr.new.exe"]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn refuses_a_bad_or_missing_checksum_a_broken_download_and_other_hosts() {
    let bad = Release { sha: Some(hex(b"something else")), ..Release::of("v0.2.0") };
    let missing = Release { sha: None, ..Release::of("v0.2.0") };
    let garbled = Release { sha: Some("not a checksum".into()), ..Release::of("v0.2.0") };
    let cut = Release { cut: true, ..Release::of("v0.2.0") };
    let away = Release { elsewhere: Some("http://example.com/theatr.exe"), ..Release::of("v0.2.0") };
    for (release, says) in [
        (bad, "checksum"),
        (missing, "no checksum"),
        (garbled, "no usable"),
        (cut, "broke off"),
        (away, "other than GitHub"),
    ] {
        let dir = folder();
        let (source, _) = github(release);
        let why = fetch_release(&source, "v0.2.0", &dir.join("theatr.exe"), &|_, _| {}).unwrap_err();
        assert!(why.contains(says), "{says}: {why}");
        untouched(&dir);
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn says_when_it_is_offline_or_cannot_write() {
    let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string(); // closed at once
    let source =
        Source { base: format!("http://{nobody}"), repo: "o/r".into(), hosts: vec![nobody], protocols: "=http" };
    assert!(check(&source, "0.1.0").unwrap_err().contains("internet"));
    let dir = folder();
    // a "folder" that is a file cannot be written into
    let inside = dir.join("theatr.exe").join("theatr.exe");
    assert!(fetch_release(&source, "v0.2.0", &inside, &|_, _| {}).unwrap_err().contains("can't write"));
    untouched(&dir);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn only_github_over_https_outside_tests() {
    let source = Source {
        base: "https://github.com".into(),
        repo: "o/r".into(),
        hosts: HOSTS.map(String::from).to_vec(),
        protocols: "=https",
    };
    assert!(
        source.allows("https://github.com/o/r")
            && source.allows("https://release-assets.githubusercontent.com/x?sig=1")
    );
    for url in [
        "http://github.com/o/r",
        "https://github.com.evil.com/",
        "https://evil.com/github.com",
        "https://github.com@evil.com/",
        "file:///c:/x",
    ] {
        assert!(!source.allows(url), "{url}");
    }
    assert!(REPO.is_empty() && Source::official().is_none(), "no repository has been chosen");
    let updater = Updater::new();
    updater.check();
    assert_eq!(updater.status(), Status::NotSetUp);
}

/// The old program is cmd.exe; `new` stands in for the release.
fn stand_ins(new: &[u8]) -> (PathBuf, PathBuf, String) {
    let dir = folder();
    let exe = dir.join("theatr.exe");
    fs::copy(app_win::system32("cmd.exe"), &exe).unwrap();
    let file = beside(&exe, "new");
    fs::write(&file, new).unwrap();
    (dir, file, hex(new))
}

const WAIT: &[&str] = &["/c", "ping -n 3 127.0.0.1"];

#[test]
fn swaps_in_a_version_that_starts_and_keeps_the_old() {
    // the same program with a byte on the end, so the two can be told apart
    let mut newer = fs::read(app_win::system32("cmd.exe")).unwrap();
    newer.push(0);
    let (dir, new, sha) = stand_ins(&newer);
    // the program being replaced is running, as it is in real use
    let mut running = app_win::quiet(dir.join("theatr.exe")).args(WAIT).spawn().unwrap();
    let stopped = AtomicU32::new(0);
    let stop = || {
        stopped.fetch_add(1, Ordering::SeqCst);
    };
    swap(&dir.join("theatr.exe"), &new, &sha, WAIT, &stop, &|_| true, Duration::from_secs(5)).unwrap();
    assert_eq!(stopped.load(Ordering::SeqCst), 1);
    assert_eq!(fs::read(dir.join("theatr.exe")).unwrap(), newer);
    assert_eq!(listing(&dir), ["theatr.exe", "theatr.old.exe"]);
    let _ = running.wait();
}

#[test]
fn the_running_agent_is_ended() {
    let mut agent = app_win::quiet(app_win::system32("ping.exe")).args(["-n", "30", "127.0.0.1"]).spawn().unwrap();
    assert!(path_of(agent.id()).unwrap().to_string_lossy().to_lowercase().ends_with("ping.exe"));
    stop(&[(HWND::default(), agent.id())]);
    assert!(agent.try_wait().unwrap().is_some());
}

#[test]
fn puts_the_old_one_back_when_the_new_one_does_not_start() {
    let exits = fs::read(app_win::system32("where.exe")).unwrap(); // leaves at once
    let not_a_program = b"not a program".to_vec();
    let original = fs::read(app_win::system32("cmd.exe")).unwrap();
    let mut hangs = original.clone(); // runs, but never shows itself
    hangs.push(0);
    for (new, within) in [(exits, 5), (not_a_program, 5), (hangs, 1)] {
        let (dir, file, sha) = stand_ins(&new);
        let why = swap(&dir.join("theatr.exe"), &file, &sha, WAIT, &|| {}, &|_| false, Duration::from_secs(within))
            .unwrap_err();
        assert!(why.contains("put back"), "{why}");
        assert_eq!(fs::read(dir.join("theatr.exe")).unwrap(), original);
    }
}

#[test]
fn a_file_changed_after_the_download_is_not_installed() {
    let (dir, new, _) = stand_ins(b"tampered");
    let before = fs::read(dir.join("theatr.exe")).unwrap();
    let why = swap(
        &dir.join("theatr.exe"),
        &new,
        &hex(b"what was verified"),
        WAIT,
        &|| {},
        &|_| true,
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert!(why.contains("changed on disk"));
    assert_eq!(fs::read(dir.join("theatr.exe")).unwrap(), before);
    assert_eq!(listing(&dir), ["theatr.exe"]);
    let _ = fs::remove_dir_all(dir);
}
