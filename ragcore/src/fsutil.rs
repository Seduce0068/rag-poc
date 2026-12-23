//! 出力ファイルの書き込み補助。
//!
//! 途中で落ちても半端なファイルを残さないよう、一時ファイル → flush → sync → rename で置き換える。

use std::io::{Read as _, Write as _};
use std::path::Path;

/// 出力先の親ディレクトリが存在するかを確かめる。
///
/// 計算を全部終えた後に「書き込めない」と分かるのは無駄なので、入口で検査できるようにする。
pub fn ensure_output_dir(output: &Path) -> Result<(), String> {
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(format!(
                "output directory does not exist: {} (create it, or pass a path in an existing directory)",
                parent.display()
            ));
        }
    }
    Ok(())
}

/// 出力先を原子的に置き換える（一時ファイル → flush → sync → rename）。
pub fn write_file_atomic(path: &Path, content: &str) -> Result<(), String> {
    ensure_output_dir(path)?;
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("output");
    // PID + 単調カウンタで一意化し、O_EXCL (create_new) で既存ファイルや symlink の追従を防ぐ。
    static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    const MAX_TEMP_ATTEMPTS: usize = 16;
    let mut created: Option<(std::path::PathBuf, std::fs::File)> = None;
    let mut last_err: Option<std::io::Error> = None;
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let nonce = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let candidate = path.with_file_name(format!(".{name}.{}.{nonce}.tmp", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(error);
                continue;
            }
            Err(error) => {
                return Err(format!(
                    "failed to create temp file {}: {error}",
                    candidate.display()
                ));
            }
        }
    }
    let (temp, mut file) = match created {
        Some(pair) => pair,
        None => {
            let detail = last_err
                .map(|error| error.to_string())
                .unwrap_or_else(|| "file already exists".to_string());
            return Err(format!(
                "failed to create unique temp file for {}: {detail}",
                path.display()
            ));
        }
    };
    let write_res: Result<(), String> = (|| {
        file.write_all(content.as_bytes())
            .map_err(|error| format!("failed to write {}: {error}", temp.display()))?;
        file.flush()
            .map_err(|error| format!("failed to flush {}: {error}", temp.display()))?;
        file.sync_all()
            .map_err(|error| format!("failed to sync {}: {error}", temp.display()))?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!(
            "failed to replace {} with {}: {error}",
            path.display(),
            temp.display()
        ));
    }
    Ok(())
}

/// Read a UTF-8 file up to `max_bytes`, failing closed when the file exceeds
/// the limit instead of allocating unbounded memory.
///
/// Preserves the underlying `std::io::ErrorKind` (such as `NotFound`) and
/// returns `ErrorKind::InvalidData` when the file exceeds `max_bytes` or is
/// not valid UTF-8.
pub fn read_to_string_limited(path: &Path, max_bytes: u64) -> std::io::Result<String> {
    read_to_string_limited_from(std::fs::File::open(path)?, max_bytes)
}

/// Read an already opened `file` up to `max_bytes`.
///
/// Lets callers verify what they opened (type, owner, no followed symlink)
/// before any bytes are read. Limits and error kinds match
/// [`read_to_string_limited`].
pub fn read_to_string_limited_from(file: std::fs::File, max_bytes: u64) -> std::io::Result<String> {
    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("file exceeds {max_bytes}-byte limit"),
        ));
    }
    String::from_utf8(buf).map_err(|error| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("file is not valid UTF-8: {error}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 既存内容を置き換え、一時ファイルを残さない。
    #[test]
    fn write_file_atomic_replaces_without_leftovers() {
        let dir = std::env::temp_dir().join(format!("ragcore-atomic-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.json");
        std::fs::write(&path, "old").unwrap();
        write_file_atomic(&path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0, "temp file left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// rename に失敗したとき一時ファイルを残さない。
    #[test]
    fn write_file_atomic_cleans_up_temp_on_rename_failure() {
        let dir = std::env::temp_dir().join(format!("ragcore-atomic-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target_dir = dir.join("existing-dir");
        std::fs::create_dir_all(&target_dir).unwrap();
        let err = write_file_atomic(&target_dir, "content").unwrap_err();
        assert!(err.contains("failed to replace"), "err: {err}");
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0, "temp file left behind on rename failure");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 親が無ければパスと対処を示して失敗する。
    #[test]
    fn ensure_output_dir_reports_missing_parent() {
        let missing = std::env::temp_dir().join("ragcore-no-such-dir/x.json");
        let err = ensure_output_dir(&missing).unwrap_err();
        assert!(
            err.contains("output directory does not exist"),
            "err: {err}"
        );
    }

    #[test]
    fn read_to_string_limited_enforces_limit_and_preserves_not_found() {
        let dir = std::env::temp_dir().join(format!("ragcore-read-lim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("missing.txt");
        let missing_err = read_to_string_limited(&missing, 16).unwrap_err();
        assert_eq!(missing_err.kind(), std::io::ErrorKind::NotFound);

        let exact = dir.join("exact.txt");
        std::fs::write(&exact, "12345678").unwrap();
        assert_eq!(read_to_string_limited(&exact, 8).unwrap(), "12345678");

        let oversized_err = read_to_string_limited(&exact, 7).unwrap_err();
        assert_eq!(oversized_err.kind(), std::io::ErrorKind::InvalidData);
        assert!(oversized_err.to_string().contains("7-byte limit"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn write_file_atomic_never_follows_preexisting_temp_symlink() {
        use std::os::unix::fs::symlink;

        let dir =
            std::env::temp_dir().join(format!("ragcore-atomic-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "untouched").unwrap();
        let target = dir.join("out.json");
        // Pre-seed a range of candidate temp names with symlinks to victim.
        let pid = std::process::id();
        for nonce in 0..8 {
            let link = dir.join(format!(".out.json.{pid}.{nonce}.tmp"));
            let _ = symlink(&victim, &link);
        }

        write_file_atomic(&target, "fresh").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "fresh");
        assert_eq!(
            std::fs::read_to_string(&victim).unwrap(),
            "untouched",
            "symlink target must never be overwritten"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
