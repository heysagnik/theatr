//! The diagnostic log and task traces, on this computer only and for a week only.

use std::time::Duration;

use serde_json::Value;

use crate::config;

const WEEK_MS: f64 = 7.0 * 86_400_000.0;
/// What in a logged event can hold the person's own words or what was on screen.
const PRIVATE: &[&str] = &["words", "text", "say", "title", "detail", "target", "reply", "steps"];

/// The event without them.
pub fn bare(event: &Value) -> Value {
    let mut event = event.clone();
    if let Some(fields) = event.as_object_mut() {
        fields.retain(|key, _| !PRIVATE.contains(&key.as_str()));
    }
    event
}

fn recent(text: &str, now: f64) -> String {
    text.lines()
        .filter(|line| {
            serde_json::from_str::<Value>(line).is_ok_and(|v| v["t"].as_f64().is_some_and(|t| now - t <= WEEK_MS))
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

/// A diagnostic line from somewhere that has no agent to hand. It must hold nothing of
/// the person's words.
pub fn note(event: &str, mut data: Value) {
    use std::io::Write;
    println!("{event} {data}");
    data["t"] = serde_json::json!(std::time::UNIX_EPOCH.elapsed().map_or(0.0, |t| t.as_millis() as f64));
    data["event"] = serde_json::json!(event);
    if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open(config::logs().join("theatr.jsonl"))
    {
        let _ = writeln!(file, "{data}");
    }
}

/// Drops entries older than a week, now and then daily.
pub fn keep_a_week() {
    std::thread::spawn(|| loop {
        let now = std::time::UNIX_EPOCH.elapsed().map_or(0.0, |t| t.as_millis() as f64);
        for name in ["theatr.jsonl", "traces.jsonl"] {
            let path = config::logs().join(name);
            if let Ok(text) = std::fs::read_to_string(&path) {
                let kept = recent(&text, now);
                if kept.len() != text.len() {
                    let _ = std::fs::write(&path, kept);
                }
            }
        }
        std::thread::sleep(Duration::from_secs(86_400));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_week_and_no_words() {
        let now = 30.0 * 86_400_000.0;
        let text = format!("{{\"t\":1000}}\n{{\"t\":{now}}}\nnot json\n");
        assert_eq!(recent(&text, now), format!("{{\"t\":{now}}}\n"));
        assert_eq!(
            bare(&json!({"event": "heard", "words": "secret", "final": true})),
            json!({"event": "heard", "final": true})
        );
    }
}
