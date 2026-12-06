//! Where cached episode files live: a directory, or an S3 bucket.
//!
//! Keys are relative paths built by [`new_key`] from a fresh UUID and a short
//! extension; every operation checks them, so no key can leave the cache
//! directory or the bucket.

use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::s3::S3Store;

/// Directory of stored files, under the cache dir (disk) or the bucket (S3).
const EPISODES_DIR: &str = "episodes";
/// Extension of a key whose URL has none usable.
pub const DEFAULT_EXT: &str = "bin";
/// Longest extension a key carries (as `url_extension` allows).
const MAX_EXT_LEN: usize = 5;
const MAX_KEY_LEN: usize = 200;

/// The cache's storage backend.
pub enum Store {
    Disk(DiskStore),
    S3(S3Store),
}

/// How the browser plays a stored file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Playback {
    /// Served by rpodder from this path.
    Local { path: PathBuf, mime: String },
    /// A presigned URL, valid until `expires_at`.
    Url {
        url: String,
        expires_at: DateTime<Utc>,
    },
}

/// Whether a stored object exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Present,
    Absent,
    /// The check itself failed; callers treat it as present.
    Unknown,
}

/// A fresh storage key, `episodes/<uuid v7>.<ext>`. `ext` is lowercased and
/// kept only when it is 1 to 5 ASCII alphanumerics; otherwise `bin`.
pub fn new_key(ext: Option<&str>) -> String {
    let ext = ext
        .filter(|e| {
            (1..=MAX_EXT_LEN).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        .map_or_else(|| DEFAULT_EXT.to_string(), str::to_ascii_lowercase);
    format!("{EPISODES_DIR}/{}.{ext}", Uuid::now_v7())
}

/// The image cache's key for one variant: `images/<hash>-<width>.<ext>`
/// (docs/specs/image-cache.md, "Disk layout"). Disk and S3 use the same keys.
pub fn image_key(hash: &str, width: u32, ext: &str) -> String {
    format!("images/{hash}-{width}.{ext}")
}

/// A key is a relative path of plain segments: ASCII alphanumerics, `.`,
/// `-` and `_`, never `.` or `..`.
fn check_key(key: &str) -> anyhow::Result<()> {
    let plain = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    };
    if key.len() > MAX_KEY_LEN || !key.split('/').all(plain) {
        bail!("invalid cache key");
    }
    Ok(())
}

impl Store {
    /// Disk: the cache dir as configured. S3: `<endpoint>/<bucket>`.
    pub fn location(&self) -> String {
        match self {
            Store::Disk(d) => d.dir().display().to_string(),
            Store::S3(s) => s.location(),
        }
    }

    pub fn is_disk(&self) -> bool {
        matches!(self, Store::Disk(_))
    }

    /// Disk: rename `tmp` to `<cache dir>/<key>`, creating parents. S3: PUT
    /// from `tmp`, which is kept (the matcher reads it).
    pub async fn put_file(&self, key: &str, tmp: &Path, mime: &str) -> anyhow::Result<()> {
        check_key(key)?;
        match self {
            Store::Disk(d) => d.put_file(key, tmp).await,
            Store::S3(s) => s.put_file(key, tmp, mime).await,
        }
    }

    /// Disk only: `<cache dir>/<key>`. `None` for S3 or an invalid key.
    pub fn local_path(&self, key: &str) -> Option<PathBuf> {
        match self {
            Store::Disk(d) => d.path(key).ok(),
            Store::S3(_) => None,
        }
    }

    /// Disk: the file's metadata (not found is `Absent`, any other error
    /// `Unknown`). S3: HEAD (200 `Present`, 404 `Absent`, anything else or a
    /// network error, after the retry, `Unknown`).
    pub async fn presence(&self, key: &str) -> Presence {
        if check_key(key).is_err() {
            return Presence::Absent;
        }
        match self {
            Store::Disk(d) => d.presence(key).await,
            Store::S3(s) => s.head(key).await,
        }
    }

    /// Delete the object; a missing one is not an error.
    pub async fn delete(&self, key: &str) -> anyhow::Result<()> {
        check_key(key)?;
        match self {
            Store::Disk(d) => d.delete(key).await,
            Store::S3(s) => s.delete(key).await,
        }
    }

    /// Copy the object into a new file at `tmp` (the analysis or a re-match
    /// reads it there). On failure no file is left.
    pub async fn read_to_temp(&self, key: &str, tmp: &Path) -> anyhow::Result<()> {
        check_key(key)?;
        if let Some(parent) = tmp.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .context("create temp dir")?;
        }
        match self {
            Store::Disk(d) => d.read_to_temp(key, tmp).await,
            Store::S3(s) => s.get_to_file(key, tmp).await,
        }
    }

    /// The whole object in memory: `Ok(None)` when it is missing (disk
    /// `NotFound`, S3 404), `Err` past `max` bytes or on any other error.
    pub async fn read_bytes(&self, key: &str, max: u64) -> anyhow::Result<Option<Vec<u8>>> {
        check_key(key)?;
        match self {
            Store::Disk(d) => d.read_bytes(key, max).await,
            Store::S3(s) => s.get_bytes(key, max).await,
        }
    }

    /// How the browser plays `key`: the local file, or a presigned URL valid
    /// for 6 hours from `now`.
    pub fn playback(&self, key: &str, mime: &str, now: DateTime<Utc>) -> anyhow::Result<Playback> {
        check_key(key)?;
        Ok(match self {
            Store::Disk(d) => Playback::Local {
                path: d.path(key)?,
                mime: mime.to_string(),
            },
            Store::S3(s) => {
                let (url, expires_at) = s.presign_get(key, now);
                Playback::Url { url, expires_at }
            }
        })
    }

    /// Disk on unix: free space on the cache dir's filesystem. S3 and other
    /// platforms: `None`.
    pub fn free_bytes(&self) -> Option<u64> {
        match self {
            Store::Disk(d) => d.free_bytes(),
            Store::S3(_) => None,
        }
    }
}

