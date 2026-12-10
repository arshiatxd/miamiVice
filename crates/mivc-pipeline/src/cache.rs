use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::Converter;

/// Identifies one conversion result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CacheKey(blake3::Hash);

impl CacheKey {
    pub fn new(converter: &dyn Converter, input: &[u8]) -> Self {
        let mut h = blake3::Hasher::new();
        h.update(converter.id().as_bytes());
        h.update(&[0]);
        h.update(&converter.version().to_le_bytes());
        h.update(input);
        CacheKey(h.finalize())
    }

    pub fn to_hex(&self) -> String {
        self.0.to_hex().to_string()
    }
}

/// Content-addressed store under the user's cache directory.
#[derive(Debug, Clone)]
pub struct Cache {
    root: PathBuf,
}

impl Cache {
    /// Opens (creating) a cache at `root`. Refuses locations inside the repo.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        mivc_core::ensure_outside_repo(&root)?;
        std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
        Ok(Cache { root })
    }

    pub fn path_for(&self, key: &CacheKey) -> PathBuf {
        let hex = key.to_hex();
        self.root.join(&hex[..2]).join(&hex[2..])
    }

    /// Returns the cached output for `input`, converting it first if needed.
    pub fn get_or_convert(&self, converter: &dyn Converter, input: &[u8]) -> Result<PathBuf> {
        let looking = mivc_tracy::zone!("cache: look up");
        let key = CacheKey::new(converter, input);
        let path = self.path_for(&key);
        let found = is_usable(&path);
        drop(looking);
        if found {
            tracing::trace!(converter = converter.id(), key = %key.to_hex(), "cache: hit");
            return Ok(path);
        }
        let output = converter
            .convert(input)
            .with_context(|| format!("converter {} v{}", converter.id(), converter.version()))?;
        let _zone = mivc_tracy::zone!("cache: write");
        let dir = path.parent().expect("hashed path has a parent");
        std::fs::create_dir_all(dir)?;
        // A zero-length entry can only be torn: output is renamed into place
        // after a full write and is never empty. Drop it so the rename below
        // publishes fresh output instead of the empty file staying a hit.
        if is_empty_file(&path) {
            let _ = std::fs::remove_file(&path);
        }
        // Write-then-rename so readers never see partial output. A stale
        // `.tmp-*` leftover from a previously crashed process must not
        // poison the conversion: retry with a fresh name on AlreadyExists.
        let tmp;
        let mut file = loop {
            let candidate = tempfile_in(dir);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => {
                    tmp = candidate;
                    break file;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        };
        // Synced before it is published, so a crash cannot leave a renamed
        // entry whose bytes never reached the disk.
        let written = file.write_all(&output).and_then(|()| file.sync_all());
        drop(file);
        let published = written.and_then(|()| std::fs::rename(&tmp, &path));
        if published.is_err() {
            let _ = std::fs::remove_file(&tmp);
            // Another process may have published the same key while this one
            // converted: the file it left is the same output, so it is a hit.
            if is_usable(&path) {
                return Ok(path);
            }
        }
        published?;
        Ok(path)
    }
}

/// Whether `path` holds usable output: an existing file that is not empty.
/// A zero-length file is torn output, so it is not a hit.
fn is_usable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

fn is_empty_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == 0)
}

static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn tempfile_in(dir: &Path) -> PathBuf {
    use std::sync::atomic::Ordering;
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".tmp-{}-{n}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    struct EchoConverter;
    impl Converter for EchoConverter {
        fn id(&self) -> &'static str {
            "test-echo"
        }
        fn version(&self) -> u32 {
            1
        }
        fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
            Ok(input.to_vec())
        }
    }

    #[test]
    fn stale_tmp_file_does_not_poison_conversion() {
        let dir = std::env::temp_dir().join(format!("mivc-cache-tmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::open(&dir).expect("cache open");
        let key = CacheKey::new(&EchoConverter, b"stale-tmp");
        let path = cache.path_for(&key);
        let out_dir = path.parent().unwrap();
        std::fs::create_dir_all(out_dir).unwrap();
        let base = TMP_COUNTER.load(Ordering::Relaxed);
        for i in base..base + 16 {
            let stale = out_dir.join(format!(".tmp-{}-{i}", std::process::id()));
            std::fs::write(&stale, b"junk").unwrap();
        }
        let published = cache
            .get_or_convert(&EchoConverter, b"stale-tmp")
            .expect("stale .tmp file must not fail conversion");
        assert_eq!(std::fs::read(&published).unwrap(), b"stale-tmp");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_zero_length_entry_is_converted_again() {
        let dir = std::env::temp_dir().join(format!("mivc-cache-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::open(&dir).expect("cache open");
        let path = cache.path_for(&CacheKey::new(&EchoConverter, b"torn"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"").unwrap();
        let published = cache.get_or_convert(&EchoConverter, b"torn").expect("an empty entry is converted again");
        assert_eq!(std::fs::read(&published).unwrap(), b"torn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Stands in for another process that published the same key while this
    /// one converted and still holds the file open without sharing, so the
    /// rename cannot replace it although the destination is there.
    #[cfg(windows)]
    struct RacingConverter {
        root: PathBuf,
        held: std::sync::Mutex<Option<std::fs::File>>,
    }

    #[cfg(windows)]
    impl Converter for RacingConverter {
        fn id(&self) -> &'static str {
            "test-race"
        }
        fn version(&self) -> u32 {
            1
        }
        fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
            use std::os::windows::fs::OpenOptionsExt as _;
            let cache = Cache::open(&self.root)?;
            let dest = cache.path_for(&CacheKey::new(self, input));
            std::fs::create_dir_all(dest.parent().expect("hashed path has a parent"))?;
            std::fs::write(&dest, b"published by the other process")?;
            let file = std::fs::OpenOptions::new().write(true).share_mode(0).open(&dest)?;
            *self.held.lock().unwrap() = Some(file);
            Ok(b"ours".to_vec())
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_process_published_meanwhile_is_a_hit() {
        let dir = std::env::temp_dir().join(format!("mivc-cache-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::open(&dir).expect("cache open");
        let converter = RacingConverter { root: dir.clone(), held: std::sync::Mutex::new(None) };
        let path = cache
            .get_or_convert(&converter, b"race")
            .expect("a destination another process published must be a hit");
        drop(converter.held.lock().unwrap().take());
        assert_eq!(std::fs::read(&path).unwrap(), b"published by the other process");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
