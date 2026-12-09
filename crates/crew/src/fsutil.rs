//! Filesystem helpers: atomic writes, JSON files, directory copy/remove, async twins.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub fn ensure_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))
}

pub fn read_text(file: &Path) -> Option<String> {
    fs::read_to_string(file).ok()
}

/// Atomic write: temp file + rename, so a crash never leaves half a file. Creates parent dirs.
pub fn write_atomic(file: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = file.parent() {
        ensure_dir(parent)?;
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = file.with_file_name(name);
    fs::write(&tmp, data).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, file).with_context(|| format!("renaming to {}", file.display()))?;
    Ok(())
}

pub fn read_json<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// Pretty JSON, written atomically.
pub fn write_json<T: Serialize + ?Sized>(file: &Path, data: &T) -> Result<()> {
    write_atomic(file, &serde_json::to_vec_pretty(data)?)
}

/// Recursive copy of `src` into `dst` (created). Symlinks are skipped.
pub fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    ensure_dir(dst)?;
    for entry in fs::read_dir(src).with_context(|| format!("reading {}", src.display()))? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), &to)
                .with_context(|| format!("copying {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Remove a file or directory tree; a missing path is fine.
pub fn remove_path(path: &Path) -> Result<()> {
    let res = match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => Err(e),
    };
    res.with_context(|| format!("removing {}", path.display()))
}

/// Blocking fs work off the async executor.
pub mod asyncfs {
    use std::path::{Path, PathBuf};

    use anyhow::{Result, anyhow};
    use serde::Serialize;
    use serde::de::DeserializeOwned;

    async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|e| anyhow!("blocking task failed: {e}"))
    }

    pub async fn read_text(file: &Path) -> Option<String> {
        let file = file.to_path_buf();
        blocking(move || super::read_text(&file))
            .await
            .ok()
            .flatten()
    }

    pub async fn read_json<T: DeserializeOwned + Send + 'static>(file: &Path) -> Option<T> {
        let file = file.to_path_buf();
        blocking(move || super::read_json(&file))
            .await
            .ok()
            .flatten()
    }

    pub async fn write_atomic(file: &Path, data: Vec<u8>) -> Result<()> {
        let file = file.to_path_buf();
        blocking(move || super::write_atomic(&file, &data)).await?
    }

    pub async fn write_json<T: Serialize>(file: &Path, data: &T) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(data)?;
        write_atomic(file, bytes).await
    }

    pub async fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
        let (s, d): (PathBuf, PathBuf) = (src.to_path_buf(), dst.to_path_buf());
        blocking(move || super::copy_dir(&s, &d)).await?
    }

    pub async fn remove_path(path: &Path) -> Result<()> {
        let p = path.to_path_buf();
        blocking(move || super::remove_path(&p)).await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-fsutil-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn atomic_write_and_json_round_trip() {
        let t = tmp("json");
        let f = t.join("a/b/x.json");
        write_json(&f, &serde_json::json!({"k": 1})).unwrap();
        assert_eq!(read_json::<serde_json::Value>(&f).unwrap()["k"], 1);
        write_atomic(&f, b"hi").unwrap();
        assert_eq!(read_text(&f).as_deref(), Some("hi"));
        assert_eq!(
            fs::read_dir(f.parent().unwrap()).unwrap().count(),
            1,
            "no temp file left"
        );
        assert!(read_json::<serde_json::Value>(&t.join("missing")).is_none());
        let _ = fs::remove_dir_all(t);
    }

    #[test]
    fn concurrent_same_stem_writes_do_not_collide() {
        let t = tmp("race");
        std::thread::scope(|sc| {
            for i in 0..8 {
                let t = &t;
                sc.spawn(move || {
                    for _ in 0..20 {
                        write_atomic(&t.join("a.json"), format!("{i}").as_bytes()).unwrap();
                        write_atomic(&t.join("a.yaml"), b"y").unwrap();
                    }
                });
            }
        });
        assert_eq!(fs::read_dir(&t).unwrap().count(), 2, "no temp left");
        let _ = fs::remove_dir_all(t);
    }

    #[test]
    fn copy_and_remove() {
        let t = tmp("copy");
        fs::create_dir_all(t.join("s/sub")).unwrap();
        fs::write(t.join("s/a.txt"), "a").unwrap();
        fs::write(t.join("s/sub/b.txt"), "b").unwrap();
        copy_dir(&t.join("s"), &t.join("d")).unwrap();
        assert_eq!(fs::read_to_string(t.join("d/sub/b.txt")).unwrap(), "b");
        remove_path(&t.join("d")).unwrap();
        assert!(!t.join("d").exists());
        remove_path(&t.join("d")).unwrap();
        remove_path(&t.join("s/a.txt")).unwrap();
        assert!(!t.join("s/a.txt").exists());
        let _ = fs::remove_dir_all(t);
    }

    #[tokio::test]
    async fn async_twins() {
        let t = tmp("async");
        let f = t.join("x.json");
        asyncfs::write_json(&f, &vec![1, 2]).await.unwrap();
        assert_eq!(asyncfs::read_json::<Vec<i32>>(&f).await, Some(vec![1, 2]));
        assert!(asyncfs::read_text(&f).await.is_some());
        asyncfs::remove_path(&f).await.unwrap();
        assert!(asyncfs::read_text(&f).await.is_none());
        let _ = fs::remove_dir_all(t);
    }
}
