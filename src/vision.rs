//! The screenshot path, for what the control list does not have. Windows OCR
//! reads the visible text; the model looks for icons and drawings. A plain click
//! is acted on directly; anything else is picked from the visible text.
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

use crate::models::{Brain, Result};
use crate::planner::{self, Action, Command};
use crate::platform::{self, Control, Image, Window};

/// Wide enough for small icons to survive.
const SPOT_WIDTH: usize = 1280;

/// A target found in a picture, with the pixels it was chosen from.
pub struct Found {
    pub command: Command,
    pub pixels: Vec<u8>,
    pub by: &'static str,
}

pub struct Vision {
    ocr: Option<OcrEngine>,
}

impl Vision {
    pub fn new() -> Vision {
        platform::init_com();
        Vision { ocr: OcrEngine::TryCreateFromUserProfileLanguages().ok() }
    }

    /// `current` turns false when the speaker says something newer.
    /// `pane`: the only part worth looking at, in screen coordinates.
    pub fn look(
        &self,
        brain: &Brain,
        window: Window,
        words: &str,
        pane: Option<[i32; 4]>,
        current: &dyn Fn() -> bool,
    ) -> Result<Option<Found>> {
        let Some(mut image) = platform::capture(window) else { return Ok(None) };
        if let Some([l, t, r, b]) = pane {
            image = image.crop([l - image.left, t - image.top, r - image.left, b - image.top]);
        }
        let lines = self.read(&image)?;
        let Some(wanted) = planner::target_phrase(words) else {
            // More than a click: the command model picks from the visible text.
            if lines.is_empty() || !current() {
                return Ok(None);
            }
            // Picking from a list, the model leans to pick something, so the
            // pick has to survive being offered on its own.
            let picked = decide(brain, &lines, words)?.and_then(|c| c.target);
            let command = picked.map(|t| decide(brain, &[t], words)).transpose()?.flatten();
            return Ok(command.and_then(|c| found(&image, c, "ocr")));
        };
        let click = |target| Command { action: Action::Click, target: Some(target) };
        // A label that reads exactly as asked needs no model at all.
        let mut same = lines.iter().filter(|l| planner::same_label(&l.name, &wanted));
        if let (Some(only), None) = (same.next(), same.next()) {
            return Ok(found(&image, click(only.clone()), "ocr"));
        }
        if !current() {
            return Ok(None);
        }
        // The whole sentence refused one more absent thing than the bare phrase did.
        let asked = words.trim().trim_end_matches(['.', '!', '?']);
        let Some(at) = spot(brain, &image, asked)?.filter(|_| current()) else { return Ok(None) };
        // Whatever is written there has to be what was asked for.
        if !fits_there(words, &lines, at) {
            return Ok(None);
        }
        Ok(found(
            &image,
            click(Control { kind: "button", name: wanted, rect: around(at, image.width, image.height) }),
            "vision",
        ))
    }

    /// A short answer about what the window shows, marked as the model's own opinion.
    pub fn answer(&self, brain: &Brain, window: Window, question: &str) -> Option<String> {
        let image = platform::capture(window)?;
        let asked = format!(
            "{question}\nAnswer from this screenshot in one short sentence. If it does not show the answer, \
             say you cannot tell."
        );
        let reply = brain.see(&image.fit(960).data_url(), &asked, 60).ok()?;
        let reply = reply.split_whitespace().collect::<Vec<_>>().join(" ");
        (!reply.is_empty()).then(|| format!("I think: {reply}"))
    }

    /// Lines of visible text, split where a wide gap separates two labels.
    fn read(&self, image: &Image) -> Result<Vec<Control>> {
        let Some(engine) = &self.ocr else { return Ok(Vec::new()) };
        let by = if image.width < 1000 { 2 } else { 1 }; // small text reads better doubled
        let big = image.scaled(by);
        let writer = DataWriter::new()?;
        writer.WriteBytes(&big.bgra)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Bgra8,
            big.width as i32,
            big.height as i32,
        )?;
        let mut found: Vec<Control> = Vec::new();
        for line in engine.RecognizeAsync(&bitmap)?.join()?.Lines()? {
            let mut open = false;
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                let rect = [r.X, r.Y, r.X + r.Width, r.Y + r.Height].map(|v| v as i32 / by as i32);
                let text = word.Text()?.to_string();
                match found.last_mut().filter(|c| open && rect[0] - c.rect[2] < rect[3] - rect[1]) {
                    Some(last) => {
                        last.name = format!("{} {text}", last.name);
                        last.rect = [last.rect[0], last.rect[1].min(rect[1]), rect[2], last.rect[3].max(rect[3])];
                    }
                    None => found.push(Control { kind: "button", name: text, rect }),
                }
                open = true;
            }
        }
        // Icons come out as a stray letter; leave those for the vision model.
        found.retain(|c| c.name == "?" || c.name.chars().filter(|c| c.is_alphanumeric()).count() > 1);
        found.truncate(80);
        Ok(found)
    }
}

