use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::config::INGEST_CHECKPOINT_FILE;

// 2: checkpoint キーに chunk_index を含めた（同一本文のチャンクを区別する）。
pub(super) const CHECKPOINT_VERSION: u64 = 2;

/// payload スキーマの版。`heading` / `modified` のような payload 項目を増やしたら
/// ここを上げる。版が変わると既存チェックポイントは無効化され、全チャンクが
/// 再 upsert される（古い payload のまま残るのを防ぐ）。
pub(super) const PAYLOAD_SCHEMA_VERSION: u64 = 3;

/// チェックポイントのキー = `source + "\0" + chunk_index + "\0" + 本文 SHA-256 hex`。
///
/// 本文だけをキーにすると、同一ファイル内に**同じ本文のチャンクが複数ある**場合に
/// 1 つに潰れてしまう（空チャンクや定型文で起きる）。潰れた状態で中断 → 再実行すると、
/// まだ書き込んでいない側が「書き込み済み」と誤判定されて**点が欠落する**。
/// そのため chunk_index も含めて 1 チャンク 1 キーにする。
pub fn checkpoint_key(source: &str, chunk_index: u64, text: &str) -> String {
    let fingerprint = crate::corpus_fingerprint(&[(source.to_string(), text.as_bytes().to_vec())]);
    format!("{source}\0{chunk_index}\0{}", fingerprint.sha256)
}

/// チェックポイントの状態（診断用）。`read_checkpoint` の `None` を原因別に分ける。
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointState {
    /// ファイルが無い（未 ingest の正常状態）。
    Missing,
    /// 読めてキー数が分かる。
    Readable(usize),
    /// 形式は正しいが payload スキーマ版が古い（次回 1 回だけ全量再投入になる）。
    Outdated,
    /// 壊れている・権限が無いなど。
    Corrupt,
}

/// Maximum bytes accepted for checkpoint / journal files (64 MiB).
pub(super) const MAX_CHECKPOINT_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum bytes accepted for a single corpus markdown file (32 MiB).
pub(super) const MAX_CORPUS_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum bytes accepted for an ingest lock metadata file (64 KiB).
pub(super) const MAX_LOCK_FILE_BYTES: u64 = 64 * 1024;

/// チェックポイントの状態を判定する（`doctor` 用。読み取りのみ）。
pub fn checkpoint_state(path: &Path) -> CheckpointState {
    let text = match crate::fsutil::read_to_string_limited(path, MAX_CHECKPOINT_BYTES) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CheckpointState::Missing;
        }
        Err(_) => return CheckpointState::Corrupt,
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return CheckpointState::Corrupt;
    };
    // 形式版が古い/新しいのは「壊れている」ではなく「作り直す」状態。
    // 破損として扱うと、版を上げただけで利用者にファイル削除を促してしまう。
    if value.get("version").and_then(Value::as_u64) != Some(CHECKPOINT_VERSION) {
        return CheckpointState::Outdated;
    }
    if value.get("payload_schema_version").and_then(Value::as_u64) != Some(PAYLOAD_SCHEMA_VERSION) {
        return CheckpointState::Outdated;
    }
    match value.get("keys").and_then(Value::as_array) {
        Some(entries) if entries.iter().all(Value::is_string) => {
            CheckpointState::Readable(entries.len())
        }
        _ => CheckpointState::Corrupt,
    }
}

/// チェックポイント JSON を読み、壊れていれば `None`（fail-open＝全量に戻す）。
/// 失敗の詳細はログに出さない（パス・内容を漏らさないため）。
/// チェックポイントを読む。壊れていれば `None`（呼び出し側は全量再取り込みへフォールバック）。
///
/// 診断（`doctor`）からも使うため公開している。形式は内部規約であり互換保証はしない。
pub fn read_checkpoint(path: &Path) -> Option<HashSet<String>> {
    let text = crate::fsutil::read_to_string_limited(path, MAX_CHECKPOINT_BYTES).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    if value.get("version").and_then(Value::as_u64) != Some(CHECKPOINT_VERSION) {
        return None;
    }
    // payload スキーマが変わっていたら差分投入をやめ、全量を入れ直す。
    if value.get("payload_schema_version").and_then(Value::as_u64) != Some(PAYLOAD_SCHEMA_VERSION) {
        return None;
    }
    let entries = value.get("keys")?.as_array()?;
    let mut keys = HashSet::with_capacity(entries.len());
    for entry in entries {
        keys.insert(entry.as_str()?.to_string());
    }
    Some(keys)
}

