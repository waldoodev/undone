//! Newer versions: finding out that there is one, and installing it.
//!
//! The project publishes each version as a release: one download per
//! system, `SHA256SUMS.txt` with their checksums, and `VERSION.txt` with the
//! version's number. The newest release has a fixed address
//! (`releases/latest/download/...`), so nothing is asked of GitHub's API.
//!
//! What goes out is one small request for `VERSION.txt`, at most once a
//! day, made by the watcher in the background. Nothing about the person or
//! their files is sent. `undone update off` stops it.

use crate::engine::{Error, Result, now_ms};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io::Read};

/// This program's own version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The file in the history folder that remembers the last look.
const STATE: &str = "update.json";
/// How long one look lasts.
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// No download is larger than this.
const MAX_BYTES: u64 = 128 * 1024 * 1024;

pub use crate::model::Updates;

/// The mode that is set, read without opening the history (the watcher
/// asks, and must never wait for whoever is using it).
pub fn mode(home: &Path) -> Updates {
    fs::read_to_string(home.join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|config| serde_json::from_value(config.get("updates")?.clone()).ok())
        .unwrap_or_default()
}

/// Where the newest release is: what `UNDONE_FROM` names (a folder or a
/// web address that holds the downloads: a mirror, a copy, a test), else
/// the project's own releases. `None`: this build was not told where the
/// project is published.
pub fn source() -> Option<String> {
    if let Some(from) = std::env::var("UNDONE_FROM")
        .ok()
        .filter(|from| !from.is_empty())
    {
        return Some(from.trim_end_matches('/').to_string());
    }
    if REPOSITORY.is_empty() {
        return None;
    }
    Some(format!(
        "{}/releases/latest/download",
        REPOSITORY.trim_end_matches('/')
    ))
}

/// The download that fits this build, as the releases name it.
fn download_name() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("undone-x86_64-pc-windows-msvc.zip")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("undone-aarch64-apple-darwin.tar.gz")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("undone-x86_64-apple-darwin.tar.gz")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("undone-x86_64-unknown-linux-musl.tar.gz")
    } else {
        None
    }
}

fn is_web(source: &str) -> bool {
    source.starts_with("http://") || source.starts_with("https://")
}

/// One file of the release, from the web or from a folder.
fn fetch(source: &str, file: &str) -> Result<Vec<u8>> {
    if !is_web(source) {
        let path = Path::new(source).join(file);
        return fs::read(&path).map_err(|error| Error(format!("{}: {error}", path.display())));
    }
    let address = format!("{source}/{file}");
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build();
    let response = agent
        .get(&address)
        .call()
        .map_err(|error| Error(format!("cannot download {address}: {error}")))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| Error(format!("cannot download {address}: {error}")))?;
    Ok(bytes)
}

/// The numbers of a version: "v0.12.3" is [0, 12, 3].
fn numbers(version: &str) -> Vec<u64> {
    version
        .trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .map_while(|part| part.parse().ok())
        .collect()
}

/// True when `latest` is a later version than `current`.
pub fn newer(latest: &str, current: &str) -> bool {
    let (latest, current) = (numbers(latest), numbers(current));
    !latest.is_empty() && latest > current
}

/// What the last look found.
#[derive(Serialize, Deserialize, Default)]
struct Seen {
    checked_ms: i64,
    latest: String,
    /// Why the automatic install of `latest` did not work, if it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

fn seen(home: &Path) -> Option<Seen> {
    serde_json::from_str(&fs::read_to_string(home.join(STATE)).ok()?).ok()
}

fn remember(home: &Path, seen: &Seen) {
    // Not being able to remember is no reason to fail.
    if let Ok(text) = serde_json::to_string(seen) {
        let _ = fs::write(home.join(STATE), text);
    }
}

/// A newer version the last look found, if there is one. Reads a small
/// file; asks nobody.
pub fn known_newer(home: &Path) -> Option<String> {
    let seen = seen(home)?;
    newer(&seen.latest, VERSION).then_some(seen.latest)
}

/// Why the last automatic install did not work, if it did not.
pub fn problem(home: &Path) -> Option<String> {
    let seen = seen(home)?;
    newer(&seen.latest, VERSION).then_some(seen.problem?)
}

/// True when the last look is more than a day old (or there never was one).
pub fn due(home: &Path) -> bool {
    seen(home).is_none_or(|seen| now_ms() - seen.checked_ms > DAY_MS)
}

/// Asks which version is the newest, and remembers the answer.
pub fn look(home: &Path, source: &str) -> Result<String> {
    let text = String::from_utf8_lossy(&fetch(source, "VERSION.txt")?).into_owned();
    let latest = text.trim().trim_start_matches('v').to_string();
    if numbers(&latest).is_empty() {
        return Err(Error(format!(
            "{source} does not say which version it holds"
        )));
    }
    remember(
        home,
        &Seen {
            checked_ms: now_ms(),
            latest: latest.clone(),
            problem: None,
        },
    );
    Ok(latest)
}

/// What the background watcher does about newer versions, for as long as
/// it runs: one look a day, and with `undone update auto` the install. A
/// thread of its own, so a slow network never holds the watcher up. After
/// an install the watcher sees that its program file is another one and
/// hands over to it.
pub fn in_background(home: PathBuf) {
    std::thread::spawn(move || {
        // Not in the first moments: a watcher that is only started for a
        // command or a test is gone again by then.
        std::thread::sleep(Duration::from_secs(20));
        loop {
            if mode(&home) != Updates::Off
                && due(&home)
                && let Some(source) = source()
                && let Ok(latest) = look(&home, &source)
                && newer(&latest, VERSION)
                && mode(&home) == Updates::Auto
                && let Err(error) = install(&source)
            {
                remember(
                    &home,
                    &Seen {
                        checked_ms: now_ms(),
                        latest,
                        problem: Some(error.to_string()),
                    },
                );
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

/// SHA-256 of `data`, as the 64 hex digits `SHA256SUMS.txt` holds.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    // The message, a 1 bit, zeros, and its length in bits: whole blocks of 64 bytes.
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());

    for block in message.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (value, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *value = value.wrapping_add(add);
        }
    }
    state.iter().map(|word| format!("{word:08x}")).collect()
}

/// The checksum `SHA256SUMS.txt` lists for `file`.
fn listed_sum(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, name) = line.trim().split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file).then(|| sum.to_ascii_lowercase())
    })
}