/// Whether the text at a point, if there is any, carries what sets the request apart.
fn fits_there(words: &str, lines: &[Control], (x, y): (i32, i32)) -> bool {
    let others: Vec<&str> = lines.iter().map(|l| l.name.as_str()).collect();
    let at =
        lines.iter().find(|l| x >= l.rect[0] - 6 && x <= l.rect[2] + 6 && y >= l.rect[1] - 6 && y <= l.rect[3] + 6);
    at.is_none_or(|line| planner::fits_request(words, &line.name, &others))
}

/// The point in the picture to click for this, or nothing if the model says it cannot
/// be done here. Measured on 192 present and 156 absent items: 87% right, 95% of the
/// absent refused. There is no useful confidence in it beyond the "No".
fn spot(brain: &Brain, image: &Image, asked: &str) -> Result<Option<(i32, i32)>> {
    let reply = brain.point(&image.fit(SPOT_WIDTH).data_url(), asked)?;
    Ok(read_point(&reply, image.width, image.height))
}

/// `[x,y]` on a 0 to 1000 grid, kept inside the picture.
fn read_point(reply: &str, width: usize, height: usize) -> Option<(i32, i32)> {
    let inside = reply.split_once('[')?.1.split_once(']')?.0;
    let (x, y) = inside.split_once(',')?;
    let at = |n: &str, size: usize| {
        let n: usize = n.trim().parse().ok()?;
        Some((n.min(1000) * size / 1000).min(size.saturating_sub(1)) as i32)
    };
    Some((at(x, width)?, at(y, height)?))
}

/// A small patch about the point: what is pressed, and what must still look the same.
fn around((x, y): (i32, i32), width: usize, height: usize) -> [i32; 4] {
    [(x - 12).max(0), (y - 12).max(0), (x + 12).min(width as i32), (y + 12).min(height as i32)]
}

/// The model's pick from a list. Only something to click or type into counts.
fn decide(brain: &Brain, seen: &[Control], words: &str) -> Result<Option<Command>> {
    let reply = brain.command(&planner::listing(seen), words)?;
    Ok(reply.and_then(|r| planner::parse(&r, seen)).filter(|c| matches!(c.action, Action::Click | Action::Type(_))))
}

