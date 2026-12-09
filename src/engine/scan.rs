//! Reading a protected folder from disk, and storing what is new in it.

use super::files::{mtime_ns, rel_path, unix_mode, write_json};
use super::{Clock, History, RACY_NS, READ_AGAIN_LIMIT, Result, TMP_PREFIX, display_path, now_ns};
use crate::model::{Entry, Root, State, StateFile};
use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use std::{fs, io};
use walkdir::WalkDir;

/// Whether a long job may say how far it is, on the error output.
static PROGRESS: AtomicBool = AtomicBool::new(false);

/// Tells the waiting thread that a worker is done, also when it panicked.
struct Finished<'a>(&'a AtomicUsize, &'a std::thread::Thread);

impl History {
    /// What is in a protected folder now, without recording a save point
    /// (the content of new and changed files is saved all the same).
    pub(super) fn look(&self, root: &Root, warnings: &mut Vec<String>) -> Result<State> {
        let base = self.load_state_file(&root.id)?;
        let scan_ns = now_ns();
        self.read_again.store(0, Ordering::Relaxed);
        let now = self.scan(root, &base.entries, base.scan_ns, false, false, warnings)?;
        if self.read_again.load(Ordering::Relaxed) >= READ_AGAIN_LIMIT {
            // Files that looked unchanged had to be read to be sure (they
            // were written just before the last scan). If every one of
            // them is what was recorded, note down when that was found:
            // the next look does not read them again. (If the note cannot
            // be written, it simply does.) A file with the recorded size
            // and time but other content must be read again next time too,
            // so then nothing is noted.
            let as_recorded =
                base.entries
                    .iter()
                    .all(|(path, entry)| match (entry, now.get(path)) {
                        (
                            Entry::File {
                                size, mtime, hash, ..
                            },
                            Some(Entry::File {
                                size: size_now,
                                mtime: mtime_now,
                                hash: hash_now,
                                ..
                            }),
                        ) => size != size_now || mtime != mtime_now || hash == hash_now,
                        _ => true,
                    });
            if as_recorded {
                let _ = write_json(
                    &self.state_path(&root.id),
                    &StateFile { scan_ns, ..base },
                    false,
                );
            }
        }
        Ok(now)
    }

    /// Reads what is in a protected folder now, saving the content of every
    /// new or changed file.
    /// `verify` also reads the saved copy of every unchanged file back and
    /// saves the file again if that copy is damaged.
    pub(super) fn scan(
        &self,
        root: &Root,
        previous: &State,
        previous_scan_ns: i64,
        durable: bool,
        verify: bool,
        warnings: &mut Vec<String>,
    ) -> Result<State> {
        let root_path = PathBuf::from(&root.path);
        self.check_sandbox(&root_path, "a protected folder")?;
        let mut state = State::new();
        if !root_path.is_dir() {
            warnings.push(format!(
                "protected folder is missing: {}",
                display_path(&root.path)
            ));
            return Ok(state);
        }
        let excludes: HashSet<&str> = self
            .config
            .excludes
            .iter()
            .chain(root.excludes.iter())
            .map(|s| s.as_str())
            .collect();
        let clock = Clock::start();
        let mut walker = WalkDir::new(&root_path)
            .follow_links(false)
            .min_depth(1)
            .into_iter();
        // The files are looked at after the walk, several at a time.
        let mut files: Vec<(String, PathBuf)> = Vec::new();
        loop {
            let entry = match walker.next() {
                None => break,
                Some(Ok(entry)) => entry,
                Some(Err(error)) => {
                    warnings.push(format!("cannot read: {error}"));
                    // Keep what was known below an unreadable folder instead
                    // of recording it as deleted.
                    if let Some(rel) = error.path().and_then(|p| rel_path(&root_path, p)) {
                        let below = format!("{rel}/");
                        for (path, entry) in previous
                            .iter()
                            .filter(|(path, _)| **path == rel || path.starts_with(&below))
                        {
                            state.insert(path.clone(), entry.clone());
                        }
                    }
                    continue;
                }
            };
            let file_type = entry.file_type();
            let Some(name) = entry.file_name().to_str() else {
                warnings.push(format!(
                    "skipped, the name is not valid text: {}",
                    entry.path().display()
                ));
                if file_type.is_dir() {
                    walker.skip_current_dir();
                }
                continue;
            };
            if excludes.contains(name)
                || name.starts_with(TMP_PREFIX)
                || entry.path().starts_with(&self.dir)
            {
                if file_type.is_dir() {
                    walker.skip_current_dir();
                }
                continue;
            }
            let Some(rel) = rel_path(&root_path, entry.path()) else {
                continue;
            };
            if file_type.is_symlink() {
                match fs::read_link(entry.path()) {
                    Ok(target) => {
                        state.insert(
                            rel,
                            Entry::Link {
                                target: target.to_string_lossy().into_owned(),
                            },
                        );
                    }
                    Err(error) => warnings.push(format!("cannot read link {rel}: {error}")),
                }
            } else if file_type.is_dir() {
                state.insert(rel, Entry::Dir);
            } else if file_type.is_file() {
                files.push((rel, entry.into_path()));
            }
        }
        clock.lap("listed the folder");
        let clock = Clock::start();
        let captured = parallel_map(&files, |(rel, path)| {
            self.capture_file(path, previous.get(rel), previous_scan_ns, durable, verify)
        });
        clock.lap("looked at every file");
        let clock = Clock::start();
        for ((rel, _), captured) in files.into_iter().zip(captured) {
            if let Some(captured) = captured {
                if let Entry::Skipped { why, .. } = &captured {
                    warnings.push(format!("not saved ({why}): {rel}"));
                }
                state.insert(rel, captured);
            }
        }
        clock.lap("put the list together");
        Ok(state)
    }

