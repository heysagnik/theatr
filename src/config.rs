//! Where the models, runtimes and logs live. Each path can be overridden.
use std::path::PathBuf;

use crate::settings;

fn overridden(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from)
}

pub fn models() -> PathBuf {
    overridden("THEATR_MODELS").unwrap_or_else(|| settings::get().models_dir.clone())
}

pub fn llama_server() -> PathBuf {
    overridden("THEATR_LLAMA").unwrap_or_else(|| models().join("engine").join("llama-server.exe"))
}

pub fn onnxruntime() -> PathBuf {
    overridden("THEATR_ORT").unwrap_or_else(|| models().join("runtime").join("onnxruntime.dll"))
}

/// Outside roaming data: logs hold what was said and seen, so they stay on this computer.
pub fn logs() -> PathBuf {
    #[cfg(test)]
    if let Some(data) = crate::fence::data() {
        return data;
    }
    settings::local_data().join("logs")
}