/// 途中経過ジャーナル。upsert が成功したチャンクのキーを 1 行 1 件で追記する。
///
/// 大量コーパス（数十万チャンク）では 1 回の ingest に数時間かかる。完了時にしか
/// checkpoint を書かないと、中断すると最初から埋め直しになる。ここに追記しておけば、
/// 次回は追記済みのキーを差分として扱える。
pub(super) fn journal_path(checkpoint: &Path) -> PathBuf {
    let mut path = checkpoint.to_path_buf();
    let name = format!(
        "{}.journal",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("ingest-checkpoint.json")
    );
    path.set_file_name(name);
    path
}

/// ジャーナルの先頭行。payload スキーマが変わったジャーナルは使わない。
pub(super) const JOURNAL_HEADER_PREFIX: &str = "#journal schema=";

pub(super) fn journal_header() -> String {
    format!("{JOURNAL_HEADER_PREFIX}{PAYLOAD_SCHEMA_VERSION}")
}

/// ジャーナルからキーを読む。
///
/// 先頭行のスキーマが現在の `PAYLOAD_SCHEMA_VERSION` と一致しないジャーナルは無視する。
/// 古いスキーマで書かれたジャーナルを信じると、payload を更新したのに該当チャンクを
/// スキップしてしまい、古い payload がコレクションに残る。
pub fn read_journal(checkpoint: &Path) -> HashSet<String> {
    let mut keys = HashSet::new();
    let Ok(text) =
        crate::fsutil::read_to_string_limited(&journal_path(checkpoint), MAX_CHECKPOINT_BYTES)
    else {
        return keys;
    };
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(journal_header().as_str()) {
        return keys;
    }
    for line in lines {
        let line = line.trim();
        // キーは `source\0hash` 形式。空行と壊れた行は捨てる。
        if !line.is_empty() && line.contains('\0') {
            keys.insert(line.to_string());
        }
    }
    keys
}

/// ジャーナルへ 1 バッチ分のキーを追記する（失敗しても ingest は止めない）。
pub(super) fn append_journal(checkpoint: &Path, keys: impl Iterator<Item = String>) {
    use std::io::Write as _;
    let path = journal_path(checkpoint);
    let new_file = !path.exists();
    let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    if new_file {
        let _ = writeln!(file, "{}", journal_header());
    }
    for key in keys {
        // キーに改行は含まれない（source + NUL + hash）ため 1 行 1 件で安全。
        if key.contains('\n') || key.contains('\r') {
            continue;
        }
        if writeln!(file, "{key}").is_err() {
            return;
        }
    }
    // 末尾の追記を OS へ渡す（プロセスが落ちても読めるようにする）。
    let _ = file.flush();
}

/// 一時ファイルへ書き、flush + sync + rename で原子的に置換する。
/// コーパス内ではなくリポジトリ内の出力先に置くため、コーパスは汚さない。
pub(super) fn write_checkpoint_atomic(path: &Path, keys: &HashSet<String>) -> Result<(), String> {
    let mut sorted: Vec<&String> = keys.iter().collect();
    sorted.sort();
    let values: Vec<&str> = sorted.iter().map(|key| key.as_str()).collect();
    let text = serde_json::to_string(&json!({
        "version": CHECKPOINT_VERSION,
        "payload_schema_version": PAYLOAD_SCHEMA_VERSION,
        "keys": values,
    }))
    .map_err(|_| "checkpoint serialization failed".to_string())?;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|_| "checkpoint directory create failed".to_string())?;
        }
    }
    crate::fsutil::write_file_atomic(path, &text).map_err(|_| "checkpoint write failed".to_string())
}

/// コーパス dir（外部 opt-in の可能性がある）には一切書き込まない。
/// チェックポイントの既定パス（リポジトリ内 `target/` 配下）。
///
/// 診断（`doctor`）からも使うため公開している。配置は内部規約であり互換保証はしない。
pub fn default_checkpoint_path() -> PathBuf {
    crate::config::repo_root()
        .join("ragcore")
        .join("target")
        .join(INGEST_CHECKPOINT_FILE)
}

/// コレクション単位の既定チェックポイント（`RAG_CHECKPOINT_PATH` があればそれ）。
///
/// 複数コレクションを扱うとき、単一ファイルを共有すると差分判定が混ざる。
/// 既定では `target/ingest-checkpoint-<collection>.json` に分ける。
pub fn checkpoint_path_for(collection: &str) -> PathBuf {
    if let Some(raw) = std::env::var_os("RAG_CHECKPOINT_PATH") {
        let path = PathBuf::from(raw);
        if !path.as_os_str().is_empty() {
            return path;
        }
    }
    let safe: String = collection
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe == "rag_poc_docs" {
        // 既定コレクションは従来パスのままにして既存の checkpoint を活かす。
        return default_checkpoint_path();
    }
    crate::config::repo_root()
        .join("ragcore")
        .join("target")
        .join(format!("ingest-checkpoint-{safe}.json"))
}
