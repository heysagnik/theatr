//! Setup is one screen: it asks to download what is missing, shows one bar while
//! it does, and then says how to talk. Everything else is chosen for the person.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, vec2, Key, Layout};
use windows::core::w;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

use super::{kit, Args, Page};
use crate::download::{self, size_text, Job, State};
use crate::settings::{shortcut_label, Settings};
use crate::{app_win, audio};

/// The widest anything on the screen gets.
const WIDTH: f32 = 360.0;

#[derive(Clone, Copy, PartialEq)]
enum Hearing {
    Fine,
    Missing,
    Blocked,
}

struct Mic {
    _stream: Option<cpal::Stream>,
    level: Arc<AtomicU32>,
    state: Hearing,
    heard: bool,
    opened: Instant,
}

/// Has the person, or whoever runs the laptop, switched the microphone off for
/// desktop programs?
fn denied() -> bool {
    const STORE: windows::core::PCWSTR =
        w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone");
    const DESKTOP: windows::core::PCWSTR =
        w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged");
    [(HKEY_LOCAL_MACHINE, STORE), (HKEY_CURRENT_USER, STORE), (HKEY_CURRENT_USER, DESKTOP)].into_iter().any(
        |(root, key)| {
            let mut text = [0u16; 16];
            let mut size = 32u32;
            let got = unsafe {
                RegGetValueW(
                    root,
                    key,
                    w!("Value"),
                    RRF_RT_REG_SZ,
                    None,
                    Some(text.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            got.is_ok() && String::from_utf16_lossy(&text).trim_end_matches('\0') == "Deny"
        },
    )
}

impl Mic {
    fn with(stream: Option<cpal::Stream>, level: Arc<AtomicU32>, state: Hearing) -> Mic {
        Mic { _stream: stream, level, state, heard: false, opened: Instant::now() }
    }

    fn open() -> Mic {
        let level = Arc::new(AtomicU32::new(0));
        let shared = level.clone();
        let stream = audio::microphone(move |block| {
            let power = block.iter().map(|s| s * s).sum::<f32>() / block.len().max(1) as f32;
            shared.store(power.sqrt().to_bits(), Ordering::Relaxed);
        });
        let state = match &stream {
            _ if denied() => Hearing::Blocked,
            Ok(_) => Hearing::Fine,
            Err(e) if e.to_string().starts_with("no microphone") => Hearing::Missing,
            Err(_) => Hearing::Blocked,
        };
        Mic::with(stream.ok(), level, state)
    }
}

pub struct Setup {
    settings: Settings,
    installed: bool,
    job: Option<Arc<Job>>,
    mic: Option<Mic>,
    licences: bool,
    moved: bool,             // the folder was changed here: say where to
    preview: Option<String>, // drawing for a screenshot: touch nothing
    message: String,
    height: f32, // of the content last frame, to centre it
}

/// Left in the models folder while a download is unfinished, so that opening
/// setup again carries on.
fn marker(settings: &Settings) -> PathBuf {
    settings.models_dir.join("setup-unfinished")
}

impl Setup {
    pub fn new(args: &Args) -> Self {
        let settings = Settings::load();
        // what --page says matters only to a screenshot; old values mean nothing
        let preview = args.shot.is_some().then(|| args.page.clone().unwrap_or_default());
        let installed = match preview.as_deref() {
            Some("fresh" | "downloading" | "paused" | "error") => false,
            Some("ready" | "nomic" | "blocked") => true,
            _ => download::required_installed(&settings.models_dir),
        };
        let mut setup = Setup {
            installed,
            settings,
            job: None,
            mic: None,
            licences: false,
            moved: false,
            preview,
            message: String::new(),
            height: 0.0,
        };
        if setup.preview.is_none() && !setup.installed && marker(&setup.settings).is_file() {
            setup.begin();
        }
        setup
    }

    /// Also checks files that are already present.
    fn begin(&mut self) {
        // the folder is remembered now, so a closed window resumes into it
        let mut saved = Settings::load();
        saved.models_dir = self.settings.models_dir.clone();
        let marked = std::fs::create_dir_all(&saved.models_dir).and_then(|_| std::fs::write(marker(&saved), ""));
        self.message = match marked.and_then(|_| saved.save()) {
            Ok(()) => String::new(),
            Err(_) => "That folder can't be written to. Choose another.".into(),
        };
        if self.message.is_empty() {
            self.job = Some(download::start(download::catalogue(), self.settings.models_dir.clone()));
        }
    }

    fn change_folder(&mut self) {
        let Some(chosen) = app_win::pick_folder() else { return };
        self.settings.models_dir = chosen;
        self.installed = download::required_installed(&self.settings.models_dir);
        (self.job, self.moved) = (None, true);
        self.message.clear();
    }

    fn start(&mut self, ctx: &egui::Context) {
        let mut saved = Settings::load();
        saved.models_dir = self.settings.models_dir.clone();
        saved.setup_done = true;
        if saved.save().is_err() {
            self.message = "Your settings could not be saved.".into();
            return;
        }
        self.mic = None; // let go before the agent takes it
        app_win::spawn_self(&[]);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn links(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        let mut change = false;
        line(ui, &["Change folder", "Licences"], |ui| {
            change = kit::link(ui, "Change folder");
            if kit::link(ui, "Licences") {
                self.licences = !self.licences;
            }
        });
        if self.licences {
            let groups = download::catalogue();
            let names: Vec<&str> = groups.iter().map(|g| g.name).collect();
            line(ui, &names, |ui| {
                for g in &groups {
                    if kit::link(ui, g.name) {
                        app_win::open(g.licence);
                    }
                }
            });
        }
        if self.moved {
            kit::note(ui, &format!("Saves to {}", self.settings.models_dir.display()));
        }
        if change {
            self.change_folder();
        }
    }

    fn fresh(&mut self, ui: &mut egui::Ui, enter: bool) {
        kit::header(ui, "Set up Theatr");
        kit::para(ui, "Say what you want done. It all runs on this computer.");
        ui.add_space(24.0);
        let models = &self.settings.models_dir;
        let missing: u64 = match self.preview {
            Some(_) => download::catalogue().iter().map(|g| g.size()).sum(),
            None => download::catalogue().iter().flat_map(|g| &g.items).map(|i| i.size - i.have(models)).sum(),
        };
        if kit::go(ui, &format!("Download {}", size_text(missing)), true) || enter {
            self.begin();
        }
        if !self.message.is_empty() {
            ui.add_space(8.0);
            kit::error(ui, &self.message);
        }
        self.links(ui);
    }

    /// `have` of `size` bytes, in the state the job is in.
    fn downloading(&mut self, ui: &mut egui::Ui, have: u64, size: u64, state: State, enter: bool) {
        let paused = state == State::Paused;
        let failed = if let State::Failed(why) = &state { Some(why.clone()) } else { None };
        kit::header(ui, "Setting up Theatr");
        ui.add_space(16.0);
        kit::meter(ui, have as f32 / size.max(1) as f32);
        ui.add_space(8.0);
        if let Some(why) = &failed {
            kit::error(ui, why);
        } else {
            let amount = format!("{} of {}", size_text(have), size_text(size));
            kit::note(
                ui,
                &match state {
                    State::Checking => "Checking the files…".into(),
                    State::Unpacking => "Unpacking…".into(),
                    State::Paused => format!("Paused at {amount}"),
                    _ => format!("Downloading {amount}"),
                },
            );
        }
        ui.add_space(16.0);
        if failed.is_some() {
            if kit::go(ui, "Try again", true) || enter {
                self.begin();
            }
            self.links(ui);
            return;
        }
        if paused {
            if kit::go(ui, "Resume", true) || enter {
                self.begin();
            }
        } else if kit::button(ui, "Pause") {
            if let Some(job) = &self.job {
                job.control.store(download::PAUSE, Ordering::SeqCst);
            }
        }
        ui.add_space(16.0);
        kit::note(ui, "If you close this window, it carries on next time.");
    }

    fn ready(&mut self, ui: &mut egui::Ui, enter: bool) {
        let shortcut = shortcut_label(&self.settings.shortcut);
        kit::header(ui, &format!("Press {shortcut} and talk"));
        ui.add_space(8.0);
        let keys = kit::combination(&self.settings.shortcut);
        let width: f32 = keys.iter().map(|k| (measure(ui, k) + 16.0).max(24.0) + 4.0).sum();
        ui.allocate_ui_with_layout(vec2(width, 24.0), Layout::right_to_left(egui::Align::Center), |ui| {
            kit::keys(ui, &keys)
        });
        ui.add_space(24.0);

        let preview = self.preview.as_deref();
        // try again now and then, so a fix made in Windows shows by itself
        let stale = |m: &Mic| m.state != Hearing::Fine && m.opened.elapsed() > Duration::from_secs(2);
        if self.mic.as_ref().is_none_or(|m| preview.is_none() && stale(m)) {
            self.mic = Some(match preview {
                Some("nomic") => Mic::with(None, Arc::default(), Hearing::Missing),
                Some("blocked") => Mic::with(None, Arc::default(), Hearing::Blocked),
                Some(_) => Mic::with(None, Arc::new(AtomicU32::new(0.04f32.to_bits())), Hearing::Fine),
                None => Mic::open(),
            });
        }
        ui.ctx().request_repaint_after(Duration::from_millis(50));
        if let Some(mic) = &mut self.mic {
            match mic.state {
                Hearing::Fine => {
                    let level = f32::from_bits(mic.level.load(Ordering::Relaxed));
                    mic.heard |= level > 0.02;
                    kit::meter(ui, (level * 8.0).sqrt());
                    ui.add_space(8.0);
                    kit::note(ui, if mic.heard { "We can hear you" } else { "Say something" });
                }
                state => {
                    let (says, button, page) = if state == Hearing::Missing {
                        ("No microphone was found.", "Open sound settings", "ms-settings:sound")
                    } else {
                        (
                            "Windows is blocking the microphone.",
                            "Open microphone settings",
                            "ms-settings:privacy-microphone",
                        )
                    };
                    kit::error(ui, says);
                    ui.add_space(8.0);
                    if kit::button(ui, button) {
                        app_win::open(page);
                    }
                }
            }
        }
        ui.add_space(24.0);
        if kit::go(ui, "Start", true) || enter {
            self.start(ui.ctx());
        }
        if !self.message.is_empty() {
            ui.add_space(8.0);
            kit::error(ui, &self.message);
        }
    }
}

fn measure(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::FontId::proportional(12.0);
    ui.painter().layout_no_wrap(text.to_string(), font, egui::Color32::WHITE).size().x
}

/// Links side by side, centred.
fn line(ui: &mut egui::Ui, texts: &[&str], add: impl FnOnce(&mut egui::Ui)) {
    // a link is as wide as its text, tracking included
    let width: f32 = texts.iter().map(|t| measure(ui, t) * 1.02 + 8.0).sum::<f32>() - 8.0;
    ui.allocate_ui_with_layout(vec2(width, 32.0), Layout::left_to_right(egui::Align::Center), add);
}

impl Page for Setup {
    fn draw(&mut self, ui: &mut egui::Ui) {
        // what the job says, or what a screenshot asks for
        let total = || download::catalogue().iter().map(|g| g.size()).sum::<u64>();
        let mut shown = None;
        match self.preview.as_deref() {
            Some("downloading") => shown = Some((total() * 42 / 100, total(), State::Downloading)),
            Some("paused") => shown = Some((total() * 42 / 100, total(), State::Paused)),
            Some("error") => {
                shown = Some((total() * 42 / 100, total(), State::Failed("There is no internet connection.".into())))
            }
            _ => {}
        }
        if let Some(job) = &self.job {
            let (progress, ended) = job.snapshot();
            if ended && progress.iter().all(|p| p.state == State::Done) {
                let _ = std::fs::remove_file(marker(&self.settings));
                (self.job, self.installed) = (None, true);
            } else {
                let failed = progress.iter().find(|p| matches!(p.state, State::Failed(_)));
                let busy = progress.iter().find(|p| p.state != State::Done);
                let state = failed.or(busy).map_or(State::Waiting, |p| p.state.clone());
                // between files, or checking the last one, the job has not ended yet
                let have = progress.iter().map(|p| p.have).sum();
                shown = Some((have, progress.iter().map(|p| p.size).sum(), state));
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
        }
        if shown.is_some() || !self.installed {
            self.mic = None; // the microphone is only open on the last screen
        }
        // Enter is the main button, unless the keyboard is on something else
        let enter = ui.input(|i| i.key_pressed(Key::Enter)) && ui.memory(|m| m.focused().is_none());

        egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let room = ui.available_height();
                ui.add_space(((room - self.height) / 2.0).max(16.0));
                let side = ((ui.available_width() - WIDTH) / 2.0).max(0.0);
                let drawn = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(side);
                    ui.allocate_ui_with_layout(vec2(WIDTH, 0.0), Layout::top_down(egui::Align::Center), |ui| {
                        ui.set_width(WIDTH);
                        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                        match shown {
                            Some((have, size, state)) => self.downloading(ui, have, size, state, enter),
                            None if self.installed => self.ready(ui, enter),
                            None => self.fresh(ui, enter),
                        }
                    });
                });
                let height = drawn.response.rect.height();
                if (height - self.height).abs() > 0.5 {
                    self.height = height;
                    ui.ctx().request_repaint();
                }
                ui.add_space(16.0);
            });
        });
    }
}
