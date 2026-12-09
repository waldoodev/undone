//! Starting the watcher when the person signs in to the computer.
//!
//! Undone records changes while its watcher runs, and the watcher is
//! started by whatever runs Undone first: the window, a command, an AI
//! agent that reports its work. After the computer was switched on that
//! can be a while. With this switched on, the system runs
//! `undone startup --now` at sign-in, which starts the watcher and ends.
//!
//! It is off until the person switches it on: the setup asks once, and
//! `undone startup on` is theirs to type. What is written then:
//! - Windows: one value, `Undone`, among the current user's startup
//!   programs in the registry. Windows lists it under "Startup apps".
//! - macOS: one file in `~/Library/LaunchAgents`.
//! - Linux and the like: one file in `~/.config/autostart`, which desktops
//!   that follow the autostart standard read (GNOME, KDE, Xfce, ...).
//!
//! None of it needs administrator rights, and `undone startup off` takes
//! it away again.

use crate::agents::Launch;
use crate::engine::{Error, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// The name of the registry value (Windows).
const VALUE: &str = "Undone";
/// The current user's startup programs (Windows), under HKEY_CURRENT_USER.
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// The launch agent's name, and its file (macOS).
const LABEL: &str = "io.github.waldoodev.undone";
/// The autostart entry (Linux).
const DESKTOP: &str = "undone.desktop";
/// The file in the history folder that says the person was asked.
const ASKED: &str = "startup-asked";
/// `UNDONE_STARTUP_AT` names another place than the system's own (for
/// tests): a registry key on Windows, a folder elsewhere. `off`: none.
const AT: &str = "UNDONE_STARTUP_AT";

/// Where a computer keeps what it starts at sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Windows: a key of the current user's registry whose values are the
    /// programs to start.
    RunKey(String),
    /// macOS: the folder of the person's launch agents.
    LaunchAgents(PathBuf),
    /// Linux and the like: the autostart folder.
    Autostart(PathBuf),
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

impl Place {
    /// The place on this computer. `None` where nothing may be written: a
    /// run that is held to a sandbox folder changes nothing else on the
    /// computer.
    pub fn here(sandboxed: bool) -> Option<Place> {
        let named = env_path(AT);
        if named.as_deref() == Some(Path::new("off")) || (named.is_none() && sandboxed) {
            return None;
        }
        if cfg!(windows) {
            let key = named.map(|key| key.to_string_lossy().into_owned());
            Some(Place::RunKey(key.unwrap_or_else(|| RUN_KEY.to_string())))
        } else if cfg!(target_os = "macos") {
            named
                .or_else(|| env_path("HOME").map(|home| home.join("Library/LaunchAgents")))
                .map(Place::LaunchAgents)
        } else {
            named
                .or_else(|| {
                    env_path("XDG_CONFIG_HOME")
                        .or_else(|| env_path("HOME").map(|home| home.join(".config")))
                        .map(|config| config.join("autostart"))
                })
                .map(Place::Autostart)
        }
    }

    /// The file of this place, where it is a file.
    fn file(&self) -> Option<PathBuf> {
        match self {
            Place::RunKey(_) => None,
            Place::LaunchAgents(dir) => Some(dir.join(format!("{LABEL}.plist"))),
            Place::Autostart(dir) => Some(dir.join(DESKTOP)),
        }
    }

    /// Where the entry is, for people.
    pub fn words(&self) -> String {
        match self {
            Place::RunKey(_) => {
                "Windows lists it under Startup apps (Task Manager, or Settings > Apps > Startup)"
                    .to_string()
            }
            _ => format!(
                "the file {}",
                self.file().unwrap_or_default().to_string_lossy()
            ),
        }
    }

    /// Whether Undone is started at sign-in.
    pub fn is_on(&self) -> bool {
        match self {
            Place::RunKey(key) => registry::get(key, VALUE).is_some(),
            _ => self.file().is_some_and(|file| file.is_file()),
        }
    }

    /// From now on the system starts `launch` at sign-in.
    pub fn switch_on(&self, launch: &Launch) -> Result<()> {
        let written = |file: PathBuf, text: String| -> Result<()> {
            if let Some(dir) = file.parent() {
                fs::create_dir_all(dir)?;
            }
            Ok(fs::write(file, text)?)
        };
        match self {
            Place::RunKey(key) => registry::set(key, VALUE, &run_line(launch)),
            Place::LaunchAgents(_) => written(self.file().unwrap_or_default(), plist(launch)),
            Place::Autostart(_) => written(self.file().unwrap_or_default(), desktop_entry(launch)),
        }
    }

    /// Takes the entry away again. Returns whether there was one.
    pub fn switch_off(&self) -> Result<bool> {
        match self {
            Place::RunKey(key) => registry::delete(key, VALUE),
            _ => match fs::remove_file(self.file().unwrap_or_default()) {
                Ok(()) => Ok(true),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(error) => Err(error.into()),
            },
        }
    }
}

/// Whether the person has answered the question already (or switched it on
/// or off by a command, which is an answer too).
pub fn asked(home: &Path) -> bool {
    home.join(ASKED).is_file()
}

/// Remembers the answer, so that the question is asked once.
pub fn remember(home: &Path, yes: bool) {
    let _ = fs::write(home.join(ASKED), if yes { "yes\n" } else { "no\n" });
}

/// The place on this computer while the question is still open: nothing is
/// started at sign-in, and the person was not asked yet. `None` when there
/// is nothing to ask.
pub fn open_question(home: &Path, sandboxed: bool) -> Option<Place> {
    Place::here(sandboxed).filter(|place| !place.is_on() && !asked(home))
}

/// Does what the person answered in the setup, and says it in one line.
pub fn answer(home: &Path, place: &Place, launch: &Launch, yes: bool) -> String {
    if !yes {
        remember(home, false);
        return "Not started at sign-in, as you chose: Undone starts with the first undone command or AI agent task. Any time later: undone startup on".to_string();
    }
    match place.switch_on(launch) {
        Ok(()) => {
            remember(home, true);
            "Undone starts by itself when you sign in to this computer. Take it back: undone startup off".to_string()
        }
        Err(error) => format!(
            "Undone could not be set to start at sign-in ({error}). Try again any time: undone startup on"
        ),
    }
}

/// The program and its arguments, as the system is to start them.
fn parts(launch: &Launch) -> Vec<String> {
    std::iter::once(launch.exe.clone())
        .chain(launch.args.iter().cloned())
        .chain(["startup".to_string(), "--now".to_string()])
        .collect()
}

/// The command line of the registry value (Windows: the program's path
/// with backslashes).
fn run_line(launch: &Launch) -> String {
    let mut parts = parts(launch);
    parts[0] = parts[0].replace('/', "\\");
    parts
        .iter()
        .map(|part| crate::watch::quoted(part))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The launch agent. `AbandonProcessGroup`: the watcher that was started
/// runs on when the job itself has ended.
fn plist(launch: &Launch) -> String {
    let escaped = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let arguments: String = parts(launch)
        .iter()
        .map(|part| format!("        <string>{}</string>\n", escaped(part)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \x20   <key>Label</key>\n\
         \x20   <string>{LABEL}</string>\n\
         \x20   <key>ProgramArguments</key>\n\
         \x20   <array>\n\
         {arguments}\
         \x20   </array>\n\
         \x20   <key>RunAtLoad</key>\n\
         \x20   <true/>\n\
         \x20   <key>AbandonProcessGroup</key>\n\
         \x20   <true/>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// One argument of an `Exec` line, the way the desktop entry standard
/// wants it: in double quotes when it holds a reserved character, with
/// `"`, `` ` ``, `$` and `\` escaped inside them; then every backslash
/// doubled once more (the line is a string value), and `%` doubled (it
/// would start a field code).
fn exec_argument(argument: &str) -> String {
    const RESERVED: [char; 19] = [
        ' ', '\t', '\n', '"', '\'', '\\', '>', '<', '~', '|', '&', ';', '$', '*', '?', '#', '(',
        ')', '`',
    ];
    let quote = argument.is_empty() || argument.contains(RESERVED);
    let mut out = String::new();
    for letter in argument.chars() {
        match letter {
            '"' | '`' | '$' | '\\' if quote => out.push('\\'),
            _ => {}
        }
        out.push(letter);
    }
    let out = out.replace('\\', "\\\\").replace('%', "%%");
    if quote { format!("\"{out}\"") } else { out }
}

/// The autostart entry. `TryExec`: with the program gone, the entry is
/// passed over.
fn desktop_entry(launch: &Launch) -> String {
    let exec = parts(launch)
        .iter()
        .map(|part| exec_argument(part))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Undone\n\
         Comment=Keeps every saved version of the files in your protected folders\n\
         Exec={exec}\n\
         TryExec={}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        launch.exe.replace('\\', "\\\\")
    )
}

/// The current user's part of the registry. Only what the one value needs.
#[cfg(windows)]
mod registry {
    use super::{Error, Result};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    type Key = *mut c_void;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegCreateKeyExW(
            key: Key,
            sub_key: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            access: u32,
            security: *const c_void,
            result: *mut Key,
            disposition: *mut u32,
        ) -> i32;
        fn RegOpenKeyExW(
            key: Key,
            sub_key: *const u16,
            options: u32,
            access: u32,
            result: *mut Key,
        ) -> i32;
        fn RegQueryValueExW(
            key: Key,
            name: *const u16,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            size: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            key: Key,
            name: *const u16,
            reserved: u32,
            kind: u32,
            data: *const u8,
            size: u32,
        ) -> i32;
        fn RegDeleteValueW(key: Key, name: *const u16) -> i32;
        fn RegCloseKey(key: Key) -> i32;
    }

    /// HKEY_CURRENT_USER.
    const CURRENT_USER: Key = 0x8000_0001_u32 as i32 as isize as Key;
    const QUERY_VALUE: u32 = 0x0001;
    const SET_VALUE: u32 = 0x0002;
    /// Text, and text with `%NAME%` parts.
    const TEXT: u32 = 1;
    const EXPANDABLE_TEXT: u32 = 2;
    const NOT_FOUND: i32 = 2;

    fn wide(text: &str) -> Vec<u16> {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain([0])
            .collect()
    }

    fn refused(code: i32) -> Error {
        Error(format!(
            "Windows did not let the list of startup programs be changed (error {code})"
        ))
    }

    /// The text of the value `name` in `key`, if it is there.
    pub(super) fn get(key: &str, name: &str) -> Option<String> {
        let (key, name) = (wide(key), wide(name));
        let mut open: Key = null_mut();
        // SAFETY: every pointer is to a zero-ended UTF-16 buffer or to a
        // local that lives through the call; `data` is as large as `size`
        // says; the key that was opened is closed again.
        unsafe {
            if RegOpenKeyExW(CURRENT_USER, key.as_ptr(), 0, QUERY_VALUE, &mut open) != 0 {
                return None;
            }
            let (mut kind, mut size) = (0u32, 0u32);
            let mut found = None;
            if RegQueryValueExW(
                open,
                name.as_ptr(),
                null_mut(),
                &mut kind,
                null_mut(),
                &mut size,
            ) == 0
                && (kind == TEXT || kind == EXPANDABLE_TEXT)
            {
                // In bytes; one more unit, so the text always ends.
                let mut data = vec![0u16; size as usize / 2 + 1];
                let mut room = (data.len() * 2) as u32;
                if RegQueryValueExW(
                    open,
                    name.as_ptr(),
                    null_mut(),
                    &mut kind,
                    data.as_mut_ptr().cast(),
                    &mut room,
                ) == 0
                {
                    let end = data
                        .iter()
                        .position(|unit| *unit == 0)
                        .unwrap_or(data.len());
                    found = Some(String::from_utf16_lossy(&data[..end]));
                }
            }
            RegCloseKey(open);
            found
        }
    }

    /// Writes the value `name` in `key`; the key is made if it is missing.
    pub(super) fn set(key: &str, name: &str, text: &str) -> Result<()> {
        let (key, name, text) = (wide(key), wide(name), wide(text));
        let mut open: Key = null_mut();
        // SAFETY: as in `get`; the data is the zero-ended text, and its
        // size is given in bytes.
        unsafe {
            let made = RegCreateKeyExW(
                CURRENT_USER,
                key.as_ptr(),
                0,
                null(),
                0,
                SET_VALUE,
                null(),
                &mut open,
                null_mut(),
            );
            if made != 0 {
                return Err(refused(made));
            }
            let set = RegSetValueExW(
                open,
                name.as_ptr(),
                0,
                TEXT,
                text.as_ptr().cast(),
                (text.len() * 2) as u32,
            );
            RegCloseKey(open);
            if set != 0 {
                return Err(refused(set));
            }
        }
        Ok(())
    }

    /// Removes the value `name` from `key`. Returns whether it was there.
    pub(super) fn delete(key: &str, name: &str) -> Result<bool> {
        let (key, name) = (wide(key), wide(name));
        let mut open: Key = null_mut();
        // SAFETY: as in `get`.
        unsafe {
            match RegOpenKeyExW(CURRENT_USER, key.as_ptr(), 0, SET_VALUE, &mut open) {
                0 => {}
                NOT_FOUND => return Ok(false),
                code => return Err(refused(code)),
            }
            let deleted = RegDeleteValueW(open, name.as_ptr());
            RegCloseKey(open);
            match deleted {
                0 => Ok(true),
                NOT_FOUND => Ok(false),
                code => Err(refused(code)),
            }
        }
    }
}

/// Other systems have no registry: a place of that kind is never theirs.
#[cfg(not(windows))]
mod registry {
    use super::{Error, Result};

    pub(super) fn get(_key: &str, _name: &str) -> Option<String> {
        None
    }

    pub(super) fn set(_key: &str, _name: &str, _text: &str) -> Result<()> {
        Err(Error("the registry is on Windows only".to_string()))
    }

    pub(super) fn delete(_key: &str, _name: &str) -> Result<bool> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(exe: &str, args: &[&str]) -> Launch {
        Launch {
            exe: exe.to_string(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        }
    }

    #[test]
    fn the_launch_agent_names_the_program_and_its_arguments() {
        let text = plist(&launch(
            "/Users/ann/R&D/undone",
            &["--home", "/Users/ann/my history"],
        ));
        assert!(text.contains("<string>io.github.waldoodev.undone</string>"));
        assert!(
            text.contains(
                "        <string>/Users/ann/R&amp;D/undone</string>\n        <string>--home</string>\n        <string>/Users/ann/my history</string>\n        <string>startup</string>\n        <string>--now</string>\n"
            ),
            "{text}"
        );
        assert!(text.contains("<key>RunAtLoad</key>\n    <true/>"), "{text}");
        assert!(text.ends_with("</plist>\n"));
    }

    #[test]
    fn the_autostart_entry_quotes_what_has_to_be_quoted() {
        assert_eq!(exec_argument("startup"), "startup");
        assert_eq!(exec_argument("--now"), "--now");
        assert_eq!(
            exec_argument("/home/ann/my tools/undone"),
            "\"/home/ann/my tools/undone\""
        );
        assert_eq!(exec_argument("a$b"), "\"a\\\\$b\"");
        assert_eq!(exec_argument("50%"), "50%%");
        let text = desktop_entry(&launch("/home/ann/my tools/undone", &[]));
        assert!(
            text.contains("Exec=\"/home/ann/my tools/undone\" startup --now\n"),
            "{text}"
        );
        assert!(
            text.contains("TryExec=/home/ann/my tools/undone\n"),
            "{text}"
        );
        assert!(text.starts_with("[Desktop Entry]\nType=Application\n"));
    }

    #[test]
    fn a_file_place_is_switched_on_and_off() {
        let dir = tempfile::tempdir().unwrap();
        for place in [
            Place::Autostart(dir.path().join("autostart")),
            Place::LaunchAgents(dir.path().join("agents")),
        ] {
            assert!(!place.is_on());
            assert!(!place.switch_off().unwrap(), "nothing to take away yet");
            place.switch_on(&launch("/opt/undone", &[])).unwrap();
            assert!(place.is_on());
            assert!(place.words().starts_with("the file "));
            assert!(place.switch_off().unwrap());
            assert!(!place.is_on());
        }
    }

    #[test]
    fn the_question_is_asked_once() {
        let dir = tempfile::tempdir().unwrap();
        let place = Place::Autostart(dir.path().join("autostart"));
        assert!(!asked(dir.path()));
        let said = answer(dir.path(), &place, &launch("/opt/undone", &[]), false);
        assert!(said.starts_with("Not started at sign-in"), "{said}");
        assert!(asked(dir.path()));
        assert!(!place.is_on());
        let said = answer(dir.path(), &place, &launch("/opt/undone", &[]), true);
        assert!(said.starts_with("Undone starts by itself"), "{said}");
        assert!(place.is_on());
    }

    #[cfg(windows)]
    #[test]
    fn the_registry_value_is_written_read_and_removed() {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegDeleteKeyW(key: *mut std::ffi::c_void, sub_key: *const u16) -> i32;
        }
        // A key of the test's own: the real list of startup programs is
        // never touched.
        let key = format!("Software\\Undone-test-{}", std::process::id());
        let place = Place::RunKey(key.clone());
        assert!(!place.is_on());
        assert!(!place.switch_off().unwrap(), "nothing to take away yet");
        let from = launch(
            "C:/Users/Ann Lee/.local/bin/undone.exe",
            &["--home", "C:\\Users\\Ann Lee\\zażółć"],
        );
        place.switch_on(&from).unwrap();
        assert!(place.is_on());
        assert_eq!(
            registry::get(&key, VALUE).as_deref(),
            Some(
                "\"C:\\Users\\Ann Lee\\.local\\bin\\undone.exe\" --home \"C:\\Users\\Ann Lee\\zażółć\" startup --now"
            )
        );
        assert!(place.switch_off().unwrap());
        assert!(!place.is_on());
        let wide: Vec<u16> = std::ffi::OsStr::new(&key)
            .encode_wide()
            .chain([0])
            .collect();
        // SAFETY: a zero-ended name of the key this test made itself.
        unsafe {
            RegDeleteKeyW(0x8000_0001_u32 as i32 as isize as _, wide.as_ptr());
        }
    }
}
