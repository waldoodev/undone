//! The watcher: while it runs, every saved version of every file in the
//! protected folders becomes a save point, a moment after it is written.

use crate::engine::{Error, History, PointInfo, Result};
use crate::model::PointKind;
use notify::{EventKind, RecursiveMode, Watcher};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

pub struct Options {
    /// Changes closer together than this are recorded as one save point.
    pub quiet: Duration,
    /// A burst of changes is recorded at the latest after this long.
    pub max_wait: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            quiet: Duration::from_millis(250),
            max_wait: Duration::from_secs(2),
        }
    }
}

/// With more changed paths than this in one burst, everything is looked at.
const MANY: usize = 2000;

/// Undone's own short-lived files and folders (see `engine::own_temp`) that
/// were seen to change inside the protected folders, until somebody takes
/// the list. A command that runs in an agent's sandbox leaves its request
/// in such a folder, wherever in a project it was typed: this is how the
/// watcher learns where.
static OWN_SEEN: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Takes the list of `OWN_SEEN`.
pub fn take_own_seen() -> Vec<PathBuf> {
    match OWN_SEEN.lock() {
        Ok(mut seen) => std::mem::take(&mut *seen).into_iter().collect(),
        Err(_) => Vec::new(),
    }
}

fn collect(event: notify::Result<notify::Event>, paths: &mut BTreeSet<PathBuf>, rescan: &mut bool) {
    match event {
        Ok(event) => {
            if event.need_rescan() {
                *rescan = true;
            }
            if !matches!(event.kind, EventKind::Access(_)) {
                // Said at once, not when the burst of changes is over:
                // somebody may be waiting for an answer.
                for own in event
                    .paths
                    .iter()
                    .filter_map(|path| crate::engine::own_temp_part(path))
                {
                    if let Ok(mut seen) = OWN_SEEN.lock() {
                        seen.insert(own);
                    }
                }
                paths.extend(event.paths);
            }
        }
        Err(_) => *rescan = true,
    }
}

fn label(paths: &BTreeSet<PathBuf>) -> String {
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    match paths.len() {
        0 => "changed".to_string(),
        1 => format!("changed: {}", name(paths.first().expect("one path"))),
        count => format!(
            "changed: {} and {} more",
            name(paths.first().expect("some paths")),
            count - 1
        ),
    }
}

/// Watches the protected folders until `stop` is set. `on_point` is called
/// for every save point that gets recorded. The history is only held open
/// while a save point is written, so other commands keep working.
pub fn watch(
    open: &dyn Fn() -> Result<History>,
    options: &Options,
    stop: &AtomicBool,
    on_point: &mut dyn FnMut(&PointInfo),
) -> Result<()> {
    let (sender, receiver) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(sender)
        .map_err(|error| Error(format!("cannot watch for changes: {error}")))?;
    let mut watched: BTreeSet<String> = BTreeSet::new();
    let mut follow_roots = |history: &History, watched: &mut BTreeSet<String>| -> Result<()> {
        for root in &history.config.roots {
            if !watched.contains(&root.path) {
                watcher
                    .watch(Path::new(&root.path), RecursiveMode::Recursive)
                    .map_err(|error| {
                        Error(format!(
                            "cannot watch {}: {error}",
                            crate::engine::display_path(&root.path)
                        ))
                    })?;
                watched.insert(root.path.clone());
            }
        }
        Ok(())
    };

    // Start watching first, then record whatever changed while nobody watched.
    let data_dir = {
        let mut history = open()?;
        if history.config.roots.is_empty() {
            return Err(Error("no folder is protected yet".to_string()));
        }
        follow_roots(&history, &mut watched)?;
        if let Some(point) = history
            .mark_auto(Some("changed while not watching".to_string()))?
            .point
        {
            on_point(&point);
        }
        history.data_dir().to_path_buf()
    };

    while !stop.load(Ordering::Relaxed) {
        let first = match receiver.recv_timeout(Duration::from_millis(200)) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let mut paths = BTreeSet::new();
        let mut rescan = false;
        collect(first, &mut paths, &mut rescan);
        let started = Instant::now();
        while started.elapsed() < options.max_wait {
            match receiver.recv_timeout(options.quiet) {
                Ok(event) => collect(event, &mut paths, &mut rescan),
                Err(_) => break,
            }
        }
        // Not the history itself, and not Undone's own short-lived files in
        // a project (they are never part of a save point).
        paths.retain(|path| !path.starts_with(&data_dir) && !crate::engine::own_temp(path));
        if paths.is_empty() && !rescan {
            continue;
        }
        let mut history = open()?;
        follow_roots(&history, &mut watched)?;
        let outcome = if rescan || paths.len() > MANY {
            history.mark_auto(Some(label(&paths)))?
        } else {
            let list: Vec<PathBuf> = paths.iter().cloned().collect();
            history.mark_paths(&list, PointKind::Auto, Some(label(&paths)), None)?
        };
        if let Some(point) = outcome.point {
            on_point(&point);
        }
    }
    Ok(())
}