/// Unpacks a download with the system's own `tar` (Windows has one since
/// 2018, and it reads .zip too).
fn unpack(archive: &Path, into: &Path) -> Result<()> {
    let tar = if cfg!(windows) {
        std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("System32").join("tar.exe"))
            .filter(|tar| tar.is_file())
            .unwrap_or_else(|| PathBuf::from("tar"))
    } else {
        PathBuf::from("tar")
    };
    let done = std::process::Command::new(&tar)
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| {
            Error(format!(
                "cannot unpack the download ({}): {error}",
                tar.display()
            ))
        })?;
    if !done.status.success() {
        return Err(Error(format!(
            "cannot unpack the download: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        )));
    }
    Ok(())
}

/// What a program file says its version is, or `None` when it does not
/// start on this computer.
fn version_of(program: &Path) -> Option<String> {
    let done = std::process::Command::new(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let said = String::from_utf8_lossy(&done.stdout).trim().to_string();
    (done.status.success() && !said.is_empty()).then_some(said)
}

/// Puts `new` where this program's own file is. A program that is running
/// cannot be overwritten on Windows, only renamed: the old file is moved
/// aside (the next watcher that starts removes it). Elsewhere the new file
/// takes the old one's place in one step.
fn replace_program(new: &Path, me: &Path) -> Result<()> {
    let dir = me
        .parent()
        .ok_or_else(|| Error("cannot tell which folder the program is in".into()))?;
    let failed = |error: std::io::Error| {
        Error(format!(
            "cannot write to {} ({error}). Update it the way you installed it",
            dir.display()
        ))
    };
    if cfg!(windows) {
        let aside = dir.join(format!("undone.old-{:08x}", now_ms() as u32));
        fs::rename(me, &aside).map_err(failed)?;
        if let Err(error) = fs::copy(new, me) {
            let _ = fs::rename(&aside, me);
            return Err(failed(error));
        }
    } else {
        let next = dir.join(".undone.new");
        fs::copy(new, &next).map_err(failed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&next, fs::Permissions::from_mode(0o755)).map_err(failed)?;
        }
        fs::rename(&next, me).map_err(failed)?;
    }
    Ok(())
}

/// Downloads the newest version, checks it against the published checksum,
/// starts it once, and puts it in this program's place. Returns what the
/// new program says its version is. Nothing is replaced unless every step
/// before went well.
pub fn install(source: &str) -> Result<String> {
    let name = download_name().ok_or_else(|| {
        Error("there is no download for this kind of computer. Update it the way you installed it (cargo install)".into())
    })?;
    let me = std::env::current_exe()?;
    let archive = fetch(source, name)?;
    let sums = String::from_utf8_lossy(&fetch(source, "SHA256SUMS.txt")?).into_owned();
    let want = listed_sum(&sums, name)
        .ok_or_else(|| Error(format!("SHA256SUMS.txt does not list {name}")))?;
    if sha256_hex(&archive) != want {
        return Err(Error(
            "the download does not match its checksum. Nothing was changed".into(),
        ));
    }

    let work = std::env::temp_dir().join(format!("undone-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let outcome = (|| {
        let packed = work.join(name);
        fs::write(&packed, &archive)?;
        unpack(&packed, &work)?;
        let folder = name.trim_end_matches(".zip").trim_end_matches(".tar.gz");
        let program = work.join(folder).join(if cfg!(windows) {
            "undone.exe"
        } else {
            "undone"
        });
        if !program.is_file() {
            return Err(Error("the download has no program in it".into()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755))?;
        }
        if fs::read(&program).ok() == fs::read(&me).ok() {
            return Err(Error(
                "the newest download is the program that is installed already".into(),
            ));
        }
        // It must start on this computer before it replaces anything.
        let version = version_of(&program).ok_or_else(|| {
            Error(
                "the downloaded program does not start on this computer. Nothing was changed"
                    .into(),
            )
        })?;
        replace_program(&program, &me)?;
        Ok(version)
    })();
    let _ = fs::remove_dir_all(&work);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_are_the_published_kind() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // More than one block, and a length that needs a block of its own.
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        let sums = "0123  other.zip\nABCD *undone-x.zip\n";
        assert_eq!(listed_sum(sums, "undone-x.zip").as_deref(), Some("abcd"));
        assert_eq!(listed_sum(sums, "missing.zip"), None);
    }

    #[test]
    fn a_later_version_is_told_from_an_earlier_one() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("v0.10.0", "0.9.3"));
        assert!(newer("1.0", "0.99.99"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.2.0"));
        assert!(!newer("not a version", "0.1.0"));
    }
}
