//! Settings: one short page. Changes are saved at once; the bar at the foot
//! appears only when something failed or a restart is needed.
use eframe::egui;

use super::{kit, Args, Page};
use crate::settings::{self, shortcut_label, Settings, SHORTCUTS};
use crate::update::{Status, Updater};
use crate::{app_win, personal};

pub struct Preferences {
    settings: Settings,
    saved: Settings,
    forgetting: bool, // the same, for the memory
    forgotten: bool,
    message: String, // only ever something that failed
    restart: bool,   // something changed that the running agent has not read
    updater: Updater,
}

impl Preferences {
    pub fn new(args: &Args) -> Self {
        let settings = Settings::load();
        let updater = Updater::new();
        // for screenshots of the row: --page update-available and the like
        if let (Some(_), Some(page)) = (&args.shot, &args.page) {
            if let Some(status) = posed(page) {
                updater.pose(status);
            }
        }
        Preferences {
            saved: settings.clone(),
            settings,
            forgetting: false,
            forgotten: false,
            message: String::new(),
            restart: false,
            updater,
        }
    }

    fn page(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        kit::group(ui, |ui| {
            kit::row(
                ui,
                "Start and stop listening",
                "Shows the pill; press again to hide it and close the microphone",
                |ui| {
                    let mut now = SHORTCUTS.iter().position(|k| *k == s.shortcut).unwrap_or(0);
                    let options: Vec<(usize, &str)> = SHORTCUTS.iter().map(|k| shortcut_label(k)).enumerate().collect();
                    kit::choose(ui, "shortcut", &mut now, &options);
                    s.shortcut = SHORTCUTS[now].into();
                },
            );
            kit::divider(ui);
            kit::row(ui, "Start with Windows", "", |ui| {
                kit::switch(ui, &mut s.start_with_windows, "Start with Windows");
            });
            kit::divider(ui);
            kit::row(ui, "Ask before risky actions", "Waits before delete, send or pay", |ui| {
                kit::switch(ui, &mut s.confirm_risky, "Ask before risky actions");
            });
            kit::divider(ui);
            let (forgetting, forgotten) = (&mut self.forgetting, &mut self.forgotten);
            let message = &mut self.message;
            kit::row(ui, "Memory", "What you tell it about yourself, on this computer", |ui| {
                kit::switch(ui, &mut s.memory, "Memory");
                ui.add_space(8.0);
                if *forgetting {
                    if kit::destroy(ui, "Delete all") {
                        personal::clear(&settings::dir());
                        (*forgetting, *forgotten) = (false, true);
                    }
                    if kit::button(ui, "Cancel") {
                        *forgetting = false;
                    }
                } else {
                    if *forgotten {
                        kit::note(ui, "Cleared");
                    } else if kit::button(ui, "Clear…") {
                        *forgetting = true;
                    }
                    if kit::button(ui, "Open…") {
                        let shown =
                            personal::file(&settings::dir()).is_ok_and(|p| crate::app_win::launch("notepad.exe", p));
                        if !shown {
                            *message = "Could not open the memory file".into();
                        }
                    }
                }
            });
            kit::divider(ui);
            kit::row(ui, "Models and setup", "", |ui| {
                if kit::button(ui, "Open…") {
                    app_win::show_screen("setup", windows::core::w!("Theatr setup"));
                }
            });
            kit::divider(ui);
            version_row(ui, &self.updater);
        });
    }

    fn keep(&mut self) {
        if self.settings == self.saved {
            return;
        }
        let restart = needs_restart(&self.saved, &self.settings);
        self.message = match self.settings.save() {
            Ok(()) => {
                self.restart |= restart;
                String::new()
            }
            Err(e) => format!("Could not save: {e}"),
        };
        if self.settings.start_with_windows != self.saved.start_with_windows {
            if let Err(e) = app_win::set_start_with_windows(self.settings.start_with_windows) {
                self.message = format!("Could not change startup: {e}");
            }
        }
        self.saved = self.settings.clone();
    }

    /// Kept in view below the page: a failure, or what it takes to apply a change.
    fn status(&self, ui: &mut egui::Ui) {
        if self.message.is_empty() && !self.restart {
            return;
        }
        kit::footer_bar(ui, |ui| {
            if !self.message.is_empty() {
                kit::error(ui, &self.message);
            }
            if self.restart {
                kit::note(ui, "Quit Theatr from the tray and open it again to apply your changes.");
            }
        });
    }
}

/// The version, and everything about updating it, in one row.
fn version_row(ui: &mut egui::Ui, updater: &Updater) {
    let status = updater.status();
    let shown = |tag: &str| tag.strip_prefix('v').unwrap_or(tag).to_string();
    let line = match &status {
        Status::Idle => String::new(),
        Status::NotSetUp => "Updates aren't set up yet".into(),
        Status::Checking => "Checking…".into(),
        Status::UpToDate => "You're up to date".into(),
        Status::Available(tag) => format!("Version {} is available", shown(tag)),
        Status::Downloading(percent) => format!("Downloading {percent}%"),
        Status::Ready { .. } => "Restart to finish".into(),
        Status::Restarting | Status::Restarted => "Restarting…".into(),
        Status::CheckFailed(why) => format!("Could not check. {why}"),
        Status::UpdateFailed(why) => why.clone(),
    };
    kit::row(ui, concat!("Version ", env!("CARGO_PKG_VERSION")), &line, |ui| match &status {
        Status::Available(tag) => {
            if kit::go(ui, "Update", true) {
                updater.download(tag.clone());
            }
        }
        Status::Ready { new, sha } => {
            if kit::go(ui, "Restart", true) {
                updater.restart(new.clone(), sha.clone());
            }
        }
        Status::Checking | Status::Downloading(_) | Status::Restarting | Status::Restarted => {}
        _ => {
            if kit::button(ui, "Check for updates") {
                updater.check();
            }
        }
    });
}

fn posed(page: &str) -> Option<Status> {
    Some(match page.strip_prefix("update-")? {
        "unset" => Status::NotSetUp,
        "checking" => Status::Checking,
        "current" => Status::UpToDate,
        "available" => Status::Available("v0.2.0".into()),
        "downloading" => Status::Downloading(42),
        "restart" => Status::Ready { new: Default::default(), sha: String::new() },
        "failed" => Status::CheckFailed("There is no internet connection.".into()),
        _ => return None,
    })
}

/// The pill re-reads the shortcut and listening choice, and startup belongs to
/// Windows. Everything else the agent reads only when it starts.
fn needs_restart(was: &Settings, now: &Settings) -> bool {
    let live = Settings {
        shortcut: now.shortcut.clone(),
        start_with_windows: now.start_with_windows,
        memory: now.memory,
        ..was.clone()
    };
    live != *now
}

impl Page for Preferences {
    fn draw(&mut self, ui: &mut egui::Ui) {
        match self.updater.status() {
            // the new version is in the tray: open its Settings in place of this one
            Status::Restarted => {
                app_win::spawn_self(&["settings"]);
                self.updater.pose(Status::Idle);
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            // closing now could leave the swap half done
            Status::Restarting if ui.ctx().input(|i| i.viewport().close_requested()) => {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            _ => {}
        }
        if matches!(self.updater.status(), Status::Checking | Status::Downloading(_) | Status::Restarting) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.status(ui);
        egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
            kit::column(ui, |ui| {
                kit::header(ui, "Settings");
                self.page(ui);
            });
        });
        if self.settings != self.saved {
            ui.ctx().request_repaint(); // so the status shows without another input
        }
        self.keep();
    }
}