/// Files under one directory.
pub struct DiskStore {
    dir: PathBuf,
    /// `Some(v)`: `free_bytes` returns `v`.
    #[cfg(test)]
    free_override: std::sync::Mutex<Option<Option<u64>>>,
    #[cfg(test)]
    presence_unknown: std::sync::atomic::AtomicBool,
}

impl DiskStore {
    /// Files go under `<dir>/<key>`. Nothing is created until a file is put.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            #[cfg(test)]
            free_override: std::sync::Mutex::new(None),
            #[cfg(test)]
            presence_unknown: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Make `free_bytes` return `free` (tests of low-space eviction).
    #[cfg(test)]
    pub fn set_free_bytes(&self, free: Option<u64>) {
        *self
            .free_override
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(free);
    }

    /// Make `presence` return `Unknown`, as a failed check would.
    #[cfg(test)]
    pub fn set_presence_unknown(&self, on: bool) {
        self.presence_unknown
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }

    fn path(&self, key: &str) -> anyhow::Result<PathBuf> {
        check_key(key)?;
        Ok(self.dir.join(key))
    }

    async fn put_file(&self, key: &str, tmp: &Path) -> anyhow::Result<()> {
        let dest = self.path(key)?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .context("create cache dir")?;
        }
        if tokio::fs::rename(tmp, &dest).await.is_ok() {
            return Ok(());
        }
        // Another filesystem: copy, then drop the temp file.
        if let Err(e) = tokio::fs::copy(tmp, &dest).await {
            let _ = tokio::fs::remove_file(&dest).await;
            return Err(e).context("store cache file");
        }
        let _ = tokio::fs::remove_file(tmp).await;
        Ok(())
    }

    async fn presence(&self, key: &str) -> Presence {
        #[cfg(test)]
        if self
            .presence_unknown
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Presence::Unknown;
        }
        let Ok(path) = self.path(key) else {
            return Presence::Absent;
        };
        match tokio::fs::metadata(&path).await {
            Ok(m) if m.is_file() => Presence::Present,
            Ok(_) => Presence::Unknown,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Presence::Absent,
            Err(_) => Presence::Unknown,
        }
    }

    async fn delete(&self, key: &str) -> anyhow::Result<()> {
        match tokio::fs::remove_file(self.path(key)?).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context("delete cache file"),
        }
    }

    async fn read_bytes(&self, key: &str, max: u64) -> anyhow::Result<Option<Vec<u8>>> {
        use tokio::io::AsyncReadExt;
        let file = match tokio::fs::File::open(self.path(key)?).await {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context("open cache file"),
        };
        let mut body = Vec::new();
        // One byte past the cap tells a file of exactly `max` from a longer one.
        file.take(max.saturating_add(1))
            .read_to_end(&mut body)
            .await
            .context("read cache file")?;
        if body.len() as u64 > max {
            bail!("cache file larger than {max} bytes");
        }
        Ok(Some(body))
    }

    async fn read_to_temp(&self, key: &str, tmp: &Path) -> anyhow::Result<()> {
        if let Err(e) = tokio::fs::copy(self.path(key)?, tmp).await {
            let _ = tokio::fs::remove_file(tmp).await;
            return Err(e).context("read cache file");
        }
        Ok(())
    }

    fn free_bytes(&self) -> Option<u64> {
        #[cfg(test)]
        if let Some(free) = *self
            .free_override
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            return free;
        }
        free_space(&self.dir)
    }
}

