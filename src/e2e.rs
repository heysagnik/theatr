//! Speak recorded commands into the agent and check what the test app received.
//! With --dry-run nothing is clicked and the agent's decision is checked instead.
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::agent::{self, Agent, Options, Voice, APP_TITLE};
use crate::audio::{self, RATE};
use crate::ears::{Ears, BLOCK};
use crate::models::{Result, Speech};
use crate::{config, platform};

/// (spoken command, event name, value); no event name means nothing must happen.
const CASES: [(&str, &str, &str); 16] = [
    ("click save", "click", "Save"),
    ("open a new document", "click", "New"),
    ("click undo", "click", "Undo"),
    ("write a new email", "click", "Compose"),
    ("answer this one", "click", "Reply"),
    ("archive it", "click", "Archive"),
    ("get rid of this message", "click", "Delete"),
    ("open settings", "click", "Settings"),
    ("click open, no wait, click save as", "click", "Save As"),
    ("delete it, actually no, archive it", "click", "Archive"),
    ("search for invoice", "text:Search", "invoice"),
    ("set the subject to weekly update", "text:Subject", "weekly update"),
    ("turn on dark mode", "check:Dark mode", "True"),
    ("click the moving target", "click", "Moving target"),
    ("click the print button", "", ""),
    ("um, let me think", "", ""),
];

struct App(Child);

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_app(dry_run: bool) -> Result<App> {
    let log = config::logs().join("app.jsonl");
    let _ = std::fs::remove_file(&log);
    let script = config::logs().join("testapp.ps1");
    std::fs::write(&script, include_str!("../tests/testapp.ps1"))?;
    let app = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-Log")
        .arg(&log)
        .stdin(Stdio::null())
        .spawn()?;
    platform::tie(&app);
    let app = App(app);
    for _ in 0..100 {
        let up = if dry_run { platform::find_window(APP_TITLE) } else { platform::target_window(Some(APP_TITLE)) };
        if up.is_some() {
            return Ok(app);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("test app is not in front; click it and rerun".into())
}

/// What the app says happened.
fn received() -> Vec<Value> {
    let text = std::fs::read_to_string(config::logs().join("app.jsonl")).unwrap_or_default();
    text.trim_start_matches('\u{feff}').lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Feed silence, or the queued clip, one block per 32 ms; report when a clip ends.
fn microphone(clips: std::sync::mpsc::Receiver<Vec<f32>>, ears: Sender<Vec<f32>>, spoken: Sender<f64>) {
    let mut tick = Instant::now();
    let mut pending: Vec<f32> = Vec::new();
    loop {
        if let Ok(clip) = clips.try_recv() {
            pending = clip;
        }
        let mut block = vec![0f32; BLOCK];
        if !pending.is_empty() {
            let n = pending.len().min(BLOCK);
            block[..n].copy_from_slice(&pending[..n]);
            pending.drain(..n);
            if pending.is_empty() {
                let _ = spoken.send(agent::now_ms() + n as f64 * 1000.0 / RATE as f64);
            }
        }
        if ears.send(block).is_err() {
            return;
        }
        tick += Duration::from_secs_f64(BLOCK as f64 / RATE as f64);
        std::thread::sleep(tick.saturating_duration_since(Instant::now()));
    }
}

/// The clips made by the Python test, so both versions hear exactly the same audio.
fn clips() -> Result<Vec<Vec<f32>>> {
    let dir = config::models().join("stt").join("e2e");
    (0..CASES.len())
        .map(|i| {
            let mut x = audio::read_wav(&dir.join(format!("{i:02}.wav")))?;
            let loud = x.iter().rposition(|s| s.abs() > 0.02).ok_or("silent clip")?;
            x.truncate(loud + 1);
            Ok(x)
        })
        .collect()
}

pub fn run(mut options: Options, gpu_speech: bool) -> Result<bool> {
    options.no_confirm = true; // measure latency without the safety pause
    let clips = clips()?;
    let dry_run = options.dry_run;
    let agent = Agent::start(options.clone())?;
    let events = agent.subscribe();
    let ears = Ears::new()?;
    let mut voice = Voice { agent, speech: Speech::start(gpu_speech)? };
    let (audio_in, audio_out) = channel();
    let (clip_in, clip_out) = channel();
    let (spoken_in, spoken_out) = channel();
    std::thread::spawn(move || ears.listen(audio_out, &mut voice));
    std::thread::spawn(move || microphone(clip_out, audio_in, spoken_in));

    let (mut rows, mut times) = (Vec::new(), Vec::new());
    for ((said, name, value), clip) in CASES.into_iter().zip(clips) {
        let app = start_app(dry_run)?; // fresh app: no state carries between cases
        std::thread::sleep(Duration::from_millis(600));
        while events.try_recv().is_ok() {}
        let length = Duration::from_secs_f64(clip.len() as f64 / RATE as f64);
        clip_in.send(clip)?;
        std::thread::sleep(length + Duration::from_secs(3));
        if platform::killed() {
            break;
        }
        let spoken = spoken_out.try_iter().last();
        let seen: Vec<Value> = events.try_iter().collect();
        let got = received();
        drop(app);
        let (ok, at) = if dry_run {
            let acted: Vec<&Value> = seen.iter().filter(|e| e["event"] == "acting").collect();
            let wanted = if name == "click" { value } else { name.rsplit(':').next().unwrap_or("") };
            let ok = match acted.last() {
                None => name.is_empty(),
                Some(e) => {
                    e["target"] == wanted
                        && (!name.starts_with("text:")
                            || e["text"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(value)))
                }
            };
            (ok, acted.first().and_then(|e| e["t"].as_f64()))
        } else if name.is_empty() {
            (got.is_empty(), None)
        } else {
            let hit = got
                .iter()
                .find(|e| e["name"] == name && e["value"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(value)));
            let wrong =
                got.iter().any(|e| e["name"] != name && !e["name"].as_str().is_some_and(|n| n.starts_with("text:")));
            (hit.is_some() && !wrong, hit.and_then(|e| e["t"].as_f64()))
        };
        let latency = at.zip(spoken).map(|(at, spoken)| (at - spoken).round() as i64);
        if ok && !name.is_empty() {
            times.extend(latency);
        }
        println!("{} {said} {latency:?}", if ok { "PASS" } else { "FAIL" });
        rows.push(json!({"said": said, "ok": ok, "latency_ms": latency, "events": got, "agent": seen}));
    }

    times.sort_unstable();
    let passed = rows.iter().filter(|r| r["ok"] == true).count();
    let summary = json!({
        "mode": if options.sequential { "sequential" } else { "concurrent" },
        "speech": if gpu_speech { "gpu" } else { "cpu" },
        "input": if dry_run { "dry run" } else { "real" },
        "passed": passed, "n": rows.len(),
        "p50_ms": times.get(times.len() / 2),
        "p95_ms": times.get((times.len() as f64 * 0.95).ceil() as usize - usize::from(!times.is_empty())),
    });
    let out = config::logs().join("results");
    std::fs::create_dir_all(&out)?;
    let file = format!("e2e-{}.json", if dry_run { "dry" } else { "real" });
    std::fs::write(out.join(file), serde_json::to_string_pretty(&json!({"summary": summary, "rows": rows}))?)?;
    println!("{summary}");
    Ok(passed == CASES.len())
}
