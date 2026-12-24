//! The setup and settings windows. Each runs as its own process.
mod kit;
mod preferences;
mod setup;

use std::path::PathBuf;

use eframe::egui;

#[derive(Clone, Copy)]
pub enum Window {
    Setup,
    Settings,
}

impl Window {
    pub fn parse(word: &str) -> Option<Window> {
        match word {
            "setup" => Some(Window::Setup),
            "settings" => Some(Window::Settings),
            
            _ => None,
        }
    }
}

/// `--shot FILE [--page STATE] [--light] [--scale N]` draws one window, saves it
/// and leaves; STATE picks what to draw and means nothing without `--shot`.
#[derive(Clone, Default)]
struct Args {
    shot: Option<PathBuf>,
    page: Option<String>,
    light: bool,
    maximized: bool,
    scale: Option<f32>, // text size for screenshots, as Windows' 1.0 to 2.0
}

struct Host {
    page: Box<dyn Page>,
    args: Args,
    frames: u32,
    title: &'static str,
}

trait Page {
    fn draw(&mut self, ui: &mut egui::Ui);
}

impl eframe::App for Host {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // follows Windows; --light is for screenshots
        ctx.set_theme(if self.args.light { egui::ThemePreference::Light } else { egui::ThemePreference::System });
        ui.painter().rect_filled(ui.max_rect(), 0.0, kit::palette(ui).panel);
        // cheap, and follows a change of theme while the window is open
        kit::caption(self.title, kit::palette(ui));
        self.page.draw(ui);
        if let Some(path) = self.args.shot.clone() {
            self.frames += 1;
            if self.frames == 30 {
                let done = ctx.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
                    let [w, h] = image.resolution();
                    let px = image.pixels().iter().map(|p| p.to_array()).collect();
                    if let Err(e) = crate::glass::save_png(&path, &crate::glass::Canvas { w, h, px }) {
                        eprintln!("{e}");
                    }
                    done.send_viewport_cmd(egui::ViewportCommand::Close);
                })));
            }
            ctx.request_repaint();
        }
    }
}

pub fn run(window: Window, rest: Vec<String>) -> crate::models::Result<()> {
    let mut args = Args::default();
    let mut rest = rest.into_iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--shot" => args.shot = rest.next().map(PathBuf::from),
            "--page" => args.page = rest.next(),
            "--light" => args.light = true,
            "--maximized" => args.maximized = true,
            "--scale" => args.scale = rest.next().and_then(|v| v.parse().ok()),
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    let title = match window {
        Window::Setup => "Theatr setup",
        Window::Settings => "Theatr settings",
        
    };
    // one setup window: two would download into the same files
    if matches!(window, Window::Setup) && args.shot.is_none() {
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};
        if let Ok(open) = unsafe { FindWindowW(None, windows::core::w!("Theatr setup")) } {
            let _ = unsafe { SetForegroundWindow(open) };
            return Ok(());
        }
    }
    let icon = egui::IconData { rgba: crate::icon::rgba(64), width: 64, height: 64 };
    let (size, least) = match window {
        Window::Settings => ([640.0, 560.0], [560.0, 440.0]),
        Window::Setup => ([480.0, 420.0], [440.0, 400.0]),
    };
    // a screenshot stays out of the way: not focused, and not on the taskbar
    let quiet = args.shot.is_some();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_min_inner_size(least)
            .with_maximized(args.maximized)
            .with_active(!quiet)
            .with_taskbar(!quiet)
            .with_icon(icon),
        renderer: eframe::Renderer::Glow,
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            kit::style(&cc.egui_ctx);
            if let Some(scale) = args.scale {
                let native = cc.egui_ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0);
                cc.egui_ctx.set_zoom_factor(scale / native);
                // in points at the new zoom, so the window is `size` at that scale
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size.into()));
            }
            let page: Box<dyn Page> = match window {
                Window::Setup => Box::new(setup::Setup::new(&args)),
                Window::Settings => Box::new(preferences::Preferences::new(&args)),
                
            };
            Ok(Box::new(Host { page, args, frames: 0, title }))
        }),
    )
    .map_err(|e| format!("could not open the window: {e}").into())
}
