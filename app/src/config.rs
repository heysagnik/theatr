//! Where the models and runtimes live. Each path can be overridden.
use std::path::PathBuf;

use crate::settings;

fn path(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(default))
}

/// The copy setup downloaded, if there is one, else the development one.
fn downloaded(var: &str, inside: &str, otherwise: &str) -> PathBuf {
    let own = models().join(inside);
    match std::env::var_os(var) {
        None if own.is_file() => own,
        _ => path(var, otherwise),
    }
}

pub fn llama_server() -> PathBuf {
    downloaded("THEATR_LLAMA", r"engine\llama-server.exe", r"D:\theatr-tools\llama\llama-server.exe")
}

pub fn models() -> PathBuf {
    std::env::var_os("THEATR_MODELS").map(PathBuf::from).unwrap_or_else(|| settings::get().models_dir.clone())
}

pub fn onnxruntime() -> PathBuf {
    downloaded("THEATR_ORT", r"runtime\onnxruntime.dll", r"D:\theatr-tools\runtime\onnxruntime.dll")
}

/// The project folder: test app, logs and results.
pub fn project() -> PathBuf {
    path("THEATR_PROJECT", concat!(env!("CARGO_MANIFEST_DIR"), r"\.."))
}

pub fn logs() -> PathBuf {
    #[cfg(test)]
    if let Some(data) = crate::fence::data() {
        return data;
    }
    project().join("app").join("logs")
}