/// A watcher in the background holds this file (in the history folder)
/// locked while it runs, so a second one is never started.
const LOCK: &str = "watcher.lock";
/// While this file is in the history folder, the background watcher is not
/// started, and one that runs stops within seconds (`undone watch off`).
pub const OFF: &str = "watch-off";

/// Whether a watcher runs in the background for the history in `home`.
pub fn running(home: &Path) -> bool {
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join(LOCK))
    else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(_) => true,
    }
}

/// Starts `undone watch --background` the way `launch` starts this
/// program: without a window, and so that it runs on after whoever started
/// it is gone. Returns whether it could be started.
///
/// It is started in the history folder `home`, not in the folder of
/// whoever starts it: a program that runs on in a project folder would keep
/// that folder from being renamed or deleted.
pub fn start_background(launch: &crate::agents::Launch, home: &Path) -> bool {
    let mut args = launch.args.clone();
    args.extend(["watch".to_string(), "--background".to_string()]);
    #[cfg(windows)]
    {
        start_apart(&launch.exe, &args, home)
    }
    #[cfg(not(windows))]
    {
        let mut command = std::process::Command::new(&launch.exe);
        command
            .args(&args)
            .current_dir(home)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        command.spawn().is_ok()
    }
}

/// One argument the way Windows programs take their command line apart.
#[cfg(windows)]
fn quoted(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                slashes = 0;
                out.push('"');
                continue;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// Starts a program on Windows so that nothing ties it to this one.
///
/// It is started by an AI agent's hook as often as by a person, and an
/// agent waits for its hook in ways the usual start gets wrong:
/// - Windows hands every handle that may be inherited to a new process,
///   the pipes the agent reads the hook's answer from among them (also
///   copies a shell in between made). The watcher would hold them open and
///   the agent would wait until the hook times out. So it inherits none.
/// - An agent may run its hooks as a group that it ends as a whole (a job).
///   The watcher asks to be left out of that; where that is not allowed it
///   is started inside (and comes back with the next call).
#[cfg(windows)]
fn start_apart(exe: &str, args: &[String], dir: &Path) -> bool {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;

    #[repr(C)]
    struct StartupInfo {
        size: u32,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        x: u32,
        y: u32,
        x_size: u32,
        y_size: u32,
        x_chars: u32,
        y_chars: u32,
        fill: u32,
        flags: u32,
        show_window: u16,
        reserved2_size: u16,
        reserved2: *mut u8,
        input: *mut c_void,
        output: *mut c_void,
        error: *mut c_void,
    }
    #[repr(C)]
    struct ProcessInformation {
        process: *mut c_void,
        thread: *mut c_void,
        process_id: u32,
        thread_id: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateProcessW(
            application: *const u16,
            command_line: *mut u16,
            process_attributes: *mut c_void,
            thread_attributes: *mut c_void,
            inherit_handles: i32,
            flags: u32,
            environment: *mut c_void,
            current_directory: *const u16,
            startup_info: *mut StartupInfo,
            process_information: *mut ProcessInformation,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    // No console window; not stopped by Ctrl+C in the starter's terminal.
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

    let wide = |text: &std::ffi::OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let exe = exe.replace('/', "\\");
    let line = std::iter::once(exe.as_str())
        .chain(args.iter().map(String::as_str))
        .map(quoted)
        .collect::<Vec<_>>()
        .join(" ");
    let application = wide(exe.as_ref());
    let directory = wide(dir.as_os_str());
    let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    for flags in [base | CREATE_BREAKAWAY_FROM_JOB, base] {
        // The call may write into the command line, so each try has its own.
        let mut command_line = wide(line.as_ref());
        // SAFETY: every pointer is to a buffer that lives through the call
        // (zero-ended UTF-16 text, or a zeroed struct of the documented
        // layout), and the two handles we get back are closed right away.
        unsafe {
            let mut startup: StartupInfo = std::mem::zeroed();
            startup.size = std::mem::size_of::<StartupInfo>() as u32;
            let mut made: ProcessInformation = std::mem::zeroed();
            let started = CreateProcessW(
                application.as_ptr(),
                command_line.as_mut_ptr(),
                null_mut(),
                null_mut(),
                0,
                flags,
                null_mut(),
                directory.as_ptr(),
                &mut startup,
                &mut made,
            );
            if started != 0 {
                CloseHandle(made.thread);
                CloseHandle(made.process);
                return true;
            }
        }
    }
    false
}

/// Whether the person switched the background watcher off.
pub fn switched_off(home: &Path) -> bool {
    home.join(OFF).exists()
}

/// What tells one build of the program file from another: its size and
/// when it was written.
fn program_stamp(program: &Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = std::fs::metadata(program).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// An installer that puts a new version over one that is running moves the
/// old program file aside under this name (Windows does not let a running
/// program be overwritten, only renamed). The files are removed here, by
/// the next watcher that starts: by then nobody runs them any more.
const OLD_PROGRAM: &str = "undone.old-";

fn remove_old_programs(program: &Path) {
    let Some(entries) = program.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(OLD_PROGRAM) {
            // One that is still in use stays: the next start tries again.
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// How long the program file may be missing before the watcher takes it
/// that Undone was removed from the computer, and stops (in quarter
/// seconds): long enough for an installer that swaps the file.
const GONE_AFTER: u32 = 120;

/// Watches in the background for as long as it is wanted: until it is
/// switched off, nothing is protected any more, or the history is gone.
/// Returns at once when another background watcher runs already.
///
/// When the program file is replaced while it runs (a new version was
/// installed), it starts the new program's watcher (`launch`) and ends:
/// an update needs no restart by hand. When the file is gone for good,
/// it ends too.
///
/// `every`: called a few times a second for as long as it runs, for what
/// else has to be looked after in the background.
pub fn watch_in_background(
    open: &dyn Fn() -> Result<History>,
    home: &Path,
    launch: &crate::agents::Launch,
    every: &(dyn Fn() + Sync),
) -> Result<()> {
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join(LOCK))?;
    if lock.try_lock().is_err() {
        return Ok(());
    }
    let program = std::env::current_exe().ok();
    let started_as = program.as_deref().and_then(program_stamp);
    if let Some(program) = &program {
        remove_old_programs(program);
    }
    let config = home.join("config.json");
    let changed_at = || {
        std::fs::metadata(&config)
            .and_then(|meta| meta.modified())
            .ok()
    };
    // The program file is another one now: the new version takes over.
    let replaced = AtomicBool::new(false);
    loop {
        let stop = AtomicBool::new(false);
        // A folder protected (or forgotten) since: watched anew.
        let again = AtomicBool::new(false);
        let seen = changed_at();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut gone = 0;
                let mut ticks = 0u32;
                while !stop.load(Ordering::Relaxed) {
                    // The watcher this one took over from needs a moment to
                    // end; only then can its program file be removed.
                    ticks += 1;
                    if ticks == 20
                        && let Some(program) = &program
                    {
                        remove_old_programs(program);
                    }
                    let now = program.as_deref().and_then(program_stamp);
                    if started_as.is_some() && now.is_none() {
                        gone += 1;
                    } else {
                        gone = 0;
                    }
                    if switched_off(home) || !config.exists() || gone > GONE_AFTER {
                        stop.store(true, Ordering::Relaxed);
                    } else if started_as.is_some() && now.is_some() && now != started_as {
                        replaced.store(true, Ordering::Relaxed);
                        stop.store(true, Ordering::Relaxed);
                    } else if changed_at() != seen {
                        again.store(true, Ordering::Relaxed);
                        stop.store(true, Ordering::Relaxed);
                    } else {
                        every();
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
            });
            let result = watch(open, &Options::default(), &stop, &mut |_| {});
            stop.store(true, Ordering::Relaxed);
            result
        });
        if replaced.load(Ordering::Relaxed) {
            // The lock first, or the new watcher would find this one still
            // running and end at once.
            drop(lock);
            start_background(launch, home);
            return result;
        }
        if !again.load(Ordering::Relaxed) {
            return result;
        }
    }
}