/// Space available to unprivileged users on the filesystem of `dir`.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // statvfs field types differ by platform
fn free_space(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is NUL-terminated and `stat` points to writable memory
    // of the right type; statvfs only writes it.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so it filled `stat`.
    let stat = unsafe { stat.assume_init() };
    Some((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

#[cfg(not(unix))]
fn free_space(_dir: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory under the system temp dir, removed on drop.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("rpodder-store-{}", Uuid::now_v7()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let tmp = dir.join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let path = tmp.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn keys_are_a_uuid_and_a_short_extension() {
        let key = new_key(Some("MP3"));
        let (dir, file) = key.split_once('/').unwrap();
        assert_eq!(dir, "episodes");
        let (id, ext) = file.rsplit_once('.').unwrap();
        assert_eq!(ext, "mp3");
        assert_eq!(Uuid::parse_str(id).unwrap().get_version_num(), 7);
        assert_ne!(new_key(Some("mp3")), new_key(Some("mp3")));

        for hostile in [
            None,
            Some(""),
            Some("toolong"),
            Some("../.."),
            Some("a/b"),
            Some("m p3"),
            Some("mp3\0"),
            Some("é"),
        ] {
            let key = new_key(hostile);
            assert!(key.ends_with(".bin"), "{hostile:?} -> {key}");
            check_key(&key).unwrap();
        }
    }

    #[test]
    fn keys_cannot_leave_the_directory() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "episodes/../../x",
            "episodes/./x",
            "episodes//x",
            "episodes/x/",
            "episodes\\x",
            "episodes/x y",
            "episodes/%2e%2e",
        ] {
            assert!(check_key(bad).is_err(), "{bad}");
        }
        check_key("episodes/0190a0b2-7c3e-7000-8000-000000000000.m4a").unwrap();
        let store = Store::Disk(DiskStore::new("/cache"));
        assert_eq!(store.local_path("../etc/passwd"), None);
        assert_eq!(
            store.local_path("episodes/a.mp3"),
            Some(PathBuf::from("/cache/episodes/a.mp3"))
        );
    }

    #[tokio::test]
    async fn disk_put_renames_and_creates_parents() {
        let dir = TestDir::new();
        let store = Store::Disk(DiskStore::new(&dir.0));
        assert!(store.is_disk());
        assert_eq!(store.location(), dir.0.display().to_string());

        let tmp = temp_file(&dir.0, "dl", b"audio bytes");
        let key = new_key(Some("mp3"));
        assert_eq!(store.presence(&key).await, Presence::Absent);
        store.put_file(&key, &tmp, "audio/mpeg").await.unwrap();

        assert!(!tmp.exists(), "the temp file is renamed, not copied");
        let stored = store.local_path(&key).unwrap();
        assert_eq!(std::fs::read(&stored).unwrap(), b"audio bytes");
        assert_eq!(store.presence(&key).await, Presence::Present);

        let missing = dir.0.join("tmp/missing");
        assert!(
            store
                .put_file(&new_key(None), &missing, "audio/mpeg")
                .await
                .is_err()
        );
        assert!(store.put_file("../x", &stored, "audio/mpeg").await.is_err());
    }

    #[tokio::test]
    async fn disk_delete_read_and_playback() {
        let dir = TestDir::new();
        let store = Store::Disk(DiskStore::new(&dir.0));
        let key = new_key(Some("wav"));
        store
            .put_file(&key, &temp_file(&dir.0, "dl", b"RIFF...."), "audio/wav")
            .await
            .unwrap();

        let copy = dir.0.join("tmp/nested/analysis-in");
        store.read_to_temp(&key, &copy).await.unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"RIFF....");
        assert!(store.local_path(&key).unwrap().exists());

        let now = Utc::now();
        assert_eq!(
            store.playback(&key, "audio/wav", now).unwrap(),
            Playback::Local {
                path: dir.0.join(&key),
                mime: "audio/wav".into()
            }
        );
        assert!(store.playback("../x", "audio/wav", now).is_err());

        store.delete(&key).await.unwrap();
        assert_eq!(store.presence(&key).await, Presence::Absent);
        store.delete(&key).await.expect("absent is Ok");

        let lost = dir.0.join("tmp/lost");
        assert!(store.read_to_temp(&key, &lost).await.is_err());
        assert!(!lost.exists());
    }

    #[tokio::test]
    async fn disk_read_bytes_reads_caps_and_misses() {
        let dir = TestDir::new();
        let store = Store::Disk(DiskStore::new(&dir.0));
        let key = image_key("abc", 160, "png");
        assert_eq!(key, "images/abc-160.png");
        assert_eq!(store.read_bytes(&key, 10).await.unwrap(), None);
        store
            .put_file(&key, &temp_file(&dir.0, "img", b"0123456789"), "image/png")
            .await
            .unwrap();
        assert_eq!(
            store.read_bytes(&key, 10).await.unwrap().as_deref(),
            Some(&b"0123456789"[..])
        );
        assert!(store.read_bytes(&key, 9).await.is_err());
        assert!(store.read_bytes("../x", 10).await.is_err());
    }

    #[tokio::test]
    async fn disk_presence_unknown_on_other_errors() {
        let dir = TestDir::new();
        // `episodes` is a file, so `episodes/<key>` cannot be read.
        std::fs::write(dir.0.join("episodes"), b"not a dir").unwrap();
        let store = Store::Disk(DiskStore::new(&dir.0));
        assert_eq!(store.presence("episodes/a.mp3").await, Presence::Unknown);
        // A directory where the file should be.
        std::fs::create_dir_all(dir.0.join("other/a.mp3")).unwrap();
        assert_eq!(store.presence("other/a.mp3").await, Presence::Unknown);
        assert_eq!(store.presence("../a.mp3").await, Presence::Absent);
    }

    #[tokio::test]
    async fn disk_test_hooks() {
        let dir = TestDir::new();
        let disk = DiskStore::new(&dir.0);
        let key = new_key(Some("mp3"));
        disk.put_file(&key, &temp_file(&dir.0, "dl", b"x"))
            .await
            .unwrap();
        disk.set_presence_unknown(true);
        assert_eq!(disk.presence(&key).await, Presence::Unknown);
        disk.set_presence_unknown(false);
        assert_eq!(disk.presence(&key).await, Presence::Present);

        disk.set_free_bytes(Some(123));
        assert_eq!(disk.free_bytes(), Some(123));
        disk.set_free_bytes(None);
        assert_eq!(disk.free_bytes(), None);
        assert_eq!(disk.dir(), dir.0.as_path());
    }

    #[cfg(unix)]
    #[test]
    fn free_bytes_reads_the_filesystem() {
        let dir = TestDir::new();
        let store = Store::Disk(DiskStore::new(&dir.0));
        assert!(store.free_bytes().is_some_and(|b| b > 0));
        assert_eq!(free_space(&dir.0.join("missing")), None);
    }
}
