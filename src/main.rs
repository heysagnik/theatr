//! Voice computer-use agent. Every model runs on this machine.
// A windowed program: Windows opens no terminal for it, whichever screen comes first.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod agent;
mod app_win;
mod assistant;
mod audio;
mod choose;
mod clock;
mod config;
mod cursor;
mod desktop;
mod dictation;
mod digest;
mod download;
mod drive;
mod e2e;
mod ears;
#[cfg(test)]
mod fence;
mod files;
mod flows;
mod glass;
mod harness;
mod icon;
mod intent;
mod know;
#[cfg(test)]
mod live;
mod logs;
mod models;
mod personal;
mod pill;
mod planner;
mod platform;
mod route;
mod settings;
mod settle;
mod shortcuts;
mod tree;
mod ui_app;
mod update;
mod vision;

use std::io::BufRead;
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::time::Duration;

use agent::{Agent, Options, Voice};

const HELP: &str = "theatr [e2e] [options]

  (no command)   listen and act; opens setup if models are missing
  setup          choose and download the models
  settings       change settings
  demo           show every pill state, no models (--png DIR [--light] [--scale N],
                 --seconds N)
  e2e            play the recorded commands against the test app and score them

  --no-pill      no on-screen pill, console only
  --typed        type commands instead of speaking
  --dry-run      decide, but never click or type
  --practice     act on the test app only (the default is any window)
  --no-vision    never look at a screenshot; use the control list only
  --sequential   plan only after the sentence ends
  --no-confirm   do not pause before delete, send, ...
  --stt-gpu      run speech recognition on the GPU (faster, about 0.9 GB more)
  --background   start hidden in the tray (used by Start with Windows)

Alt+Space (or the shortcut chosen in Settings) shows or hides the pill; hiding
it leaves Theatr in the tray, whose menu opens the other screens and quits.
Push the mouse into the top-left corner to stop what it is doing; Ctrl+Alt+Q quits.";

fn run() -> models::Result<bool> {
    let mut options = Options::default();
    let (mut test, mut typed, mut gpu_speech) = (false, false, false);
    let mut practice = false;
    let mut no_pill = false;
    let mut background = false;
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|a| a == "demo") {
        args.next();
        platform::dpi_aware();
        let (mut png, mut light, mut scale, mut seconds) = (None, false, 1.0, None);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or("missing value");
            match arg.as_str() {
                "--png" => png = Some(std::path::PathBuf::from(value()?)),
                "--light" => light = true,
                "--scale" => scale = value()?.parse()?,
                "--seconds" => seconds = Some(value()?.parse()?),
                other => return Err(format!("unknown option {other}\n\n{HELP}").into()),
            }
        }
        match png {
            Some(dir) => pill::snapshots(&dir, light, scale)?,
            None => pill::demo(seconds)?,
        }
        return Ok(true);
    }
    // App windows are their own process, so they cost nothing when closed.
    if let Some(page) = args.peek().and_then(|a| ui_app::Window::parse(a)) {
        args.next();
        ui_app::run(page, args.collect())?;
        return Ok(true);
    }
    if std::env::args().skip(1).all(|a| a == "--background") && !download::required_installed(&config::models()) {
        ui_app::run(ui_app::Window::Setup, Vec::new())?;
        return Ok(true);
    }
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "e2e" => test = true,
            // Test aid: what each phrase would pick in a window. Never clicks.
            "look" => {
                platform::dpi_aware();
                let title = args.next().ok_or("look needs a window title")?;
                agent::look(&title, args)?;
                return Ok(true);
            }
            "--typed" => typed = true,
            "--no-pill" => no_pill = true,
            "--dry-run" => options.dry_run = true,
            "--anywhere" => options.anywhere = true,
            "--practice" => practice = true,
            "--no-vision" => options.no_vision = true,
            "--sequential" => options.sequential = true,
            "--no-confirm" => options.no_confirm = true,
            "--stt-gpu" => gpu_speech = true,
            "--background" => background = true,
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(true);
            }
            other => return Err(format!("unknown option {other}\n\n{HELP}").into()),
        }
    }
    platform::dpi_aware();
    if test {
        return e2e::run(options, gpu_speech);
    }

    if !typed && !no_pill {
        // sign-in must not pop up a pill the person has hidden
        if pill::already_running(!background) {
            return Ok(true);
        }
    }
    let chosen = settings::get();
    if chosen.start_with_windows && !typed && !no_pill {
        std::thread::spawn(app_win::upgrade_start_with_windows);
    }
    gpu_speech |= chosen.speech_gpu;
    options.no_confirm |= !chosen.confirm_risky;
    options.confirm_secs = chosen.confirm_secs;
    options.history = chosen.keep_history;
    // Acts on whichever window is in front, unless Settings limits it to some apps.
    if practice {
        options.anywhere = false;
    } else if chosen.setup_done && chosen.limit_apps && !options.anywhere {
        options.allowed = Some(chosen.allowed_apps.clone());
    } else {
        options.anywhere = true;
    }

    logs::keep_a_week();
    let agent = Agent::start(options)?;
    let mic = std::sync::Arc::new(pill::Mic::default());
    let face = (!no_pill && !typed).then(|| agent.clone());
    // closed until the pill is up
    mic.asleep.store(face.is_some(), Ordering::Relaxed);
    if typed {
        println!("Type a command, then click the target window within 3 seconds.");
        std::thread::spawn(move || {
            for (number, line) in std::io::stdin().lock().lines().map_while(Result::ok).enumerate() {
                std::thread::sleep(Duration::from_secs(3));
                agent.on_speech();
                agent.on_guess(number as u64 + 1, &line, true);
            }
        });
    } else {
        let ears = ears::Ears::new()?;
        let (send, receive) = channel::<Vec<f32>>();
        let listening = mic.clone();
        std::thread::spawn(move || listening.capture(send));
        // the pill is on screen while the speech model loads
        let loading = mic.clone();
        loading.loading.store(true, Ordering::Relaxed);
        let mic = loading.clone();
        std::thread::spawn(move || match models::Speech::start(gpu_speech) {
            Ok(speech) => {
                loading.loading.store(false, Ordering::Relaxed);
                println!("Listening.");
                ears.listen(receive, &mut pill::Gated::new(Voice { agent, speech }, mic));
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        });
    }
    if let Some(agent) = face {
        pill::run(agent, mic)?;
        return Ok(true);
    }
    while !platform::quit_keys() {
        std::thread::sleep(Duration::from_millis(50));
    }
    logs::note("quit", serde_json::json!({"by": "Ctrl+Alt+Q"}));
    Ok(true)
}

fn main() -> std::process::ExitCode {
    app_win::use_terminal();
    // The models are ended by the job object, so returning is enough.
    match run() {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::from(1),
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::from(2)
        }
    }
}