    /// Saves the content of one file and describes it. `None` when the file
    /// is gone. A file that cannot be saved comes back as `Entry::Skipped`.
    pub(super) fn capture_file(
        &self,
        path: &Path,
        previous: Option<&Entry>,
        previous_scan_ns: i64,
        durable: bool,
        verify: bool,
    ) -> Option<Entry> {
        let mut meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        for _ in 0..3 {
            let (size, mtime) = (meta.len(), mtime_ns(&meta));
            let ro = cfg!(windows) && meta.permissions().readonly();
            let mode = unix_mode(&meta);
            if let Some(Entry::File {
                size: known_size,
                mtime: known_mtime,
                hash,
                ..
            }) = previous
                && *known_size == size
                && *known_mtime == mtime
            {
                let settled = mtime < previous_scan_ns.saturating_sub(RACY_NS);
                if settled
                    && if verify {
                        self.store.intact(hash)
                    } else {
                        self.store.has(hash)
                    }
                {
                    return Some(Entry::File {
                        size,
                        mtime,
                        hash: hash.clone(),
                        ro,
                        mode,
                    });
                }
                self.read_again.fetch_add(1, Ordering::Relaxed);
            }
            if size > self.config.max_file_bytes {
                return Some(Entry::Skipped {
                    size,
                    mtime,
                    why: "too large".into(),
                });
            }
            let stored = File::open(path).and_then(|mut file| self.store.put(&mut file, durable));
            let (hash, read) = match stored {
                Ok(done) => done,
                Err(error) => {
                    return Some(Entry::Skipped {
                        size,
                        mtime,
                        why: format!("cannot be read: {error}"),
                    });
                }
            };
            let after = fs::symlink_metadata(path).ok()?;
            if after.len() == size && mtime_ns(&after) == mtime && read == size {
                return Some(Entry::File {
                    size,
                    mtime,
                    hash,
                    ro,
                    mode,
                });
            }
            meta = after;
        }
        Some(Entry::Skipped {
            size: meta.len(),
            mtime: mtime_ns(&meta),
            why: "it kept changing while being read".into(),
        })
    }
}

/// Runs `work` on every item and gives the results back in the items'
/// order. With many items the work is shared between a few threads: most of
/// it is waiting for the disk (and for the virus scanner that checks every
/// file that is opened), which goes several times faster side by side.
pub(super) fn parallel_map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    // More than 8 threads was measured to be slower (50,000 files, Windows).
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8)
        .min(items.len() / 32 + 1);
    if threads <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let finished = AtomicUsize::new(0);
    let waiting = std::thread::current();
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let _finished = Finished(&finished, &waiting);
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else { break };
                        done.push((index, work(item)));
                    }
                    done
                })
            })
            .collect();
        if PROGRESS.load(Ordering::Relaxed) {
            // A job that takes longer than a second says how far it is.
            let started = std::time::Instant::now();
            let mut shown = false;
            while finished.load(Ordering::Acquire) < threads {
                std::thread::park_timeout(Duration::from_millis(200));
                if started.elapsed() >= Duration::from_secs(1)
                    && finished.load(Ordering::Acquire) < threads
                {
                    eprint!(
                        "\r  {} of {} files ...",
                        next.load(Ordering::Relaxed).min(items.len()),
                        items.len()
                    );
                    let _ = io::stderr().flush();
                    shown = true;
                }
            }
            if shown {
                eprint!("\r{:40}\r", "");
                let _ = io::stderr().flush();
            }
        }
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

/// Switches the progress line of long jobs on or off (off unless a person
/// is waiting at a terminal).
pub fn show_progress(on: bool) {
    PROGRESS.store(on, Ordering::Relaxed);
}

impl Drop for Finished<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Release);
        self.1.unpark();
    }
}