/// Keep the pixels and move the box from picture to screen coordinates.
fn found(image: &Image, mut command: Command, by: &'static str) -> Option<Found> {
    let target = command.target.as_mut()?;
    target.rect = [
        target.rect[0] + image.left,
        target.rect[1] + image.top,
        target.rect[2] + image.left,
        target.rect[3] + image.top,
    ];
    let pixels = image.on_screen(target.rect);
    Some(Found { command, pixels, by })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Tree;

    #[test]
    fn text_at_the_point_must_be_what_was_asked_for() {
        let lines = [Control { kind: "button", name: "START GAME".into(), rect: [100, 100, 220, 130] }];
        assert!(!fits_there("click load game", &lines, (160, 115)));
        assert!(fits_there("click start game", &lines, (160, 115)));
        // Nothing written there: the picture model's word is all there is.
        assert!(fits_there("click load game", &lines, (600, 600)));
    }

    #[test]
    fn a_point_is_read_and_kept_inside_the_picture() {
        assert_eq!(read_point(r#"Yes. {"point_2d":[500,250]}"#, 2000, 1000), Some((1000, 250)));
        assert_eq!(read_point(r#"Yes. {"point_2d":[999,1000]}"#, 100, 100), Some((99, 99)));
        for reply in ["No", "Yes.", r#"Yes. {"point_2d":[5"#] {
            assert_eq!(read_point(reply, 100, 100), None, "{reply}");
        }
    }

    /// The model on the test's own windows, asked both ways. `POINTS` is a file of
    /// `window title<TAB>said<TAB>label it should land on, or -`.
    /// `POINTS=<file> THEATR_LIVE=1 cargo test vision::tests::on_screen -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn on_screen() {
        let cases = std::fs::read_to_string(std::env::var("POINTS").expect("POINTS")).unwrap();
        let (brain, vision, screen) = (Brain::start().unwrap(), Vision::new(), platform::Screen::new().unwrap());
        // Per way of asking: right, wrong, missed; refused and pressed of the absent.
        let mut tally = [[0usize; 5]; 2];
        let mut times = Vec::new();
        for line in cases.lines().filter(|l| !l.trim().is_empty()) {
            let f: Vec<&str> = line.split('\t').collect();
            let (title, said, truth) = (f[0], f[1], f[2]);
            let Some(window) =
                crate::desktop::windows().into_iter().find(|w| w.title.starts_with(title)).map(|w| w.window)
            else {
                let ours: Vec<String> = crate::desktop::windows()
                    .into_iter()
                    .map(|w| w.title)
                    .filter(|t| t.contains("theatr-live"))
                    .collect();
                println!("{title} not found among {ours:?}");
                continue;
            };
            assert!(crate::desktop::bring_front(window), "{title}");
            std::thread::sleep(std::time::Duration::from_millis(500));
            let image = platform::capture(window).unwrap();
            let tree: Tree = screen.tree(window).unwrap();
            let lines = vision.read(&image).unwrap();
            let low = truth.to_lowercase();
            let mut places: Vec<[i32; 4]> = tree
                .controls(500)
                .into_iter()
                .filter(|c| c.name.to_lowercase().contains(&low))
                .map(|c| [c.rect[0] - image.left, c.rect[1] - image.top, c.rect[2] - image.left, c.rect[3] - image.top])
                .collect();
            places.extend(lines.iter().filter(|l| l.name.to_lowercase().contains(&low)).map(|l| l.rect));
            assert!(truth == "-" || !places.is_empty(), "{said}: nothing on screen is labelled {truth}");
            let wanted = planner::target_phrase(said).unwrap_or_else(|| said.into());
            for (way, asked) in [wanted.as_str(), said].into_iter().enumerate() {
                let start = std::time::Instant::now();
                let at = spot(&brain, &image, asked).unwrap();
                times.push(start.elapsed().as_millis());
                // As the app would: the tree's name at the point has to fit.
                let at = at.filter(|&(x, y)| {
                    tree.under(x + image.left, y + image.top).is_none_or(|name| planner::mentions(said, &name))
                });
                let slot = match at {
                    Some((x, y)) if truth == "-" => {
                        let _ = (x, y);
                        4
                    }
                    Some((x, y)) => usize::from(
                        !places.iter().any(|r| x >= r[0] - 8 && x <= r[2] + 8 && y >= r[1] - 8 && y <= r[3] + 8),
                    ),
                    None if truth == "-" => 3,
                    None => 2,
                };
                tally[way][slot] += 1;
                println!(
                    "{} {said:?} [{}] -> {at:?} {}",
                    title,
                    ["phrase", "sentence"][way],
                    ["right", "WRONG", "missed", "refused", "PRESSED ABSENT"][slot]
                );
            }
        }
        times.sort();
        for (way, t) in ["phrase", "sentence"].iter().zip(tally) {
            println!("{way}: right {} wrong {} missed {} | absent refused {} pressed {}", t[0], t[1], t[2], t[3], t[4]);
        }
        println!("p50 {} ms p95 {} ms", times[times.len() / 2], times[times.len() * 95 / 100]);
    }
}

/// What preparing a picture costs, without the model or the screen.
/// `cargo test --release picture_cost -- --ignored --nocapture`
#[cfg(test)]
mod cost {
    #[test]
    #[ignore]
    fn picture_cost() {
        let (width, height) = (1920, 1040);
        let bgra = (0..width * height * 4).map(|i| (i % 251) as u8).collect();
        let image = crate::platform::Image { bgra, width, height, left: 0, top: 0 };
        let start = std::time::Instant::now();
        let small = image.fit(super::SPOT_WIDTH);
        let fit = start.elapsed().as_millis();
        let url = small.data_url();
        println!("fit {fit} ms, encode {} ms, {} KB", start.elapsed().as_millis() - fit, url.len() / 1024);
    }
}
