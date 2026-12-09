//! Answers are kept on disk, so asking the same thing twice costs nothing.

use super::Options;
use crate::model::AiSettings;
use serde_json::Value;
use std::fs;

/// The name an answer is kept under: the same address, model and question
/// give the same name.
pub(super) fn key_of(settings: &AiSettings, model: &str, question: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    for part in [settings.url.as_str(), model, question] {
        hasher.update(part.as_bytes());
        hasher.update(&[0]);
    }
    hasher.finalize().to_hex().as_str()[..32].to_string()
}

/// The answer kept under `key`, if there is one.
pub(super) fn kept(options: &Options, key: &str) -> Option<Value> {
    if options.fresh {
        return None;
    }
    let bytes = fs::read(options.keep_in.as_ref()?.join(format!("{key}.json"))).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Keeps an answer for next time. A failure here does not fail the check.
pub(super) fn keep(options: &Options, key: &str, answer: &Value) {
    let Some(dir) = &options.keep_in else { return };
    let tmp = dir.join(format!("{key}.{}.tmp", std::process::id()));
    let written = fs::create_dir_all(dir)
        .and_then(|_| fs::write(&tmp, answer.to_string()))
        .and_then(|_| fs::rename(&tmp, dir.join(format!("{key}.json"))));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
}
