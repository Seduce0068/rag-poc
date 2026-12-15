//! 出力ファイルの書き込み補助。
//!
//! 途中で落ちても半端なファイルを残さないよう、一時ファイル → flush → sync → rename で置き換える。

use std::io::Write as _;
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
    // PID + 単調カウンタで一意化し、同一プロセスの並列呼び出しでも衝突しない。
    static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = path.with_file_name(format!(".{name}.{}.{nonce}.tmp", std::process::id()));
    let write_res: Result<(), String> = (|| {
        let mut file = std::fs::File::create(&temp)
            .map_err(|error| format!("failed to create temp file {}: {error}", temp.display()))?;
        file.write_all(content.as_bytes())
            .map_err(|error| format!("failed to write {}: {error}", temp.display()))?;
        file.flush()
            .map_err(|error| format!("failed to flush {}: {error}", temp.display()))?;
        file.sync_all()
            .map_err(|error| format!("failed to sync {}: {error}", temp.display()))?;
        Ok(())
    })();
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
}
