//! Where the models, runtimes and logs live. Each path can be overridden.
use std::path::PathBuf;

use crate::settings;

fn overridden(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from)
}

pub fn models() -> PathBuf {
    overridden("THEATR_MODELS").unwrap_or_else(|| settings::get().models_dir.clone())
}

/// An engine or runtime chosen by hand instead of the one setup downloads.
pub fn own_engine() -> Option<PathBuf> {
    overridden("THEATR_LLAMA")
}

pub fn own_runtime() -> Option<PathBuf> {
    overridden("THEATR_ORT")
}

pub fn llama_server() -> PathBuf {
    own_engine().unwrap_or_else(|| models().join("engine").join("llama-server.exe"))
}

pub fn onnxruntime() -> PathBuf {
    own_runtime().unwrap_or_else(|| models().join("runtime").join("onnxruntime.dll"))
}

/// Outside roaming data: logs hold what was said and seen, so they stay on this computer.
pub fn logs() -> PathBuf {
    #[cfg(test)]
    if let Some(data) = crate::fence::data() {
        return data;
    }
    settings::local_data().join("logs")
}
