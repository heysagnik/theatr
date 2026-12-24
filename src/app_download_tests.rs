//! The download logic against a small server on localhost that lives for one test.
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;

struct Served {
    url: String,
    ranges: Arc<Mutex<Vec<u64>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.url.trim_start_matches("http://").split('/').next().unwrap());
        let _ = self.thread.take().map(|t| t.join());
    }
}

/// Serves `body` with Range support, `chunk` bytes every 20 ms.
fn serve(name: &str, body: Vec<u8>, chunk: usize) -> Served {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/{name}", listener.local_addr().unwrap());
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (seen, ended) = (ranges.clone(), stop.clone());
    let thread = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if ended.load(Ordering::SeqCst) {
                break;
            }
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let mut from = 0usize;
            while let Some(Ok(line)) = lines.next() {
                if line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("range: bytes=") {
                    from = v.trim_end_matches('-').parse().unwrap();
                }
            }
            seen.lock().unwrap().push(from as u64);
            let head = if from > 0 {
                format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\n",
                    body.len() - 1,
                    body.len()
                )
            } else {
                "HTTP/1.1 200 OK\r\n".to_string()
            };
            let _ = write!(stream, "{head}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len() - from);
            for piece in body[from..].chunks(chunk) {
                if stream.write_all(piece).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    });
    Served { url, ranges, stop, thread: Some(thread) }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("theatr-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // verification marks must not touch the real profile
    std::env::set_var("APPDATA", std::env::temp_dir().join(format!("theatr-test-appdata-{}", std::process::id())));
    dir
}

fn body() -> Vec<u8> {
    (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect()
}

fn group(url: &str, data: &[u8], kind: Kind) -> Group {
    let sha = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let items = vec![item(url, data.len() as u64, &sha, kind)];
    Group { name: "Test", licence: "", items }
}

fn finish(job: &Job) -> State {
    for _ in 0..600 {
        let (progress, ended) = job.snapshot();
        if ended {
            return progress[0].state.clone();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("download did not end");
}

#[test]
fn downloads_pauses_resumes_and_verifies() {
    let dir = scratch("resume");
    let server = serve("m.bin", body(), 10_000);
    let group = group(&server.url, &body(), Kind::File("a/m.bin".into()));
    let job = start(vec![group.clone()], dir.clone());
    while job.snapshot().0[0].have < 20_000 {
        std::thread::sleep(Duration::from_millis(20));
    }
    job.control.store(PAUSE, Ordering::SeqCst);
    assert_eq!(finish(&job), State::Paused);
    assert!(!group.installed(&dir));
    assert_eq!(finish(&start(vec![group.clone()], dir.clone())), State::Done);
    assert_eq!(fs::read(dir.join("a/m.bin")).unwrap(), body());
    assert!(server.ranges.lock().unwrap().last().unwrap() > &0, "second request should resume");
    // present and marked: recognised without any request
    let before = server.ranges.lock().unwrap().len();
    assert_eq!(finish(&start(vec![group], dir.clone())), State::Done);
    assert_eq!(server.ranges.lock().unwrap().len(), before);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn rejects_a_bad_file() {
    let dir = scratch("bad");
    let server = serve("m.bin", body(), 10_000);
    let wrong = group(&server.url, &vec![0; 300_000], Kind::File("m.bin".into()));
    assert!(matches!(finish(&start(vec![wrong], dir.clone())), State::Failed(why) if why.contains("damaged")));
    assert!(!dir.join("m.bin").exists() && !dir.join("m.bin.part").exists());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn takes_one_member_from_an_archive() {
    let dir = scratch("zip");
    fs::create_dir_all(dir.join("src/pkg")).unwrap();
    fs::write(dir.join("src/pkg/lib.dll"), b"library").unwrap();
    let zip = dir.join("w.zip");
    let made = app_win::quiet(app_win::system32("tar.exe"))
        .args(["-a", "-cf"])
        .arg(&zip)
        .arg("-C")
        .arg(dir.join("src"))
        .arg("pkg")
        .status()
        .unwrap();
    assert!(made.success());
    let data = fs::read(&zip).unwrap();
    let server = serve("w.whl", data.clone(), 100_000);
    let group = group(&server.url, &data, Kind::Member { member: "pkg/lib.dll".into(), to: "vad/lib.dll".into() });
    assert_eq!(finish(&start(vec![group.clone()], dir.clone())), State::Done);
    assert_eq!(fs::read(dir.join("vad/lib.dll")).unwrap(), b"library");
    assert!(group.installed(&dir) && !dir.join("downloads/w.whl").exists());
    let _ = fs::remove_dir_all(dir);
}

/// The engine in the folder in use now does not count for another folder.
#[test]
fn each_folder_needs_its_own_engine() {
    let empty = std::env::temp_dir().join(format!("theatr-empty-{}", std::process::id()));
    if config::own_engine().is_none() && config::own_runtime().is_none() {
        for item in catalogue().iter().flat_map(|g| &g.items) {
            assert!(!item.installed(&empty), "{}", item.url);
        }
    }
}

/// Everything setup downloads, from the real servers, into the folder THEATR_FRESH (2.6 GB).
#[test]
#[ignore]
fn live_first_download() {
    let folder = PathBuf::from(std::env::var("THEATR_FRESH").expect("an empty folder"));
    fs::create_dir_all(&folder).unwrap();
    let begun = std::time::Instant::now();
    let job = start(catalogue(), folder.clone());
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let (files, ended) = job.snapshot();
        if ended {
            for (file, item) in files.iter().zip(catalogue().iter().flat_map(|g| &g.items)) {
                println!("{:?} {} {}", file.state, size_text(file.size), item.url.rsplit('/').next().unwrap());
            }
            assert!(files.iter().all(|f| f.state == State::Done));
            break;
        }
    }
    println!("finished in {:?}", begun.elapsed());
    for part in
        ["engine/llama-server.exe", "engine/cudart64_13.dll", "runtime/onnxruntime.dll", "vad/silero_vad_v6.onnx"]
    {
        assert!(folder.join(part).is_file(), "{part}");
    }
}
