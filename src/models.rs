//! `llama-server` child processes on localhost: one for speech, one for everything else.
use std::cell::RefCell;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::{app_win, config, platform};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Seconds idle before the model leaves the GPU; -1 keeps it there.
fn sleep_after() -> i64 {
    match crate::settings::get().unload_secs {
        0 => -1,
        s => s as i64,
    }
}

/// Instructions and worked examples, identical to the Python prototype's.
const SYSTEM: &str = include_str!("prompt.txt");

const SCHEMA: &str = r#"{"anyOf":[
{"type":"object","properties":{"action":{"type":"string","enum":["click"]},"id":{"type":"integer"}},"required":["action","id"],"additionalProperties":false},
{"type":"object","properties":{"action":{"type":"string","enum":["type"]},"id":{"type":"integer"},"text":{"type":"string"}},"required":["action","id","text"],"additionalProperties":false},
{"type":"object","properties":{"action":{"type":"string","enum":["press"]},"key":{"type":"string","enum":["enter","escape","tab"]}},"required":["action","key"],"additionalProperties":false},
{"type":"object","properties":{"action":{"type":"string","enum":["scroll"]},"direction":{"type":"string","enum":["up","down"]}},"required":["action","direction"],"additionalProperties":false},
{"type":"object","properties":{"action":{"type":"string","enum":["none"]}},"required":["action"],"additionalProperties":false}]}"#;

pub struct Server {
    child: Mutex<Child>,
    http: ureq::Agent,
    base: String,
}

