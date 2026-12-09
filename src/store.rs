//! Content-addressed store: every saved file version is kept once, compressed,
//! under the BLAKE3 hash of its content.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct Store {
    dir: PathBuf,
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn other(error: impl ToString) -> io::Error {
    io::Error::other(error.to_string())
}

/// True when both files exist and hold exactly the same bytes.
fn same_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(meta_a), Ok(meta_b)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    if meta_a.len() != meta_b.len() {
        return false;
    }
    let (Ok(file_a), Ok(file_b)) = (File::open(a), File::open(b)) else {
        return false;
    };
    let (mut reader_a, mut reader_b) = (BufReader::new(file_a), BufReader::new(file_b));
    let (mut buffer_a, mut buffer_b) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let Ok(n) = reader_a.read(&mut buffer_a) else {
            return false;
        };
        if n == 0 {
            return true;
        }
        if reader_b.read_exact(&mut buffer_b[..n]).is_err() || buffer_a[..n] != buffer_b[..n] {
            return false;
        }
    }
}

impl Store {
    pub fn open(dir: &Path) -> io::Result<Store> {
        fs::create_dir_all(dir.join("tmp"))?;
        Ok(Store {
            dir: dir.to_path_buf(),
        })
    }

    fn blob_path(&self, hash: &str) -> PathBuf {
        self.dir.join(&hash[..2]).join(&hash[2..])
    }

    /// True when a copy is stored under `hash`. An empty file does not
    /// count: a real copy is never empty, but one cut off by a crash can be.
    pub fn has(&self, hash: &str) -> bool {
        valid_hash(hash)
            && fs::metadata(self.blob_path(hash)).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    }

    /// True when the copy stored under `hash` can be read back and is
    /// exactly what was saved.
    pub fn intact(&self, hash: &str) -> bool {
        self.read_to(hash, &mut io::sink()).is_ok()
    }

    /// Reads `reader` to the end and stores it. Returns the hash and the
    /// number of bytes read. With `durable`, the copy is flushed to the disk
    /// before this returns.
    pub fn put(&self, reader: &mut dyn Read, durable: bool) -> io::Result<(String, u64)> {
        let tmp = self.dir.join("tmp").join(format!(
            "{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let written = (|| -> io::Result<(String, u64)> {
            let mut encoder =
                lz4_flex::frame::FrameEncoder::new(BufWriter::new(File::create(&tmp)?));
            let mut hasher = blake3::Hasher::new();
            let mut buffer = vec![0u8; 1 << 16];
            let mut total = 0u64;
            loop {
                let n = reader.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
                encoder.write_all(&buffer[..n])?;
                total += n as u64;
            }
            let file = encoder
                .finish()
                .map_err(other)?
                .into_inner()
                .map_err(|e| e.into_error())?;
            if durable {
                file.sync_all()?;
            }
            Ok((hasher.finalize().to_hex().to_string(), total))
        })();
        let (hash, total) = match written {
            Ok(done) => done,
            Err(error) => {
                let _ = fs::remove_file(&tmp);
                return Err(error);
            }
        };
        let dest = self.blob_path(&hash);
        if dest.is_file() {
            // This content was saved before. If that copy does not match the
            // fresh one (a crash before it reached the disk can leave it
            // damaged), the fresh copy takes its place.
            if same_bytes(&tmp, &dest) || fs::rename(&tmp, &dest).is_err() {
                let _ = fs::remove_file(&tmp);
            }
        } else {
            fs::create_dir_all(dest.parent().expect("blob path has a parent"))?;
            if let Err(error) = fs::rename(&tmp, &dest) {
                let _ = fs::remove_file(&tmp);
                if !dest.is_file() {
                    return Err(error);
                }
            }
        }
        Ok((hash, total))
    }

    /// Writes the content stored under `hash` to `out` and checks that it is
    /// intact. Returns the number of bytes written.
    pub fn read_to(&self, hash: &str, out: &mut dyn Write) -> io::Result<u64> {
        if !valid_hash(hash) {
            return Err(other("not a valid content key"));
        }
        let mut decoder =
            lz4_flex::frame::FrameDecoder::new(BufReader::new(File::open(self.blob_path(hash))?));
        let mut hasher = blake3::Hasher::new();
        let mut buffer = vec![0u8; 1 << 16];
        let mut total = 0u64;
        loop {
            let n = decoder.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n]);
            out.write_all(&buffer[..n])?;
            total += n as u64;
        }
        if hasher.finalize().to_hex().as_str() != hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "saved copy is damaged",
            ));
        }
        Ok(total)
    }

    /// Every stored copy whose hash is not in `needed`: where it is, and its
    /// size on the disk. Only files of this store that are named like a
    /// hash are listed.
    pub fn unneeded(
        &self,
        needed: &std::collections::HashSet<String>,
    ) -> io::Result<Vec<(PathBuf, u64)>> {
        let mut found = Vec::new();
        for folder in fs::read_dir(&self.dir)? {
            let folder = folder?;
            let Some(first) = folder.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if first.len() != 2 || !folder.file_type()?.is_dir() {
                continue; // not a folder of copies (for example `tmp`)
            }
            for copy in fs::read_dir(folder.path())? {
                let copy = copy?;
                let Some(rest) = copy.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                let hash = format!("{first}{rest}");
                if !valid_hash(&hash) || needed.contains(&hash) {
                    continue;
                }
                found.push((
                    copy.path(),
                    copy.metadata().map(|meta| meta.len()).unwrap_or(0),
                ));
            }
        }
        Ok(found)
    }

    /// Number of stored versions and the disk space they use.
    pub fn usage(&self) -> (u64, u64) {
        let (mut count, mut bytes) = (0u64, 0u64);
        for entry in walkdir::WalkDir::new(&self.dir)
            .min_depth(2)
            .into_iter()
            .flatten()
        {
            if entry.file_type().is_file()
                && entry.path().parent().and_then(|p| p.file_name())
                    != Some(std::ffi::OsStr::new("tmp"))
            {
                count += 1;
                bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
        (count, bytes)
    }
}
