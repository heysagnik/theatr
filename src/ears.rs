//! Cut audio into utterances and transcribe them early.
//!
//! At PROBE_MS of silence the audio so far is transcribed (a guess the planner
//! can start on). After a pause that depends on the words the
//! utterance is final. If the speaker
//! resumes in between, the guess is thrown away.
use std::sync::mpsc::Receiver;

use ort::session::Session;
use ort::value::Tensor;
use serde_json::{json, Value};

use crate::models::Result;
use crate::{audio, config, logs};

pub const BLOCK: usize = 512; // 32 ms, the detector's window
const HISTORY: usize = 16; // blocks the detector scores together
const CONTEXT: usize = 64;
const PROBE_MS: u32 = 96;
const END_MS: u32 = 320;
const THRESHOLD: f32 = 0.5;
/// Sound below this is not scored at all, however quiet the room.
const SILENT: f32 = 0.0002;
/// Below this a voice is faint: it may be the person on a microphone turned well down,
/// or talk across the room, so the detector has to be surer before a sentence starts.
const FAINT: f32 = 0.0015;
const FAINT_THRESHOLD: f32 = 0.8;
/// Quiet speech is raised to this level for the speech model, by no more than `GAIN`.
const HEARD_AT: f32 = 0.1;
const GAIN: f32 = 30.0;

/// The utterance, loud enough for the speech model and for its 16-bit samples: one gain
/// for all of it, so nothing pumps. Loud speech is left as it is.
fn raised(audio: &[f32]) -> Vec<f32> {
    let mut levels: Vec<f32> = audio.as_chunks::<BLOCK>().0.iter().map(|block| level(block)).collect();
    levels.sort_by(f32::total_cmp);
    let loud = levels.get(levels.len() * 95 / 100).copied().unwrap_or(0.0);
    let peak = audio.iter().fold(0.0f32, |top, s| top.max(s.abs()));
    let gain = (HEARD_AT / loud.max(1e-9)).min(GAIN).min(0.98 / peak.max(1e-9)).max(1.0);
    audio.iter().map(|s| s * gain).collect()
}

fn level(block: &[f32]) -> f32 {
    (block.iter().map(|s| s * s).sum::<f32>() / block.len().max(1) as f32).sqrt()
}

/// Sound above the room's that was not taken for speech. Noted so that a voice which
/// goes unheard leaves a trace: levels and the detector's score only, no words or audio.
#[derive(Default)]
struct Rejected {
    blocks: u32,
    pause: u32,
    loudest: f32,
    score: f32,
    since_note: u32,
}

impl Rejected {
    /// One block outside an utterance. Returns what to note once the sound is over.
    fn hear(&mut self, level: f32, room: f32, score: f32) -> Option<Value> {
        self.since_note = self.since_note.saturating_add(1);
        if level > (room * 1.6).max(SILENT) {
            self.blocks += 1;
            self.pause = 0;
            self.loudest = self.loudest.max(level);
            self.score = self.score.max(score);
            return None;
        }
        self.pause += 1;
        if self.blocks == 0 || self.pause < 10 {
            return None;
        }
        let db = |x: f32| (200.0 * x.max(1e-6).log10()).round() / 10.0;
        // Long enough to be a word, and not more than one line in five seconds.
        let note = (self.blocks >= 6 && self.since_note > 156).then(|| {
            json!({"level_db": db(self.loudest), "room_db": db(room), "detector": (self.score * 100.0).round() / 100.0,
                "ms": self.blocks * 32})
        });
        let since_note = if note.is_some() { 0 } else { self.since_note };
        *self = Rejected { since_note, ..Rejected::default() };
        note
    }
}

struct Vad(Session);

impl Vad {
    fn load() -> Result<Vad> {
        let environment = ort::init_from(config::onnxruntime())?.build()?;
        let session = Session::builder(&environment)?
            .with_intra_threads(1)
            .map_err(|e| e.to_string())?
            .with_inter_threads(1)
            .map_err(|e| e.to_string())?
            .commit_from_file(config::models().join("vad").join("silero_vad_v6.onnx"))?;
        Ok(Vad(session))
    }

    /// Probability of speech in the newest block, given the ones before it.
    fn score(&mut self, history: &[f32]) -> Result<f32> {
        let width = BLOCK + CONTEXT;
        let mut input = vec![0f32; HISTORY * width];
        for (i, block) in history.as_chunks::<BLOCK>().0.iter().enumerate() {
            let row = &mut input[i * width..(i + 1) * width];
            if i > 0 {
                row[..CONTEXT].copy_from_slice(&history[i * BLOCK - CONTEXT..i * BLOCK]);
            }
            row[CONTEXT..].copy_from_slice(block);
        }
        let state = || Tensor::from_array(([1usize, 1, 128], vec![0f32; 128]));
        let outputs = self.0.run(ort::inputs![
            "input" => Tensor::from_array(([HISTORY, width], input))?,
            "h" => state()?,
            "c" => state()?,
        ])?;
        let (_, scores) = outputs["speech_probs"].try_extract_tensor::<f32>()?;
        Ok(scores.last().copied().unwrap_or(0.0))
    }
}