impl Server {
    pub fn start(name: &str, port: u16, model: &Path, extra: &[&str]) -> Result<Server> {
        std::fs::create_dir_all(config::logs())?;
        let log = File::create(config::logs().join(format!("{name}.log")))?;
        // Quiet: without it each server opens a terminal of its own.
        let mut command = app_win::quiet(config::llama_server());
        command
            .arg("-m")
            .arg(model)
            .args(["-np", "1", "-t", "4", "--poll", "0", "--prio", "-1", "--cache-ram", "0"])
            .args(extra)
            .args(["--port", &port.to_string()])
            .stdout(log.try_clone()?)
            .stderr(log);
        // The engine needs Microsoft's C++ runtime. The installer puts it beside this
        // program, for computers that do not have it.
        if let Some(own) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let all = std::iter::once(own.to_path_buf()).chain(std::env::split_paths(&path));
            if let Ok(all) = std::env::join_paths(all) {
                command.env("PATH", all);
            }
        }
        // A port someone else holds would otherwise answer /health for us.
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
            return Err(format!("port {port} is in use; is another copy running?").into());
        }
        if extra.contains(&"--device") {
            command.env("CUDA_VISIBLE_DEVICES", "-1"); // on the CPU, so skip loading CUDA
        }
        let child = command.spawn()?;
        platform::tie(&child);
        let http: ureq::Agent =
            ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).build().into();
        let server = Server { child: Mutex::new(child), http, base: format!("http://127.0.0.1:{port}") };
        for _ in 0..240 {
            if server.child.lock().unwrap().try_wait()?.is_some() {
                return Err(format!("{name} failed to start, see {name}.log in the logs folder").into());
            }
            if server.http.get(format!("{}/health", server.base)).call().is_ok() {
                return Ok(server);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(format!("{name} did not become ready").into())
    }

    /// A reply piece by piece. `piece` returns false to stop; dropping the
    /// connection then ends the model's work too.
    pub fn stream(&self, body: &Value, piece: &mut dyn FnMut(&str) -> bool) -> Result<()> {
        let url = format!("{}/v1/chat/completions", self.base);
        let text = body.to_string();
        let send = || self.http.post(&url).header("Content-Type", "application/json").send(text.as_bytes());
        let mut response = send().or_else(|_| send())?;
        for line in BufReader::new(response.body_mut().as_reader()).lines() {
            let line = line?;
            let Some(data) = line.strip_prefix("data: ") else { continue };
            if data == "[DONE]" {
                return Ok(());
            }
            let data: Value = serde_json::from_str(data)?;
            if let Some(said) = data["choices"][0]["delta"]["content"].as_str() {
                if !piece(said) {
                    return Ok(());
                }
            }
        }
        Err("the model stopped part way".into())
    }

    pub fn post(&self, path: &str, content_type: &str, body: &[u8]) -> Result<Value> {
        let url = format!("{}{path}", self.base);
        let send = || self.http.post(&url).header("Content-Type", content_type).send(body);
        // The server drops idle connections, so one retry on a fresh one.
        let mut response = send().or_else(|_| send())?;
        Ok(serde_json::from_str(&response.body_mut().read_to_string()?)?)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Cohere Transcribe through the transcription endpoint.
pub struct Speech(Server);

impl Speech {
    pub fn start(gpu: bool) -> Result<Speech> {
        let dir = config::models().join("stt").join("cohere");
        let mmproj = dir.join("mmproj-cohere-transcribe-2.0-nano-Q8_0.gguf");
        let mmproj = mmproj.to_string_lossy();
        let mut extra = vec!["--mmproj", &mmproj, "-c", "512", "-ngl", if gpu { "99" } else { "0" }];
        if !gpu {
            extra.extend(["--device", "none", "--no-mmproj-offload"]);
        }
        Server::start("speech", 8090, &dir.join("cohere-transcribe-2.0-nano-Q8_0.gguf"), &extra).map(Speech)
    }

    /// 16 kHz mono in, text out.
    pub fn transcribe(&self, audio: &[f32]) -> Result<String> {
        let mut body = b"--B\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nen\r\n\
--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
            .to_vec();
        body.extend(crate::audio::wav(audio));
        body.extend(b"\r\n--B--\r\n");
        let reply = self.0.post("/v1/audio/transcriptions", "multipart/form-data; boundary=B", &body)?;
        Ok(reply["text"].as_str().unwrap_or("").trim().to_string())
    }
}

/// LFM3-VL: one model for commands, meaning, tidying dictation and looking at
/// pictures. Two of its slots keep the text prompts read, the third takes whatever
/// comes once (a screenshot or a text to tidy) and the last only wakes the GPU.
pub struct Brain {
    server: Server,
    used: Mutex<Instant>, // held for the length of a request: one at a time
    routed: Mutex<Option<Instant>>,
}

const POINT: &str = r#"root ::= "No" | "Yes. {\"point_2d\":[" n "," n "]}"
n ::= [0-9] [0-9]? [0-9]?"#;

/// The slot for requests whose prompt is not worth keeping.
const SPARE: u8 = 2;
/// Its own slot, so waking the GPU never waits for a long text being written.
const HEAT: u8 = 3;

thread_local! {
    static WANTED: RefCell<Option<Box<dyn Fn() -> bool>>> = const { RefCell::new(None) };
}

/// From now on, what this thread asks of the model is only wanted while `wanted` holds.
pub fn watch(wanted: impl Fn() -> bool + 'static) {
    WANTED.set(Some(Box::new(wanted)));
}

impl Brain {
    pub fn start() -> Result<Arc<Brain>> {
        let dir = config::models().join("lfm3-vl");
        let mmproj = dir.join("mmproj.gguf");
        let mmproj = mmproj.to_string_lossy();
        let sleep = sleep_after().to_string();
        let port = 8091;
        #[cfg(test)]
        let port = if crate::fence::on() { 8098 } else { port }; // the app keeps 8091
        let server = Server::start(
            "commands",
            port,
            &dir.join("model.gguf"),
            &[
                // The slots share one pool of context (-kvu), so a long prompt in one
                // is not cut to a third of it.
                "-np",
                "4",
                "-c",
                "8192",
                "-kvu",
                "-ngl",
                "99",
                "-b",
                "512",
                "-ub",
                "512",
                "--flash-attn",
                "on",
                "--cache-type-k",
                "q8_0",
                "--cache-type-v",
                "q8_0",
                "--mmproj",
                &mmproj,
                "--image-max-tokens",
                "1600",
                "--sleep-idle-seconds",
                &sleep,
                "--jinja",
                "--reasoning",
                "off",
                // Draft the reply's fixed JSON syntax from the prompt's examples: the same
                // answers, about a fifth sooner. A projector left off the GPU is ten times
                // slower, so it stays on.
                "--spec-type",
                "ngram-simple",
                "--spec-ngram-simple-size-n",
                "1",
                "--spec-ngram-simple-size-m",
                "4",
            ],
        )?;
        Ok(Arc::new(Brain { server, used: Mutex::new(Instant::now()), routed: Mutex::new(None) }))
    }

    /// Free writing, such as an essay or a summary.
    pub fn compose(
        &self,
        system: &str,
        prompt: &str,
        max_tokens: u32,
        piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<()> {
        // Not behind `used`: a long text must not hold up the next command.
        self.server.stream(
            &json!({
                "messages": [{"role": "system", "content": system}, {"role": "user", "content": prompt}],
                "temperature": 0.4, "max_tokens": max_tokens, "stream": true, "id_slot": SPARE,
                "chat_template_kwargs": {"enable_thinking": false},
            }),
            piece,
        )
    }

    /// The same, all at once.
    pub fn ask(&self, system: &str, prompt: &str, max_tokens: u32) -> Result<String> {
        let mut out = String::new();
        self.compose(system, prompt, max_tokens, &mut |piece| {
            out.push_str(piece);
            true
        })?;
        Ok(out.trim().to_string())
    }

    /// The next step of a task, held to the schema. Shares the spare slot.
    pub fn choose(&self, messages: Vec<Value>, schema: &Value) -> Result<String> {
        let reply = self.send(&json!({
            "messages": messages, "temperature": 0, "max_tokens": 80, "cache_prompt": true, "id_slot": SPARE,
            "response_format": {"type": "json_schema", "json_schema": {"name": "step", "schema": schema}},
            "chat_template_kwargs": {"enable_thinking": false},
        }))?;
        Ok(reply["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string())
    }

    /// Where on a picture to do what was asked, or "No": held to those two answers,
    /// for without the grammar the model often says yes and gives no point.
    pub fn point(&self, picture: &str, asked: &str) -> Result<String> {
        let question = format!(
            "Can the user do this here: \"{asked}\"? Answer yes or no. If yes, add {{\"point_2d\":[x,y]}} (0-1000) for where to click."
        );
        self.picture(picture, &question, 40, Some(POINT))
    }

    /// A question about a picture, given as a data URL.
    pub fn see(&self, picture: &str, question: &str, max_tokens: u32) -> Result<String> {
        self.picture(picture, question, max_tokens, None)
    }

    fn picture(&self, picture: &str, question: &str, max_tokens: u32, grammar: Option<&str>) -> Result<String> {
        let mut body = json!({
            "messages": [{"role": "user", "content": [
                {"type": "image_url", "image_url": {"url": picture}},
                {"type": "text", "text": question}]}],
            "temperature": 0, "max_tokens": max_tokens, "cache_prompt": true, "id_slot": SPARE,
            "chat_template_kwargs": {"enable_thinking": false},
        });
        if let Some(grammar) = grammar {
            body["grammar"] = grammar.into();
        }
        let reply = self.send(&body)?;
        Ok(reply["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string())
    }

    pub fn command(&self, listing: &str, words: &str) -> Result<Option<Value>> {
        let mut body = request(listing, words, 80);
        body["response_format"] = json!({"type": "json_schema", "json_schema": {"name": "cmd", "schema": serde_json::from_str::<Value>(SCHEMA)?}});
        let reply = self.send(&body)?;
        let text = reply["choices"][0]["message"]["content"].as_str().unwrap_or("");
        Ok(serde_json::from_str(text).ok())
    }

    /// The whole reply, never streamed, so that log probabilities come back with it.
    pub fn complete(&self, body: &Value) -> Result<Value> {
        self.send_to("/v1/chat/completions", body)
    }

    /// What was meant by words the grammar does not know; `body` is from `route::request`.
    pub fn route(&self, body: &Value) -> Result<String> {
        let reply = self.send(body)?;
        *self.routed.lock().unwrap() = Some(Instant::now());
        Ok(reply["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string())
    }

    /// Reads the fixed part of that prompt ahead, unless it was used just now.
    pub fn warm_route(&self) {
        if self.routed.lock().unwrap().is_none_or(|when| when.elapsed() > Duration::from_secs(30)) {
            let mut body = crate::route::request("", &[], "", "");
            body["max_tokens"] = json!(1);
            let _ = self.route(&body);
        }
    }

    /// Called while the person is still speaking: reads the control list into the
    /// prompt cache, wakes a sleeping model and brings an idle GPU up to speed.
    /// An idle GPU otherwise takes about 250 ms longer on the next request.
    pub fn warm(&self, listing: &str) {
        let _ = self.read_ahead(listing);
        // With the list already read there is nothing left to compute, and the GPU
        // would still be idle when the words arrive.
        let _ = self.send_to(
            "/completion",
            &json!({
                "prompt": "ok ".repeat(64), "n_predict": 0, "cache_prompt": false, "id_slot": HEAT,
            }),
        );
    }

    /// Reads exactly what the command's prompt will start with. This model cannot
    /// step back in its cache, so a warm-up that ends any other way is read again.
    fn read_ahead(&self, listing: &str) -> Result<()> {
        let body = request(listing, "\u{1}", 1);
        let applied = self.server.post("/apply-template", "application/json", body.to_string().as_bytes())?;
        let Some((head, _)) = applied["prompt"].as_str().and_then(|p| p.rsplit_once('\u{1}')) else {
            return Err("no prompt from the template".into());
        };
        self.send_to(
            "/completion",
            &json!({
                "prompt": head.trim_end_matches(' '), "n_predict": 0, "cache_prompt": true, "id_slot": 0,
            }),
        )?;
        Ok(())
    }

    /// On a thread that is watching, the reply is streamed and dropped as soon as it
    /// is no longer wanted: the model stops, and the next request need not wait.
    fn send(&self, body: &Value) -> Result<Value> {
        WANTED.with_borrow(|wanted| {
            let Some(wanted) = wanted else { return self.send_to("/v1/chat/completions", body) };
            let mut body = body.clone();
            body["stream"] = json!(true);
            let mut said = String::new();
            let mut used = self.used.lock().unwrap();
            let reply = self.server.stream(&body, &mut |piece| {
                said.push_str(piece);
                wanted()
            });
            *used = Instant::now();
            reply?;
            // Half a reply is no reply.
            let said = if wanted() { said } else { String::new() };
            Ok(json!({"choices": [{"message": {"content": said}}]}))
        })
    }

    fn send_to(&self, path: &str, body: &Value) -> Result<Value> {
        let mut used = self.used.lock().unwrap();
        let reply = self.server.post(path, "application/json", body.to_string().as_bytes());
        *used = Instant::now();
        reply
    }
}

/// The words come last, so everything before them can be cached ahead of time.
fn request(listing: &str, words: &str, max_tokens: u32) -> Value {
    let user = format!("Controls:\n{listing}\n\nInstruction: {words}");
    json!({
        "messages": [{"role": "system", "content": SYSTEM}, {"role": "user", "content": user}],
        "temperature": 0, "max_tokens": max_tokens, "cache_prompt": true, "id_slot": 0,
        "chat_template_kwargs": {"enable_thinking": false},
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::{self, Action};
    use crate::platform::Control;

    /// The benchmark's commands as the app handles them: corrections, exact labels, then the
    /// model and the check on its answer. Needs a model server on port 8099.
    #[test]
    #[ignore]
    fn command_cases() {
        let cases: Vec<(Vec<String>, String, Value)> =
            serde_json::from_str(include_str!("../tests/data/command_cases.json")).unwrap();
        let ask = |mut body: Value| -> Value {
            body["response_format"] = json!({"type": "json_schema",
                "json_schema": {"name": "cmd", "schema": serde_json::from_str::<Value>(SCHEMA).unwrap()}});
            let mut reply = ureq::post("http://127.0.0.1:8099/v1/chat/completions")
                .header("Content-Type", "application/json")
                .send(body.to_string().as_bytes())
                .unwrap();
            serde_json::from_str(&reply.body_mut().read_to_string().unwrap()).unwrap()
        };
        let _ = ask(request("1. button Save", "", 1));
        let (mut right, mut times) = (0, Vec::new());
        for (listed, said, want) in &cases {
            let controls: Vec<Control> = listed
                .iter()
                .enumerate()
                .map(|(i, line)| {
                    let (kind, name) = line.split_once(' ').unwrap();
                    let kind =
                        ["button", "textbox", "link", "menu", "tab", "listitem", "slider", "checkbox", "combobox"]
                            .into_iter()
                            .find(|k| *k == kind)
                            .unwrap();
                    Control { kind, name: name.into(), rect: [0, i as i32, 1, i as i32 + 1] }
                })
                .collect();
            let start = std::time::Instant::now();
            let words = said.as_str();
            let command = planner::obvious(words, &controls).or_else(|| {
                let reply = ask(request(&planner::listing(&controls), words, 80));
                let reply = serde_json::from_str(reply["choices"][0]["message"]["content"].as_str().unwrap()).ok()?;
                planner::parse(&reply, &controls).filter(|c| planner::sensible(c, words))
            });
            times.push(start.elapsed().as_millis());
            let id = command.as_ref().and_then(|c| c.target.as_ref()).map(|t| t.rect[1] as u64 + 1);
            let got = match command.as_ref().map(|c| &c.action) {
                None => json!({"action": "none"}),
                Some(Action::Click) => json!({"action": "click", "id": id}),
                Some(Action::Type(text)) => json!({"action": "type", "id": id, "text": text}),
                Some(Action::Press(key)) => json!({"action": "press", "key": key}),
                Some(Action::Scroll { up }) => {
                    json!({"action": "scroll", "direction": if *up { "up" } else { "down" }})
                }
            };
            let ok = got.to_string().to_lowercase() == want.to_string().to_lowercase();
            right += usize::from(ok);
            if !ok {
                println!("FAIL {said:?} => {got}");
            }
        }
        times.sort();
        println!("{right}/{} p50 {} ms p95 {} ms", cases.len(), times[times.len() / 2], times[times.len() * 95 / 100]);
    }
}