pub trait Listener: Send {
    fn transcribe(&mut self, audio: &[f32]) -> String;
    fn speech(&mut self, utterance: u64);
    /// Milliseconds of quiet that end a sentence with these words.
    fn patience(&self, words: &str) -> u32;
    fn guess(&mut self, utterance: u64, words: &str);
    fn done(&mut self, utterance: u64, words: &str);
}

pub struct Ears {
    vad: Vad,
}

impl Ears {
    pub fn new() -> Result<Ears> {
        Ok(Ears { vad: Vad::load()? })
    }

    /// Runs until the sending side of `blocks` is dropped.
    pub fn listen(mut self, blocks: Receiver<Vec<f32>>, listener: &mut dyn Listener) {
        self.run(blocks, listener)
    }

    fn run(&mut self, blocks: Receiver<Vec<f32>>, listener: &mut dyn Listener) {
        let mut pending = Vec::new(); // audio not yet a whole block
        let mut history = vec![0f32; BLOCK * HISTORY];
        let mut audio: Vec<f32> = Vec::new();
        let (mut silence, mut guess, mut utterance) = (0u32, None::<String>, 0u64);
        let mut floor = 0.01f32; // the room's background level
        let mut rejected = Rejected { since_note: u32::MAX, ..Rejected::default() };
        for chunk in blocks {
            // An empty block: the microphone was closed or opened. Nothing heard
            // before belongs with what comes after.
            if chunk.is_empty() {
                pending.clear();
                audio.clear();
                history.fill(0.0);
                (silence, guess) = (0, None);
                continue;
            }
            pending.extend(chunk);
            while pending.len() >= BLOCK {
                let block: Vec<f32> = pending.drain(..BLOCK).collect();
                history.drain(..BLOCK);
                history.extend(&block);
                let level = level(&block);
                if level > 0.0 {
                    floor = level.min(floor * 1.002);
                }
                // Outside an utterance, a block no louder than the room needs no detector.
                let quiet = audio.is_empty() && level < (floor * 1.6).clamp(SILENT, 0.008);
                let score = if quiet {
                    0.0
                } else {
                    self.vad.score(&history).unwrap_or_else(|e| {
                        eprintln!("voice detector: {e}");
                        0.0
                    })
                };
                let needed = if audio.is_empty() && level < FAINT { FAINT_THRESHOLD } else { THRESHOLD };
                let speaking = score > needed;
                if audio.is_empty() && !speaking {
                    if let Some(note) = rejected.hear(level, floor, score) {
                        if !cfg!(test) {
                            logs::note("sound-rejected", note);
                        }
                    }
                } else {
                    rejected.blocks = 0;
                }
                if speaking {
                    if audio.is_empty() {
                        utterance += 1;
                        // keep the onset
                        audio.extend(&history[history.len() - BLOCK * 10..history.len() - BLOCK]);
                        listener.speech(utterance);
                    } else if guess.is_some() {
                        listener.speech(utterance); // resumed: the guess is stale
                    }
                    audio.extend(&block);
                    silence = 0;
                    guess = None;
                } else if !audio.is_empty() {
                    audio.extend(&block);
                    silence += BLOCK as u32 * 1000 / audio::RATE;
                    if silence >= PROBE_MS && guess.is_none() {
                        let words = listener.transcribe(&raised(&audio));
                        if !words.is_empty() {
                            listener.guess(utterance, &words);
                        }
                        guess = Some(words);
                    }
                    if silence >= guess.as_deref().map_or(END_MS, |words| listener.patience(words)) {
                        if let Some(words) = guess.take().filter(|w| !w.is_empty()) {
                            listener.done(utterance, &words);
                        }
                        audio.clear();
                        silence = 0;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod levels {
    use super::*;

    fn tone(amplitude: f32) -> Vec<f32> {
        (0..BLOCK * 20).map(|i| amplitude * (i as f32 * 0.2).sin()).collect()
    }

    #[test]
    fn quiet_speech_is_raised_and_loud_speech_left_alone() {
        let top = |x: &[f32]| x.iter().fold(0.0f32, |t, s| t.max(s.abs()));
        assert!((top(&raised(&tone(0.01))) - 0.1414).abs() < 0.005);
        assert_eq!(raised(&tone(0.5)), tone(0.5));
        assert!((top(&raised(&tone(0.0005))) - 0.0005 * GAIN).abs() < 1e-4, "the gain is capped");
        assert!(raised(&[0.0; BLOCK]).iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_rejected_sound_is_noted_once_without_its_audio() {
        let mut heard = Rejected { since_note: u32::MAX, ..Rejected::default() };
        for _ in 0..10 {
            assert_eq!(heard.hear(0.01, 0.001, 0.3), None);
        }
        let notes: Vec<Value> = (0..40).filter_map(|_| heard.hear(0.001, 0.001, 0.0)).collect();
        assert_eq!(notes, vec![json!({"level_db": -40.0, "room_db": -60.0, "detector": 0.3_f32, "ms": 320})]);
    }
}

#[cfg(test)]
mod first_word {
    use super::*;

    #[derive(Default)]
    struct Keep(Vec<f32>);

    impl Listener for Keep {
        fn transcribe(&mut self, audio: &[f32]) -> String {
            if self.0.is_empty() {
                self.0 = audio.to_vec();
            }
            "said".into()
        }
        fn speech(&mut self, _: u64) {}
        fn patience(&self, _: &str) -> u32 {
            320
        }
        fn guess(&mut self, _: u64, _: &str) {}
        fn done(&mut self, _: u64, _: &str) {}
    }

    /// Speech from the very first sample of a freshly opened microphone is all kept.
    /// `WAV=<16-bit mono file> THEATR_LIVE=1 cargo test first_word -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn speech_that_starts_at_once_is_kept_whole() {
        let wav = audio::read_wav(std::path::Path::new(&std::env::var("WAV").expect("WAV"))).unwrap();
        let start = wav.iter().position(|s| s.abs() > 0.02).expect("sound");
        let speech = &wav[start..];
        let (send, receive) = std::sync::mpsc::channel();
        send.send(Vec::new()).unwrap(); // the microphone opens
        for block in speech.chunks(BLOCK) {
            send.send(block.to_vec()).unwrap();
        }
        for _ in 0..40 {
            send.send(vec![0.0; BLOCK]).unwrap();
        }
        drop(send);
        let mut kept = Keep::default();
        Ears::new().unwrap().listen(receive, &mut kept);
        let head = &speech[..BLOCK];
        let loudest = |x: &[f32]| x.iter().fold(0.0f32, |top, s| top.max(s.abs()));
        let at = kept.0.windows(BLOCK).position(|w| {
            let gain = loudest(w) / loudest(head).max(1e-9);
            w.iter().zip(head).all(|(a, b)| (a - b * gain).abs() < 1e-4)
        });
        println!(
            "first block of speech found at sample {at:?} of the audio transcribed ({} of {} samples)",
            kept.0.len(),
            speech.len()
        );
        assert!(at.is_some(), "the start was cut off");
    }
}

/// The real detector and transcriber over folders of recordings.
/// `EARS_SET=<folder of folders of 16 kHz wav> cargo test --release over_recordings -- --ignored --nocapture`
/// with a speech server on port 8094.
#[cfg(test)]
mod recordings {
    use super::*;
    use serde_json::{json, Value};

    #[derive(Default)]
    struct Hear {
        started: usize,
        finals: Vec<String>,
        calls: usize,
    }

    impl Listener for Hear {
        fn transcribe(&mut self, audio: &[f32]) -> String {
            self.calls += 1;
            let mut body = b"--B\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nen\r\n\
--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
                .to_vec();
            body.extend(audio::wav(audio));
            body.extend(b"\r\n--B--\r\n");
            let mut reply = ureq::post("http://127.0.0.1:8094/v1/audio/transcriptions")
                .header("Content-Type", "multipart/form-data; boundary=B")
                .send(&body[..])
                .unwrap();
            let reply: Value = serde_json::from_str(&reply.body_mut().read_to_string().unwrap()).unwrap();
            reply["text"].as_str().unwrap_or("").trim().to_string()
        }
        fn speech(&mut self, _: u64) {
            self.started += 1;
        }
        fn patience(&self, words: &str) -> u32 {
            crate::intent::patience(words)
        }
        fn guess(&mut self, _: u64, _: &str) {}
        fn done(&mut self, _: u64, words: &str) {
            self.finals.push(words.to_string());
        }
    }

    #[test]
    #[ignore]
    fn over_recordings() {
        let root = std::path::PathBuf::from(std::env::var("EARS_SET").expect("EARS_SET"));
        let mut folders: Vec<_> =
            std::fs::read_dir(&root).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        folders.sort();
        let mut results = serde_json::Map::new();
        let mut ears = Ears::new().unwrap(); // the detector can be loaded once only
        for folder in folders {
            let mut files: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).collect();
            files.sort();
            let name = folder.file_name().unwrap().to_string_lossy().into_owned();
            for file in &files {
                // the microphone opens anew for every file
                let (send, receive) = std::sync::mpsc::channel();
                for block in audio::read_wav(file).unwrap().chunks(BLOCK) {
                    send.send(block.to_vec()).unwrap();
                }
                drop(send);
                let mut hear = Hear::default();
                ears.run(receive, &mut hear);
                let key = format!("{name}/{}", file.file_stem().unwrap().to_string_lossy());
                results.insert(key, json!({"started": hear.started, "finals": hear.finals, "calls": hear.calls}));
            }
            println!("{name} done");
        }
        std::fs::write(root.join("results.json"), Value::Object(results).to_string()).unwrap();
    }
}
