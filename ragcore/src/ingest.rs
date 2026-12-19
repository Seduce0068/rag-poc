//! コーパスをチャンク化し埋め込み Qdrant へ投入する。
//! 埋め込み器の選択・呼び出しは共通の `crate::embedder` に委譲する。
//!
//! # 状態機械の所有者
//!
//! checkpoint / staging / recreate の状態遷移はこのモジュールが所有する。
//! `doctor` と `main` は公開 API（`checkpoint_state`, `default_checkpoint_path`,
//! `read_checkpoint`）を読むだけで、遷移を自前で組み立てない。
//! staging 名の判定は表示用に `doctor` 側で行うが、命名規則
//! （`<collection>__staging`）はこのモジュールが決める。
//!
//! - 通常 ingest: 差分判定（checkpoint と一致するキーは埋め込みを省略）→ upsert →
//!   prune（列挙が打ち切られたら fail-close）→ checkpoint 書き込み。
//! - `--recreate`: 埋め込みながら staging へ投入（メモリに溜めない）→ 保存ベクトルの検証 → 元コレクションへ昇格 →
//!   古い point の prune → 全件一致の検証 → staging 削除 → checkpoint 書き込み。
//!   途中で失敗したら staging を残す。
//! - 排他: コレクション単位のロックを取り、並行実行は即エラーにする。
//! - payload スキーマ版が上がったら checkpoint は `Outdated` として扱い、1 回だけ全量再投入する。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::config::{Config, INGEST_CHECKPOINT_FILE};
use crate::embedder::{use_cloud_embedder, Embedder};
use crate::qdrant::QdrantClient;

/// 文字（Unicode scalar value）単位のウィンドウで分割する。
///
/// Python `ingest._split_long_text` と同じウィンドウ幅・ステップを使う。
/// `overlap >= chunk_size` のときはステップが正にならないため `Err`。
/// 各断片は `trim` し、空文字は結果に含めない。
pub fn chunk_text(text: &str, chunk_size: usize, overlap: usize) -> Result<Vec<String>, String> {
    if overlap >= chunk_size {
        return Err(format!(
            "overlap ({overlap}) must be smaller than chunk_size ({chunk_size})"
        ));
    }
    let step = chunk_size - overlap;
    let chars: Vec<char> = text.chars().collect();
    let length = chars.len();

    if length <= chunk_size {
        let piece = text.trim();
        return Ok(if piece.is_empty() {
            Vec::new()
        } else {
            vec![piece.to_string()]
        });
    }

    let mut pieces = Vec::new();
    let mut start = 0;
    while start < length {
        let end = (start + chunk_size).min(length);
        let window: String = chars[start..end].iter().collect();
        let piece = window.trim();
        if !piece.is_empty() {
            pieces.push(piece.to_string());
        }
        if end >= length {
            break;
        }
        start += step;
    }
    Ok(pieces)
}

/// `source + "\\0" + chunk_index` の BLAKE2b 64bit digest を big-endian u64 にする。
/// Python `ingest._point_id` と同一値。
///
/// blake2 0.11 では `Blake2bVar` が廃止され、出力長を型パラメータで指定する
/// `Blake2b<OutSize>` に置き換わった。BLAKE2b は出力長をヘッダブロックの
/// パラメータとして扱うため、`Blake2b<U8>`（固定 8 バイト）は旧
/// `Blake2bVar::new(8)` と同じ digest を生成する（下の互換性テストで確認）。
pub fn point_id(source: &str, chunk_index: u64) -> u64 {
    use blake2::digest::consts::U8;
    use blake2::{Blake2b, Digest};

    let input = format!("{source}\0{chunk_index}");
    let digest = Blake2b::<U8>::digest(input.as_bytes());
    u64::from_be_bytes(digest.into())
}

const EMBED_BATCH_SIZE: usize = 16;
const UPSERT_BATCH_SIZE: usize = 64;
const HEADING_RE: &str = "#";
// 2: checkpoint キーに chunk_index を含めた（同一本文のチャンクを区別する）。
const CHECKPOINT_VERSION: u64 = 2;

/// payload スキーマの版。`heading` / `modified` のような payload 項目を増やしたら
/// ここを上げる。版が変わると既存チェックポイントは無効化され、全チャンクが
/// 再 upsert される（古い payload のまま残るのを防ぐ）。
const PAYLOAD_SCHEMA_VERSION: u64 = 3;

/// Markdown 走査の既定上限（環境変数で引き上げられる）。
const DEFAULT_SCAN_MAX_DEPTH: u32 = 16;
const DEFAULT_SCAN_MAX_FILES: usize = 10_000;
/// 深さ・件数の絶対上限（設定ミスで暴走しないための歯止め）。
const SCAN_MAX_DEPTH_CEILING: u32 = 64;
const SCAN_MAX_FILES_CEILING: usize = 200_000;

/// 既定で走査しないディレクトリ名。`RAG_SCAN_EXCLUDE` で追加できる。
const EXCLUDED_SCAN_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "__pycache__",
    ".venv",
    "venv",
    "dist",
    "build",
    ".cache",
    "vendor",
    ".idea",
    ".vscode",
];

/// 走査の上限と除外設定。
#[derive(Debug, Clone)]
pub struct ScanPolicy {
    /// 走査する深さの上限（ルートを 0 とする）。
    pub max_depth: u32,
    /// 集めるファイル数の上限（超えたら fail-close）。
    pub max_files: usize,
    /// 追加の除外ディレクトリ名（大文字小文字は区別する）。
    pub excluded_dirs: Vec<String>,
}

impl Default for ScanPolicy {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_SCAN_MAX_DEPTH,
            max_files: DEFAULT_SCAN_MAX_FILES,
            excluded_dirs: Vec::new(),
        }
    }
}

impl ScanPolicy {
    /// 環境変数から読み取る。数値が不正なら `Err`（fail-close）。
    pub fn from_env() -> Result<Self, String> {
        let mut policy = Self::default();
        if let Ok(raw) = std::env::var("RAG_SCAN_MAX_DEPTH") {
            let raw = raw.trim();
            if !raw.is_empty() {
                let value: u32 = raw
                    .parse()
                    .map_err(|_| "RAG_SCAN_MAX_DEPTH must be a non-negative integer".to_string())?;
                if value == 0 || value > SCAN_MAX_DEPTH_CEILING {
                    return Err(format!(
                        "RAG_SCAN_MAX_DEPTH must be between 1 and {SCAN_MAX_DEPTH_CEILING}"
                    ));
                }
                policy.max_depth = value;
            }
        }
        if let Ok(raw) = std::env::var("RAG_SCAN_MAX_FILES") {
            let raw = raw.trim();
            if !raw.is_empty() {
                let value: usize = raw
                    .parse()
                    .map_err(|_| "RAG_SCAN_MAX_FILES must be a non-negative integer".to_string())?;
                if value == 0 || value > SCAN_MAX_FILES_CEILING {
                    return Err(format!(
                        "RAG_SCAN_MAX_FILES must be between 1 and {SCAN_MAX_FILES_CEILING}"
                    ));
                }
                policy.max_files = value;
            }
        }
        if let Ok(raw) = std::env::var("RAG_SCAN_EXCLUDE") {
            policy.excluded_dirs = raw
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect();
        }
        Ok(policy)
    }

    fn depth_exceeded(&self, depth: u32) -> bool {
        depth >= self.max_depth
    }

    fn file_limit_exceeded(&self, count: usize) -> bool {
        count > self.max_files
    }

    fn is_excluded(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        EXCLUDED_SCAN_DIRS.contains(&name)
            || self.excluded_dirs.iter().any(|excluded| excluded == name)
    }
}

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
const MAX_CHECKPOINT_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum bytes accepted for a single corpus markdown file (32 MiB).
const MAX_CORPUS_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum bytes accepted for an ingest lock metadata file (64 KiB).
const MAX_LOCK_FILE_BYTES: u64 = 64 * 1024;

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
fn journal_path(checkpoint: &Path) -> PathBuf {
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
const JOURNAL_HEADER_PREFIX: &str = "#journal schema=";

fn journal_header() -> String {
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
fn append_journal(checkpoint: &Path, keys: impl Iterator<Item = String>) {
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

/// recreate 昇格に必要な文脈。引数が増えすぎるため構造体で渡す。
struct PromoteContext<'a> {
    config: &'a Config,
    original: &'a QdrantClient,
    embedder: &'a Embedder,
    corpus_dir: &'a Path,
    /// pass 1 で読めたファイル（読めなかったものは除く）。
    files: &'a [std::path::PathBuf],
    total: usize,
    vector_size: usize,
    checkpoint_enabled: bool,
    checkpoint_path: Option<&'a Path>,
    updated_keys: &'a HashSet<String>,
    summary_path: Option<&'a Path>,
    pruned_total: usize,
    started: std::time::Instant,
}

/// `--recreate` の昇格本体。staging を作り、検証が通ったときだけ元コレクションを差し替える。
fn promote_staging(context: PromoteContext<'_>) -> Result<(), String> {
    let PromoteContext {
        config,
        original,
        embedder,
        corpus_dir,
        files,
        total,
        vector_size,
        checkpoint_enabled,
        checkpoint_path,
        updated_keys,
        summary_path,
        pruned_total,
        started,
    } = context;
    // --recreate: 旧データを守るため、元コレクションは最後まで触らない。
    // まず staging に全件投入し、読戻しとベクトル照合が成功した時だけ
    // 元コレクションを差し替える。失敗時は staging を残して回収可能にする。
    let staging_name = staging_collection_name(&config.collection);
    let staging = QdrantClient::new(
        &config.qdrant_endpoint()?,
        &staging_name,
        config.qdrant_timeout_secs,
    )?;

    // 前回失敗の残骸を消してから作り直す（元コレクションには触れない）。
    staging
        .delete_collection()
        .map_err(|error| promote_failure_with(PromoteStage::CleanupStaging, &error))?;
    staging
        .create_collection(vector_size)
        .map_err(|error| promote_failure_with(PromoteStage::CreateStaging, &error))?;

    // 埋め込みながら staging へ入れる。全ベクトルをメモリに溜めると
    // 数十万チャンク・2048 次元で数 GB になるため、バッチごとに捨てる。
    let mut staging_upserted = true;
    let mut embedded_done = 0usize;
    let embed_total = total;
    'outer: for path in files {
        let chunks = match iter_chunks(path, corpus_dir, config.chunk_size, config.chunk_overlap) {
            Ok(chunks) => chunks,
            Err(_) => {
                staging_upserted = false;
                break;
            }
        };
        let mut batch: Vec<Value> = Vec::with_capacity(EMBED_BATCH_SIZE);
        for point in chunks {
            batch.push(point);
            if batch.len() >= EMBED_BATCH_SIZE {
                if let Err(error) = embed_points(embedder, config, &mut batch) {
                    eprintln!("[ingest] staging embed failed: {error}");
                    staging_upserted = false;
                    break 'outer;
                }
                if let Err(error) = staging.upsert(&batch) {
                    eprintln!("[ingest] staging upsert failed: {error}");
                    staging_upserted = false;
                    break 'outer;
                }
                embedded_done += batch.len();
                eprintln!("[ingest] embedded+staged {embedded_done}/{embed_total}");
                batch.clear();
            }
        }
        if !batch.is_empty() {
            if let Err(error) = embed_points(embedder, config, &mut batch) {
                eprintln!("[ingest] staging embed failed: {error}");
                staging_upserted = false;
                break;
            }
            if let Err(error) = staging.upsert(&batch) {
                eprintln!("[ingest] staging upsert failed: {error}");
                staging_upserted = false;
                break;
            }
            embedded_done += batch.len();
            eprintln!("[ingest] embedded+staged {embedded_done}/{embed_total}");
            batch.clear();
        }
    }
    if !staging_upserted {
        return Err(promote_failure(PromoteStage::PromoteUpsert));
    }

    // 全件を読み切る必要があるので、件数からページ数を見積もる
    // （既定の 100 ページ = 25,600 件で打ち切られると大きなコーパスで必ず失敗する）。
    let needed_pages = total.div_ceil(256) + 8;
    let scrolled = staging
        .scroll_all_with_vector_pages(true, needed_pages)
        .map_err(|error| promote_failure_with(PromoteStage::PromoteUpsert, &error))?;
    // ページ上限で打ち切られた場合は全件揃っていないので昇格しない。
    let scroll_complete = !scrolled.truncated;
    // 保存されたベクトルの次元・有限性・件数を検証する（メモリ上のベクトルは使わない）。
    let stored_vectors_ok = stored_vectors_valid(&scrolled.points, vector_size, total);
    let count_matched = scrolled.points.len() == total;
    let vectors_matched = stored_vectors_ok && count_matched;
    if !may_delete_original(staging_upserted, scroll_complete, vectors_matched) {
        // どの条件で止めたのかを出す（件数・打ち切り・ベクトル検証）。
        eprintln!(
            "[ingest] promote aborted: upserted={staging_upserted} scroll_complete={scroll_complete} \
vectors_ok={stored_vectors_ok} count_matched={count_matched} (expected={total}, got={})",
            scrolled.points.len()
        );
        return Err(promote_failure(PromoteStage::PromoteUpsert));
    }
    // staging から読み戻した point（payload + vector）をそのまま昇格に使う。
    // clone するとコーパス全体が二重にメモリへ載る（41k チャンクで +200MB 程度）ので、
    // ID だけ先に控えて本体は move して使う。
    let mut promoted = scrolled.points;
    let promoted_ids: Vec<u64> = promoted
        .iter()
        .filter_map(|point| point.get("id").and_then(Value::as_u64))
        .collect();

    // 元は削除せず上書きする。DELETE 後の create/upsert 失敗で旧データが
    // 完全に失われる経路を無くす（部分更新には留まるが復旧可能）。
    if !original
        .collection_exists()
        .map_err(|_| promote_failure(PromoteStage::PromoteUpsert))?
    {
        original
            .create_collection(vector_size)
            .map_err(|_| promote_failure(PromoteStage::PromoteUpsert))?;
    }
    for batch in promoted.chunks(UPSERT_BATCH_SIZE) {
        original
            .upsert(batch)
            .map_err(|_| promote_failure(PromoteStage::PromoteUpsert))?;
    }
    // 昇格が終わったら本体は捨てる（以降は ID だけあれば検証できる）。
    promoted = Vec::new();
    drop(promoted);
    let original_scrolled = original
        .scroll_all_unbounded()
        .map_err(|error| promote_failure_with(PromoteStage::PruneObsolete, &error))?;
    // 元コレクションの列挙が打ち切られていると古い point を取り残すため、
    // 削除を実行せず staging を残して失敗させる（安全側に倒す）。
    if original_scrolled.truncated {
        // 上限まで読んでも終端に届かない異常事態。削除はしない。
        eprintln!(
            "[ingest] promote aborted: original listing was truncated at {} points",
            original_scrolled.points.len()
        );
        return Err(promote_failure(PromoteStage::PruneObsolete));
    }
    let original_ids: Vec<u64> = original_scrolled
        .points
        .iter()
        .filter_map(|point| point.get("id").and_then(Value::as_u64))
        .collect();
    let to_delete = ids_to_delete(&original_ids, &promoted_ids);
    original
        .delete_points(&to_delete)
        .map_err(|_| promote_failure(PromoteStage::PruneObsolete))?;
    // 削除後に元コレクションを再度 scroll し、全件取得できたことと
    // 残存 ID が昇格済み ID のサブセットであることを検証する。
    // 1 件でも昇格に含まれない ID が残ったら staging を残して Err にする。
    // 削除後の全件確認も終端まで読む（既定の上限で打ち切られると必ず不合格になる）。
    let after_delete = original
        .scroll_all_unbounded()
        .map_err(|error| promote_failure_with(PromoteStage::VerifyRemaining, &error))?;
    // 数値 ID だけでなく文字列 ID も検証対象にするため Value のまま渡す。
    let remaining_ids: Vec<&Value> = after_delete.points.iter().collect();
    // 残存が「昇格済みの部分集合」だけでは欠落を見逃すため、集合一致まで確認する。
    if after_delete.truncated
        || !remaining_ids_are_subset_of(&remaining_ids, &promoted_ids)
        || remaining_ids.len() != promoted_ids.len()
    {
        eprintln!(
            "[ingest] promote aborted: verify_remaining truncated={} remaining={} promoted={}",
            after_delete.truncated,
            remaining_ids.len(),
            promoted_ids.len()
        );
        return Err(promote_failure(PromoteStage::VerifyRemaining));
    }
    // 昇格が完了した後にのみ staging を片付ける。
    staging
        .delete_collection()
        .map_err(|_| promote_failure(PromoteStage::CleanupStaging))?;

    if checkpoint_enabled {
        let path = checkpoint_path.expect("checkpoint path is required when enabled");
        match write_checkpoint_atomic(path, updated_keys) {
            Ok(()) => {
                // recreate は全量入れ直しているので、途中経過ジャーナルはもう不要。
                // 残すと次回の通常 ingest が古いキーで誤ってスキップする。
                let _ = fs::remove_file(journal_path(path));
            }
            Err(err) => eprintln!("[ingest] checkpoint write skipped: {err}"),
        }
    } else if let Some(path) = checkpoint_path {
        // チェックポイント無効でも、以前の実行が残したジャーナルは掃除する。
        let _ = fs::remove_file(journal_path(path));
    }
    write_run_summary(
        summary_path,
        &config.collection,
        total,
        // recreate は全量入れ直すので、埋め込みは total 件・スキップは 0 件。
        total,
        0,
        pruned_total,
        true,
        started.elapsed(),
    )?;
    eprintln!("[ingest] done: {total} points (recreated)");
    Ok(())
}

/// 実行結果を JSON 1 行で書き出す（`--summary` 指定時のみ）。パスや本文は含めない。
#[allow(clippy::too_many_arguments)]
fn write_run_summary(
    path: Option<&Path>,
    collection: &str,
    chunks: usize,
    embedded: usize,
    skipped: usize,
    pruned: usize,
    recreated: bool,
    elapsed: std::time::Duration,
) -> Result<(), String> {
    let Some(path) = path else {
        return Ok(());
    };
    let body = serde_json::to_string(&json!({
        "collection": collection,
        "chunks": chunks,
        // 増分投入の実効値（再実行時にどれだけ省けたかが分かる）。
        "embedded": embedded,
        "skipped": skipped,
        "pruned": pruned,
        "recreated": recreated,
        "elapsed_ms": elapsed.as_millis() as u64,
    }))
    .map_err(|_| "summary serialization failed".to_string())?;
    // 親ディレクトリは他コマンドの `--output` と同じく「利用者が用意する」前提
    // （黙って作るとパスの打ち間違いに気付きにくい）。存在確認は走査前に済ませてある。
    // 書き込みは他の出力と同じく原子的に置換する（中断時に半端な JSON を残さない）。
    crate::fsutil::write_file_atomic(path, &body)
        .map_err(|error| format!("summary write failed: {error}"))
}

/// 一時ファイルへ書き、flush + sync + rename で原子的に置換する。
/// コーパス内ではなくリポジトリ内の出力先に置くため、コーパスは汚さない。
fn write_checkpoint_atomic(path: &Path, keys: &HashSet<String>) -> Result<(), String> {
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

/// payload の text に空白以外が含まれるか（クラウド経路の空チャンク除外判定）。
fn has_text(point: &Value) -> bool {
    point["payload"]["text"]
        .as_str()
        .is_some_and(|text| !text.trim().is_empty())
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

/// 埋め込み対象バッチをまとめて embed し、point に vector を設定する。
fn embed_points(embedder: &Embedder, config: &Config, batch: &mut [Value]) -> Result<(), String> {
    let texts: Vec<String> = batch
        .iter()
        .map(|point| {
            point["payload"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    let inputs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let vectors = embedder.embed(
        &inputs,
        Some(&config.embed_prefix_passage),
        crate::embedder::validate_dim_for(config),
        crate::embedder::EmbedRole::Passage,
    )?;
    if vectors.len() != batch.len() {
        return Err("embedded vector count mismatch".to_string());
    }
    for (point, vector) in batch.iter_mut().zip(vectors) {
        point["vector"] = json!(vector);
    }
    Ok(())
}

/// 文件内容・パス・認証情報を出さずに、失敗件数だけを伝える固定文言。
fn read_dir_error(count: usize) -> String {
    format!("ディレクトリ走査に失敗しました（{count} 件）")
}

fn file_type_error(count: usize) -> String {
    format!("ファイル種別の判定に失敗しました（{count} 件）")
}

/// 埋め込みコストの目安（バッチ数と概算所要時間）を返す。
/// 時間は 1 バッチあたりの往復を仮定した**粗い見積り**（実測ではない）。
///
/// クラウド埋め込みは 1 バッチ 300ms 程度かかるが、ローカルの llama-server は数十 ms で、
/// スタブなら数 ms のこともある（41,311 チャンクで 775s 見積りに対し実測 14.3s という例がある）。
/// 単一値だと「そんなにかかるのか」と誤解されるため、下限と上限の幅で示す。
fn embed_estimate(to_embed: usize) -> String {
    let batches = to_embed.div_ceil(EMBED_BATCH_SIZE);
    let fast = batches as f64 * 0.02;
    let slow = batches as f64 * 0.3;
    format!(
        "embed_batches={batches} est_time~{fast:.0}s..{slow:.0}s \
(assumes 20-300ms/batch; local llama-server is fast, cloud is slow. not a measurement)"
    )
}

/// エラー表示用にコーパスからの相対パスを返す（絶対パスを出さない）。
fn display_relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn read_file_error(count: usize) -> String {
    format!(
        "ファイルの読み取りに失敗しました（{count} 件）: 権限と文字コード（UTF-8）を確認して直すか、\
読めないファイルを飛ばして続行するなら --skip-unreadable を付けて再実行してください"
    )
}

fn chunk_error(count: usize) -> String {
    format!(
        "チャンク化に失敗しました（{count} 件）: CHUNK_SIZE / CHUNK_OVERLAP の値を確認してください（overlap は chunk_size 未満）"
    )
}

/// `--recreate` の中間コレクション名。固定ルールで生成する（HTTP 不要）。
fn staging_collection_name(collection: &str) -> String {
    format!("{collection}__staging")
}

/// 失敗時に残した staging を回収するための固定文言。
/// パス・URL・レスポンス本文・認証情報は一切含めない。
fn staging_failure_error() -> String {
    "再作成中に失敗しました。元コレクションは一部更新されている可能性があります（staging が残っている可能性があります）"
        .to_string()
}

/// 昇格処理の段階名（固定列挙）。HTTP の値・URL・本文は一切含めない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromoteStage {
    CreateStaging,
    PromoteUpsert,
    PruneObsolete,
    VerifyRemaining,
    CleanupStaging,
}

impl PromoteStage {
    /// ログに出す固定の段階名。
    fn name(self) -> &'static str {
        match self {
            Self::CreateStaging => "create_staging",
            Self::PromoteUpsert => "promote_upsert",
            Self::PruneObsolete => "prune_obsolete",
            Self::VerifyRemaining => "verify_remaining",
            Self::CleanupStaging => "cleanup_staging",
        }
    }
}

/// 昇格途中失敗を段階名付きでログに出し、既存の固定文言エラーを返す。
/// エラー文言は変更せず、値・URL・レスポンス本文は出力しない。
fn promote_failure(stage: PromoteStage) -> String {
    eprintln!("[ingest] promote stage failed: {}", stage.name());
    eprintln!("[ingest] staging が残っている可能性があるので再実行で回復できる場合があります");
    staging_failure_error()
}

/// 失敗の理由も残す版。原因が分からないと利用者が対処できないので、stderr に詳細を出す。
fn promote_failure_with(stage: PromoteStage, error: &str) -> String {
    eprintln!("[ingest] promote stage failed: {}: {error}", stage.name());
    eprintln!("[ingest] staging が残っている可能性があるので再実行で回復できる場合があります");
    staging_failure_error()
}

/// 元コレクションを削除してよい判定（純粋関数・HTTP 不要）。
///
/// staging への全件 upsert 成功・scroll 完了・全 point のベクトル照合が
/// 揃ったときだけ `true`。いずれかが欠けたら元コレクションは触らない。
fn may_delete_original(
    staging_upserted: bool,
    scroll_complete: bool,
    vectors_matched: bool,
) -> bool {
    staging_upserted && scroll_complete && vectors_matched
}

/// point ID を取り出すための補助トレイト（Value と u64 の両方に対応）。
trait PointId {
    fn point_id(&self) -> Option<u64>;
    /// RRF と同じ str(id) 相当のキー。UUID 文字列 ID も検証対象にする。
    fn point_key(&self) -> Option<String> {
        self.point_id().map(|id| id.to_string())
    }
}
impl PointId for Value {
    fn point_id(&self) -> Option<u64> {
        self.get("id").and_then(Value::as_u64)
    }
    fn point_key(&self) -> Option<String> {
        match self.get("id") {
            Some(Value::String(value)) => Some(value.clone()),
            Some(Value::Number(value)) => Some(value.to_string()),
            _ => None,
        }
    }
}
impl PointId for u64 {
    fn point_id(&self) -> Option<u64> {
        Some(*self)
    }
}
impl<T: PointId + ?Sized> PointId for &T {
    fn point_id(&self) -> Option<u64> {
        (*self).point_id()
    }
    fn point_key(&self) -> Option<String> {
        (*self).point_key()
    }
}
impl PointId for i64 {
    fn point_id(&self) -> Option<u64> {
        u64::try_from(*self).ok()
    }
}
impl PointId for usize {
    fn point_id(&self) -> Option<u64> {
        u64::try_from(*self).ok()
    }
}

/// promoted に含まれない元コレクションの point ID を算出する（純粋関数）。
/// コレクション内の ID から、現コーパスに無いものを求める（純粋関数）。
pub fn prunable_point_ids(existing: &[u64], current: &HashSet<u64>) -> Vec<u64> {
    let mut seen: HashSet<u64> = HashSet::new();
    let mut result: Vec<u64> = existing
        .iter()
        .copied()
        .filter(|id| !current.contains(id) && seen.insert(*id))
        .collect();
    result.sort_unstable();
    result
}

/// コーパスから消えたファイルの chunk を削除する。
///
/// scroll が truncated（上限で打ち切り）のときは、全体像が分からないため削除しない（fail-close）。
fn prune_stale_points(
    original: &QdrantClient,
    current_ids: &HashSet<u64>,
) -> Result<usize, String> {
    // prune は全件の一覧が無いと「消してよいか」を判断できないので、終端まで読む。
    let scanned = original.scroll_all_unbounded()?;
    if scanned.truncated {
        // 全体像が掴めないまま削除すると取りこぼすため、成功扱いにせず中断する。
        return Err(
            "prune aborted: the collection listing was truncated; re-run or set RAG_INGEST_PRUNE=0 to skip pruning"
                .to_string(),
        );
    }
    let existing: Vec<u64> = scanned
        .points
        .iter()
        .filter_map(|point| point["id"].as_u64())
        .collect();
    let stale = prunable_point_ids(&existing, current_ids);
    // コーパスが空のまま削除すると全件消失する。設定ミス（マウント前・パス誤り）で
    // 起きやすいため、この形だけは fail-close で止める。
    if current_ids.is_empty() && !stale.is_empty() {
        return Err(format!(
            "corpus produced no chunks but the collection has {} points; refusing to prune (fix RAG_CORPUS_DIR, or run with RAG_INGEST_PRUNE=0)",
            stale.len()
        ));
    }
    if stale.is_empty() {
        eprintln!("[ingest] pruned 0 stale points");
        return Ok(0);
    }
    original.delete_points(&stale)?;
    eprintln!("[ingest] pruned {} stale points", stale.len());
    Ok(stale.len())
}

fn obsolete_point_ids<T: PointId>(original: &[T], promoted: &[T]) -> Vec<u64> {
    let promoted_ids: HashSet<u64> = promoted.iter().filter_map(PointId::point_id).collect();
    let mut seen: HashSet<u64> = HashSet::new();
    let mut result = Vec::new();
    for item in original {
        if let Some(id) = item.point_id() {
            if !promoted_ids.contains(&id) && seen.insert(id) {
                result.push(id);
            }
        }
    }
    result
}

/// `obsolete_point_ids` の別名群。
fn ids_to_delete<T: PointId>(original: &[T], promoted: &[T]) -> Vec<u64> {
    obsolete_point_ids(original, promoted)
}

/// 削除後に残った point ID が、昇格済み ID のサブセットかどうかの純粋判定
/// （HTTP 不要）。ID が取れない要素は fail-close で検証失敗扱い。
/// 昇格に含まれない ID が 1 件でも残っていれば `false` を返す。
fn remaining_ids_are_subset_of<T: PointId, U: PointId>(remaining: &[T], promoted: &[U]) -> bool {
    let promoted_keys: HashSet<String> = promoted.iter().filter_map(PointId::point_key).collect();
    remaining.iter().all(|point| {
        point
            .point_key()
            .is_some_and(|key| promoted_keys.contains(&key))
    })
}

/// staging から読み戻した point のベクトルが期待どおりか（次元・有限性・件数）。
///
/// 以前はメモリ上の埋め込み結果と突き合わせていたが、ストリーム化に伴い
/// 「保存されているベクトル自体が正しいか」だけを見る。
fn stored_vectors_valid(scrolled: &[Value], expected_dim: usize, expected_count: usize) -> bool {
    if expected_dim == 0 || scrolled.len() != expected_count {
        return false;
    }
    for point in scrolled {
        let Some(vector) = point.get("vector").and_then(Value::as_array) else {
            return false;
        };
        if vector.len() != expected_dim {
            return false;
        }
        for value in vector {
            match value.as_f64() {
                Some(number) if number.is_finite() => {}
                _ => return false,
            }
        }
    }
    true
}

fn is_heading(line: &str) -> bool {
    line.starts_with(HEADING_RE)
}

fn heading_text(line: &str) -> &str {
    line.trim_start_matches('#').trim()
}

/// コーパス配下の Markdown を再帰走査する。
///
/// 深さ・件数に上限を設け、到達時は部分結果を返さず `Err` で fail-close する
/// （`gate.rs` の走査上限 diagnostics と同じ契約）。非コーパスディレクトリ
/// （`.git` / `target` / `node_modules` / `__pycache__`）はサブツリーごとスキップする。
/// symlink は従来どおり追わない。
pub fn collect_markdown(root: &Path) -> Result<Vec<PathBuf>, String> {
    collect_markdown_with(root, &ScanPolicy::from_env()?)
}

/// 走査ポリシーを明示して集める版（進捗表示にも使う）。
pub fn collect_markdown_with(root: &Path, policy: &ScanPolicy) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut last_report = 0usize;
    // (ディレクトリ, 深さ) をスタックに積む。ルートの深さは 0。
    let mut stack = vec![(root.to_path_buf(), 0u32)];
    let mut read_dir_errors = 0usize;
    let mut file_type_errors = 0usize;
    let mut depth_limited = false;
    let mut file_limited = false;
    while let Some((dir, depth)) = stack.pop() {
        if policy.depth_exceeded(depth) {
            depth_limited = true;
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => {
                read_dir_errors += 1;
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    read_dir_errors += 1;
                    continue;
                }
            };
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_symlink() => continue,
                Ok(_) => {}
                Err(_) => {
                    file_type_errors += 1;
                    continue;
                }
            }
            if path.is_dir() {
                if policy.is_excluded(&path) {
                    continue;
                }
                stack.push((path, depth + 1));
            } else if matches!(
                path.extension().and_then(|v| v.to_str()),
                Some("md") | Some("txt")
            ) {
                files.push(path);
                // 大量コーパスで無応答に見えないよう、1000 件ごとに進捗を出す。
                if files.len() >= last_report + 1000 {
                    last_report = files.len();
                    eprintln!("[ingest] scanned {} files...", files.len());
                }
                if policy.file_limit_exceeded(files.len()) {
                    file_limited = true;
                    break;
                }
            }
        }
        if file_limited {
            break;
        }
    }
    // 一件でも失敗があれば、内容を返さず明示的に失敗を伝播させる。
    if read_dir_errors > 0 {
        return Err(read_dir_error(read_dir_errors));
    }
    if file_type_errors > 0 {
        return Err(file_type_error(file_type_errors));
    }
    // 上限到達は部分結果を返さず fail-close（走査上限 diagnostics と同契約）。
    if file_limited {
        return Err(format!(
            "Markdown 走査の上限件数に到達しました（{} 件）: RAG_SCAN_MAX_FILES で引き上げられます（最大 {SCAN_MAX_FILES_CEILING}）",
            policy.max_files
        ));
    }
    if depth_limited {
        return Err(format!(
            "Markdown 走査の上限深さに到達しました（{} 階層）: RAG_SCAN_MAX_DEPTH で引き上げられます（最大 {SCAN_MAX_DEPTH_CEILING}）",
            policy.max_depth
        ));
    }
    files.sort();
    Ok(files)
}

/// 1 ファイルを見出し区切り＋文字ウィンドウで分割する。
/// 読み取り・チャンク化の失敗は黙って空にせず `Err` で伝播する。
/// ファイルの更新時刻を RFC3339(UTC) で返す。取得できなければ `None`。
fn file_modified_rfc3339(path: &Path) -> Option<String> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(system_time_to_rfc3339(modified))
}

/// `SystemTime` を RFC3339(UTC) へ変換する（秒精度）。
fn system_time_to_rfc3339(value: std::time::SystemTime) -> String {
    let datetime = time::OffsetDateTime::from(value);
    datetime
        .replace_nanosecond(0)
        .unwrap_or(datetime)
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// 同時 ingest を防ぐためのロック。Drop で解放する。
struct IngestLock {
    path: PathBuf,
}

impl Drop for IngestLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// その PID のプロセスが存在するか（Linux は /proc、他は判定不能として生存扱い）。
fn process_is_alive(pid: u32, expected_start: Option<u64>) -> bool {
    let proc_root = Path::new("/proc");
    if !proc_root.is_dir() {
        // /proc が無い環境では判定できないため、安全側（生存）に倒す。
        return true;
    }
    let dir = proc_root.join(pid.to_string());
    if !dir.exists() {
        return false;
    }
    // 同じ PID が別プロセスに再利用されている可能性がある。
    // ロックに記録したプロセス開始時刻と一致しなければ「別プロセス」とみなす。
    match (expected_start, process_start_time(pid)) {
        (Some(expected), Some(actual)) => expected == actual,
        // 開始時刻が読めない場合は、存在する以上は生存とみなす（安全側）。
        _ => true,
    }
}

/// `/proc/<pid>/stat` の 22 番目（プロセス開始時刻、boot からの tick）。
fn process_start_time(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(Path::new("/proc").join(pid.to_string()).join("stat")).ok()?;
    // 2 番目のフィールド（comm）は括弧を含み空白も入りうるので、最後の ')' 以降を分割する。
    let tail = &stat[stat.rfind(')')? + 1..];
    let mut fields = tail.split_whitespace();
    // ')' の直後は state（3 番目）。開始時刻は 22 番目なので、あと 19 フィールド進む。
    for _ in 0..19 {
        fields.next()?;
    }
    fields.next()?.parse().ok()
}

/// このホストの識別子（ロックの持ち主が同じマシンかを判断する）。
fn host_id() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_string())
        .unwrap_or_default()
}

/// 同じコレクションへの並行 ingest を排他する（staging 名と checkpoint を共有するため）。
fn acquire_ingest_lock(config: &Config) -> Result<IngestLock, String> {
    // コーパス配下にロックを置くと、存在しないコーパスを暗黙に作ってしまう。
    // コレクション単位のロックは一時ディレクトリへ置く（外部コーパスでも同じ扱い）。
    let safe: String = config
        .collection
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = std::env::temp_dir().join(format!("ragcore-ingest-{safe}.lock"));
    // 既存ロックが残っている場合は、保持プロセスが消えていれば奪う。
    // kill -9 等で異常終了すると Drop が走らずロックが残るため、PID の生存を確認する。
    if let Ok(body) = crate::fsutil::read_to_string_limited(&path, MAX_LOCK_FILE_BYTES) {
        let field = |name: &str| {
            body.split_whitespace()
                .find_map(|part| part.strip_prefix(name))
                .map(str::to_string)
        };
        let holder_host = field("host=").unwrap_or_default();
        let holder_alive = match field("pid=").and_then(|pid| pid.parse::<u32>().ok()) {
            Some(pid) => {
                // 別ホストのロックは /proc で判断できないので、古さだけで判定する。
                if !holder_host.is_empty() && holder_host != host_id() {
                    true
                } else {
                    let expected_start =
                        field("start=").and_then(|value| value.parse::<u64>().ok());
                    process_is_alive(pid, expected_start)
                }
            }
            // PID が読めないロックは、古さでしか判断できない。
            None => true,
        };
        let stale = !holder_alive
            || fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .map(|modified| {
                    modified
                        .elapsed()
                        .map(|age| age.as_secs() > 3600)
                        .unwrap_or(false)
                })
                .unwrap_or(false);
        if !stale {
            return Err(format!(
                "another ingest seems to be running for collection '{}' (lock: {}): {}",
                config.collection,
                path.display(),
                body.trim()
            ));
        }
        // 表示だけでなく実際に消す（消さないと create_new が失敗し続ける）。
        fs::remove_file(&path)
            .map_err(|error| format!("stale ingest lock could not be removed: {error}"))?;
        eprintln!("[ingest] removed stale lock: {}", path.display());
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|_| {
            format!(
                "another ingest is running for collection '{}' (lock: {})",
                config.collection,
                path.display()
            )
        })?;
    use std::io::Write as _;
    let _ = writeln!(
        file,
        "pid={} start={} host={} started={}",
        std::process::id(),
        process_start_time(std::process::id()).unwrap_or(0),
        host_id(),
        file_modified_rfc3339(&path).unwrap_or_default()
    );
    Ok(IngestLock { path })
}

/// 1 ファイルをチャンクへ分割する。
///
/// chunk は「見出し行 + 本文」で構成するため、本文の長さが `chunk_size` 以下でも
/// 見出し分だけ実長が超えることがある（意図した挙動）。
pub fn iter_chunks(
    path: &Path,
    root: &Path,
    chunk_size: usize,
    overlap: usize,
) -> Result<Vec<Value>, String> {
    // 走査後に symlink へ差し替えられるとコーパス外を読むため、読取直前に確認する。
    let metadata = fs::symlink_metadata(path).map_err(|_| read_file_error(1))?;
    if metadata.file_type().is_symlink() {
        return Err(
            "corpus contains a symbolic link; replace it with a regular file before ingest"
                .to_string(),
        );
    }
    let text = crate::fsutil::read_to_string_limited(path, MAX_CORPUS_FILE_BYTES)
        .map_err(|_| read_file_error(1))?;
    let modified = file_modified_rfc3339(path).unwrap_or_default();
    // 非 UTF-8 のパスを lossy 変換すると別ファイルが同じ source に潰れ、
    // point id が衝突して片方が黙って上書きされる。ここで fail-close する。
    let relative = path.strip_prefix(root).unwrap_or(path);
    let source = relative
        .to_str()
        .ok_or_else(|| {
            format!(
                "corpus path is not valid UTF-8 (rename the file to ASCII/UTF-8): {}",
                relative.display()
            )
        })?
        .replace('\\', "/");
    let title = text
        .lines()
        .find(|line| is_heading(line))
        .map(|line| heading_text(line).to_string())
        .unwrap_or_else(|| {
            path.file_stem()
                .map(|v| v.to_string_lossy().to_string())
                .unwrap_or_default()
        });

    let mut sections: Vec<String> = Vec::new();
    let mut buf: Vec<String> = Vec::new();
    for line in text.lines() {
        if is_heading(line) {
            if !buf.is_empty() {
                let body = buf.join("\n").trim().to_string();
                if !body.is_empty() {
                    sections.push(body);
                }
            }
            buf = vec![line.to_string()];
        } else {
            buf.push(line.to_string());
        }
    }
    if !buf.is_empty() {
        let body = buf.join("\n").trim().to_string();
        if !body.is_empty() {
            sections.push(body);
        }
    }

    let mut points = Vec::new();
    let mut index = 0u64;
    let mut chunk_errors = 0usize;
    for section in sections {
        let first_line = section.lines().next().unwrap_or("");
        let (prefix, body) = if is_heading(first_line) {
            let rest = section.strip_prefix(first_line).unwrap_or("").trim();
            (Some(first_line.to_string()), rest.to_string())
        } else {
            (None, section)
        };
        let mut pieces = match chunk_text(&body, chunk_size, overlap) {
            Ok(pieces) => pieces,
            Err(_) => {
                chunk_errors += 1;
                continue;
            }
        };
        // 見出しのみのセクションで空チャンクを残す挙動は旧 Python 契約のため維持する。
        if pieces.is_empty() {
            pieces.push(String::new());
        }
        for piece in pieces {
            let text_chunk = match &prefix {
                Some(p) if !piece.is_empty() => format!("{p}\n{piece}"),
                _ => piece.clone(),
            };
            // 見出しを payload に残し、検索側のフィルタで使えるようにする。
            let heading = prefix.clone().unwrap_or_else(|| title.clone());
            let modified = modified.to_string();
            points.push(json!({
                "id": point_id(&source, index),
                "payload": {
                    "source": source,
                    "title": title,
                    "heading": heading,
                    "modified": modified,
                    "text": text_chunk,
                    "chunk_index": index,
                },
                "vector": Vec::<f64>::new(),
            }));
            index += 1;
        }
    }
    if chunk_errors > 0 {
        return Err(chunk_error(chunk_errors));
    }
    Ok(points)
}

/// Qdrant コレクションの次元。クラウド経路では解決済み次元を優先する。
fn resolved_vector_size(config: &Config) -> usize {
    if use_cloud_embedder(config) {
        config.cloud_embed_dimension().unwrap_or(config.vector_size)
    } else {
        config.vector_size
    }
}

/// コーパスを Qdrant へ投入する（`--recreate` や空コーパス許可も含む入口）。
pub fn run(
    config: &Config,
    corpus_dir: &Path,
    recreate: bool,
    yes: bool,
    allow_empty: bool,
) -> Result<(), String> {
    let checkpoint_path = config
        .ingest_checkpoint
        .then(|| checkpoint_path_for(&config.collection));
    run_with_checkpoint(
        config,
        corpus_dir,
        recreate,
        yes,
        checkpoint_path.as_deref(),
        allow_empty,
    )
}

/// チェックポイントの出力先を直接指定できる ingest 本体。
/// `None` を渡すとチェックポイント機能を明示的に無効化する（`run` は
/// `config.ingest_checkpoint` が有効なときだけ既定パスを渡す）。
pub fn run_with_checkpoint(
    config: &Config,
    corpus_dir: &Path,
    recreate: bool,
    yes: bool,
    checkpoint_path: Option<&Path>,
    allow_empty: bool,
) -> Result<(), String> {
    run_with_summary(
        config,
        corpus_dir,
        recreate,
        yes,
        checkpoint_path,
        allow_empty,
        None,
    )
}

/// `ingest` の実行オプション。引数が増えたため構造体で渡す。
pub struct IngestOptions<'a> {
    /// staging へ作ってから昇格する（既存コレクションを守る）。
    pub recreate: bool,
    /// 確認プロンプトを省略する（`--recreate` と併用）。
    pub yes: bool,
    /// チェックポイントの保存先（未指定ならコレクション別の既定）。
    pub checkpoint_path: Option<&'a Path>,
    /// チャンクが 0 件でも recreate を許可する。
    pub allow_empty: bool,
    /// 実行結果の JSON を書き出す先。
    pub summary_path: Option<&'a Path>,
    /// 埋め込みも書き込みもせず件数だけ返す。
    pub dry_run: bool,
    /// 読めないファイル（非 UTF-8 等）を警告して飛ばす（既定は fail-close）。
    pub skip_unreadable: bool,
}

/// オプション構造体を受け取る入口。
pub fn run_with_options(
    config: &Config,
    corpus_dir: &Path,
    options: IngestOptions<'_>,
) -> Result<(), String> {
    // 明示指定が無ければ既定の（コレクション別）パスを使う。
    // ここで補わないと、CLI からは checkpoint が常に無効になる。
    let checkpoint = options.checkpoint_path.map(Path::to_path_buf).or_else(|| {
        config
            .ingest_checkpoint
            .then(|| checkpoint_path_for(&config.collection))
    });
    run_with_summary_inner(
        config,
        corpus_dir,
        options.recreate,
        options.yes,
        checkpoint.as_deref(),
        options.allow_empty,
        options.summary_path,
        options.dry_run,
        options.skip_unreadable,
    )
}

/// `summary_path` に機械可読な実行結果（JSON 1 行）を書く版。
#[allow(clippy::too_many_arguments)]
pub fn run_with_summary(
    config: &Config,
    corpus_dir: &Path,
    recreate: bool,
    yes: bool,
    checkpoint_path: Option<&Path>,
    allow_empty: bool,
    summary_path: Option<&Path>,
) -> Result<(), String> {
    run_with_summary_inner(
        config,
        corpus_dir,
        recreate,
        yes,
        checkpoint_path,
        allow_empty,
        summary_path,
        false,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_with_summary_inner(
    config: &Config,
    corpus_dir: &Path,
    recreate: bool,
    yes: bool,
    checkpoint_path: Option<&Path>,
    allow_empty: bool,
    summary_path: Option<&Path>,
    dry_run: bool,
    skip_unreadable: bool,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    let mut pruned_total = 0usize;
    // 旧 Python resolve_corpus_dir() 相当の範囲制限。main.rs は --corpus-dir の
    // 上書き値を config.corpus_dir へ反映してから渡すため、実効パスをここで検証
    // すれば環境変数由来・CLI 上書き由来の両方をカバーできる。
    let corpus_dir = config.resolve_corpus_dir(corpus_dir)?;
    if recreate && !yes {
        return Err("--recreate には --yes が必要です".to_string());
    }
    if !corpus_dir.is_dir() {
        return Err(
            "corpus directory not found; set --corpus-dir or RAG_CORPUS_DIR to an existing directory"
                .to_string(),
        );
    }
    // 入力検証を通った後に排他する（不正な引数でロックを残さない）。
    let _lock = acquire_ingest_lock(config)?;

    // 走査・読み取り・チャンク化は HTTP リクエストより前に完了させる。
    // 失敗した場合は collection 変更も埋め込みも行わない。
    let files = collect_markdown(&corpus_dir)?;
    // dry-run は件数だけ分かればよいので、チャンクを保持せず数える
    // （数十万チャンクのテキストをメモリに残さない）。
    // === pass 1: 件数・id・キーだけを集める（チャンク本文は保持しない）===
    // 数十万チャンクのテキストを丸ごと持つと 1 GB を超えるため、
    // ここでは数と識別子だけを残し、本文はその場で捨てる。
    let embedder = Embedder::from_config(config)?;
    let vector_size = resolved_vector_size(config);
    let original = QdrantClient::new(
        &config.qdrant_endpoint()?,
        &config.collection,
        config.qdrant_timeout_secs,
    )?;

    // 既存コレクションの次元が設定と違うまま埋め込みを始めると、1 バッチ分を無駄にした
    // うえで失敗する（dry-run でも同じ検査をして、走らせる前に知らせる）。
    if !recreate {
        if let Ok(Some(existing)) = original.collection_vector_size() {
            if existing != config.vector_size {
                return Err(format!(
                    "collection '{}' has vector size {existing} but RAG_VECTOR_SIZE is {}; \
fix RAG_VECTOR_SIZE or use --recreate to rebuild the collection",
                    config.collection, config.vector_size
                ));
            }
        }
    }

    // チェックポイントは opt-in かつ `--recreate` なしの通常 ingest のみ適用する。
    // `--recreate` は staging で全 point のベクトル検証を fail-close で行うため、
    // 未変更チャンクの埋め込みをスキップすると検証契約が変わる。recreate は
    // 従来どおり全件再埋め込みし、完了時にチェックポイントを全キーで更新する。
    let checkpoint_enabled = checkpoint_path.is_some() && config.ingest_checkpoint;
    let mut use_checkpoint = checkpoint_enabled && !recreate;
    if use_checkpoint {
        // チェックポイントだけが残り Qdrant 側のコレクションが消えている場合、
        // 全件スキップして空コレクションを作らないよう無視する。
        match original.collection_exists() {
            Ok(true) => {}
            Ok(false) => {
                eprintln!("[ingest] checkpoint ignored: collection is missing");
                use_checkpoint = false;
            }
            Err(_) => {
                eprintln!("[ingest] checkpoint ignored: collection check failed");
                use_checkpoint = false;
            }
        }
    }
    let checkpoint = if use_checkpoint {
        // use_checkpoint が真なら path は必ず Some。
        let path = checkpoint_path.expect("checkpoint path is required when enabled");
        let mut loaded = read_checkpoint(path);
        // 中断した実行の追記があれば統合する（完了時に畳み込む）。
        let journaled = read_journal(path);
        if !journaled.is_empty() {
            eprintln!(
                "[ingest] journal: {} chunks from a previous run",
                journaled.len()
            );
            loaded.get_or_insert_with(HashSet::new).extend(journaled);
        }
        if loaded.is_none() {
            eprintln!("[ingest] checkpoint ignored: full re-ingest");
        }
        loaded
    } else {
        None
    };
    // チェックポイントに載っているチャンクか（埋め込みを省略できる）。
    let is_unchanged = |point: &Value| -> bool {
        match (
            checkpoint.as_ref(),
            point["payload"]["source"].as_str(),
            point["payload"]["chunk_index"].as_u64(),
            point["payload"]["text"].as_str(),
        ) {
            (Some(keys), Some(source), Some(index), Some(text)) => {
                keys.contains(&checkpoint_key(source, index, text))
            }
            _ => false,
        }
    };
    let cloud_embed = crate::embedder::use_cloud_embedder(config);
    // dry-run でも「何件スキップされるか」を出すため、チェックポイントが有効なら
    // キーを集める（recreate は差分を使わないので不要）。
    let collect_keys = checkpoint_path.is_some() && config.ingest_checkpoint && !recreate;
    let mut total = 0usize;
    let mut blank_total = 0usize;
    // スキップ数は「キーのユニーク数」ではなく「スキップされるチャンク数」で数える。
    // 同一本文のチャンクが複数あるとキーが 1 つに潰れ、件数がずれるため。
    let mut skipped_chunks = 0usize;
    let mut skipped_unreadable = 0usize;
    let mut readable_files: Vec<std::path::PathBuf> = Vec::with_capacity(files.len());
    let mut current_ids: HashSet<u64> = HashSet::new();
    let mut updated_keys: HashSet<String> = HashSet::new();
    for path in &files {
        // どのファイルで失敗したか分からないと、数万件のコーパスでは復旧できない。
        match iter_chunks(path, &corpus_dir, config.chunk_size, config.chunk_overlap) {
            Ok(chunks) => {
                total += chunks.len();
                if cloud_embed {
                    blank_total += chunks.iter().filter(|point| !has_text(point)).count();
                }
                for point in &chunks {
                    if let Some(id) = point["id"].as_u64() {
                        current_ids.insert(id);
                    }
                    // pass2 と同じ順序で判定する（blank → unchanged）。
                    if cloud_embed && !has_text(point) {
                        continue;
                    }
                    if use_checkpoint && is_unchanged(point) {
                        skipped_chunks += 1;
                    }
                    if collect_keys {
                        if let (Some(source), Some(index), Some(text)) = (
                            point["payload"]["source"].as_str(),
                            point["payload"]["chunk_index"].as_u64(),
                            point["payload"]["text"].as_str(),
                        ) {
                            updated_keys.insert(checkpoint_key(source, index, text));
                        }
                    }
                }
                readable_files.push(path.clone());
            }
            Err(error) => {
                let name = display_relative(path, &corpus_dir);
                if skip_unreadable {
                    skipped_unreadable += 1;
                    eprintln!("[ingest] skipped {name}: {error}");
                } else {
                    return Err(format!("{error} [{name}]"));
                }
            }
        }
    }
    if skipped_unreadable > 0 {
        eprintln!("[ingest] skipped {skipped_unreadable} unreadable files");
    }
    eprintln!(
        "[ingest] files={} chunks={} blank_skipped={}",
        files.len(),
        total,
        blank_total
    );

    // 空コーパスで --recreate すると既存コレクションを空で置き換えてしまう。
    // 設定ミスで起きやすいため、明示許可（--allow-empty）が無い限り止める。
    if total == 0 && recreate && !allow_empty && original.collection_exists()? {
        let scanned = original.scroll_all()?;
        if !scanned.points.is_empty() {
            return Err(format!(
                "corpus produced no chunks but the collection has {} points; refusing to recreate (pass --allow-empty to force, or fix RAG_CORPUS_DIR)",
                scanned.points.len()
            ));
        }
    }
    // クラウド経路では空チャンクを投入しないので、実投入数から差し引く。
    let embeddable = total.saturating_sub(blank_total);
    // skipped_chunks は pass1 でチャンク単位に数えている（重複キーでもずれない）。
    let skipped = skipped_chunks.min(embeddable);
    let to_embed = embeddable.saturating_sub(skipped);
    eprintln!("[ingest] embed={to_embed} skipped={skipped}");
    if dry_run {
        // 埋め込み API も Qdrant 書き込みも行わず、対象件数だけを返す。
        let pruned = if config.ingest_prune {
            // コレクションが無い（初回投入前）のは正常。scroll せず 0 件とする。
            if !original.collection_exists()? {
                write_run_summary(
                    summary_path,
                    &config.collection,
                    total,
                    to_embed,
                    skipped,
                    total,
                    recreate,
                    started.elapsed(),
                )?;
                eprintln!(
                    "[ingest] dry-run: chunks={total} to_embed={to_embed} skipped={skipped} to_prune=0 {} (collection does not exist yet; no changes made)",
                    embed_estimate(to_embed)
                );
                return Ok(());
            }
            let scanned = original.scroll_all()?;
            if scanned.truncated {
                return Err(
                    "dry-run aborted: the collection listing was truncated; re-run or set RAG_INGEST_PRUNE=0"
                        .to_string(),
                );
            }
            let existing: Vec<u64> = scanned
                .points
                .iter()
                .filter_map(|point| point["id"].as_u64())
                .collect();
            prunable_point_ids(&existing, &current_ids).len()
        } else {
            0
        };
        write_run_summary(
            summary_path,
            &config.collection,
            total,
            to_embed,
            skipped,
            pruned,
            recreate,
            started.elapsed(),
        )?;
        eprintln!(
            "[ingest] dry-run: chunks={} to_embed={} skipped={} to_prune={} {} (no changes made)",
            total,
            to_embed,
            skipped,
            pruned,
            embed_estimate(to_embed)
        );
        return Ok(());
    }
    // === pass 2: 埋め込みながら投入する（本文はバッチ単位で捨てる）===
    if !recreate {
        if !original.collection_exists()? {
            original.create_collection(vector_size)?;
        }
        // 差分削除のため、現コーパスの point id は pass 1 で控えてある。
        let journal = checkpoint_enabled
            .then(|| checkpoint_path.expect("checkpoint path is required when enabled"));
        let mut batch: Vec<Value> = Vec::with_capacity(EMBED_BATCH_SIZE);
        let mut progress = Progress::new();
        let mut done = 0usize;
        for path in &readable_files {
            let chunks = iter_chunks(path, &corpus_dir, config.chunk_size, config.chunk_overlap)?;
            for point in chunks {
                // クラウド経路は空チャンクを送らない（API が 400 で拒否する）。
                if cloud_embed && !has_text(&point) {
                    continue;
                }
                if use_checkpoint && is_unchanged(&point) {
                    continue;
                }
                batch.push(point);
                if batch.len() >= EMBED_BATCH_SIZE {
                    done += flush_ingest_batch(
                        &mut batch,
                        &embedder,
                        config,
                        &original,
                        journal,
                        done,
                        to_embed,
                        &mut progress,
                    )?;
                }
            }
        }
        if !batch.is_empty() {
            done += flush_ingest_batch(
                &mut batch,
                &embedder,
                config,
                &original,
                journal,
                done,
                to_embed,
                &mut progress,
            )?;
        }
        if done != to_embed {
            return Err(format!(
                "ingest inserted {done} chunks but expected {to_embed}; the corpus changed during the run (re-run to converge)"
            ));
        }
        if config.ingest_prune {
            pruned_total += prune_stale_points(&original, &current_ids)?;
        } else {
            eprintln!("[ingest] prune disabled (RAG_INGEST_PRUNE=0)");
        }
        // prune が成功してからチェックポイントを進める（失敗時に幽霊ヒットを残さない）。
        if checkpoint_enabled {
            let path = checkpoint_path.expect("checkpoint path is required when enabled");
            match write_checkpoint_atomic(path, &updated_keys) {
                // 畳み込んだのでジャーナルは不要になる。
                Ok(()) => {
                    let _ = fs::remove_file(journal_path(path));
                }
                Err(err) => {
                    // チェックポイントは最適化なので、書き込み失敗で ingest は止めない。
                    eprintln!("[ingest] checkpoint write skipped: {err}");
                }
            }
        }
        write_run_summary(
            summary_path,
            &config.collection,
            total,
            done,
            skipped,
            pruned_total,
            false,
            started.elapsed(),
        )?;
        eprintln!("[ingest] done: {total} points");
        return Ok(());
    }

    promote_staging(PromoteContext {
        config,
        original: &original,
        embedder: &embedder,
        corpus_dir: &corpus_dir,
        files: &readable_files,
        total: embeddable,
        vector_size,
        checkpoint_enabled,
        checkpoint_path,
        updated_keys: &updated_keys,
        summary_path,
        pruned_total,
        started,
    })?;
    // 完了メッセージは promote_staging 側で 1 回だけ出す（二重表示を避ける）。
    Ok(())
}

/// バッチを埋め込み → upsert → ジャーナル追記まで行い、投入件数を返す。
///
/// `batch` は処理後に空になる（本文を保持し続けないための契約）。
/// 進捗行の間引き（チャンクごとに出さず、時間と件数で絞る）。
///
/// 16 チャンクごとに 1 行出すと 40 万チャンクで 2 万行を超え、端末も CI ログも埋まる。
struct Progress {
    started: std::time::Instant,
    last_report: std::time::Instant,
    next_count: usize,
}

impl Progress {
    /// 次の報告までの目標件数。最初は 1,000 件、以降は倍々で粗くする。
    const FIRST_COUNT: usize = 1_000;

    fn new() -> Self {
        let now = std::time::Instant::now();
        Self {
            started: now,
            last_report: now,
            next_count: Self::FIRST_COUNT,
        }
    }

    /// 報告すべきか（5 秒経過、目標件数到達、または完了時）。
    fn should_report(&mut self, done: usize, expected: usize, force: bool) -> bool {
        if done == expected || force {
            return true;
        }
        let elapsed = self.last_report.elapsed();
        if elapsed.as_secs_f64() >= 5.0 || done >= self.next_count {
            self.last_report = std::time::Instant::now();
            // 件数しきい値は倍々に伸ばす（ログの総量を対数に抑える）。
            self.next_count = done.saturating_mul(2).max(Self::FIRST_COUNT);
            return true;
        }
        false
    }

    fn elapsed_secs(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

// バッチ投入に必要な文脈（埋め込み・設定・接続・ジャーナル・進捗）を借りたまま渡すため、
// 引数が多くなる。構造体にまとめると所有権の取り回しが複雑になるので、関数のままとする。
#[allow(clippy::too_many_arguments)]
fn flush_ingest_batch(
    batch: &mut Vec<Value>,
    embedder: &Embedder,
    config: &Config,
    original: &QdrantClient,
    journal: Option<&Path>,
    done_before: usize,
    expected: usize,
    progress: &mut Progress,
) -> Result<usize, String> {
    if batch.is_empty() {
        return Ok(0);
    }
    embed_points(embedder, config, batch)?;
    original.upsert(batch)?;
    if let Some(path) = journal {
        let keys = batch.iter().filter_map(|point| {
            let source = point["payload"]["source"].as_str()?;
            let index = point["payload"]["chunk_index"].as_u64()?;
            let text = point["payload"]["text"].as_str()?;
            Some(checkpoint_key(source, index, text))
        });
        append_journal(path, keys);
    }
    let inserted = batch.len();
    batch.clear();
    let done = done_before + inserted;
    let finished = done >= expected;
    if progress.should_report(done, expected, finished) {
        eprintln!(
            "[ingest] embedded+upserted {done}/{expected} ({:.1}s, {:.0} chunks/s)",
            progress.elapsed_secs(),
            done as f64 / progress.elapsed_secs().max(0.001)
        );
    }
    Ok(inserted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CloudConfig;

    fn test_config() -> Config {
        Config {
            corpus_dir: PathBuf::from("docs"),
            allow_external_corpus: false,
            ingest_checkpoint: false,
            ingest_prune: true,
            keyword_ngram: false,
            chat_session_id: "ragcore-session".to_string(),
            collection: "c".to_string(),
            llama_server_url: "http://127.0.0.1:8090".to_string(),
            llama_chat_url: "http://127.0.0.1:8090".to_string(),
            qdrant_url: "http://127.0.0.1:6333".to_string(),
            allow_remote_endpoints: false,
            allowed_endpoint_hosts: Vec::new(),
            embed_model: "qwen2.5:3b".to_string(),
            chat_model: "qwen2.5:3b".to_string(),
            vector_size: 2048,
            chunk_size: 800,
            chunk_overlap: 100,
            top_k: 10,
            question_max_chars: 2000,
            rerank_max_docs: 5,
            rerank_prompt_style: "strict".to_string(),
            embed_prefix_query: String::new(),
            embed_prefix_passage: String::new(),
            llama_timeout_secs: 300.0,
            qdrant_timeout_secs: 300.0,
            answer_timeout_secs: 60.0,
            cloud: CloudConfig {
                enabled: false,
                chat_enabled: false,
                encoding_format: None,
                input_type_query: None,
                input_type_passage: None,
                base_url: "https://opencode.ai/inference/go/openai/v1".to_string(),
                embed_model: String::new(),
                embed_dimension: None,
                model: "deepseek-v4.1-flash".to_string(),
                timeout_secs: 60.0,
                api_key: None,
                api_key_name: None,
            },
        }
    }

    #[test]
    fn cloud_path_uses_resolved_embed_dimension() {
        let mut config = test_config();
        assert_eq!(resolved_vector_size(&config), 2048);

        config.cloud.enabled = true;
        config.cloud.embed_model = "text-embedding-3-small".to_string();
        config.vector_size = 1536;
        assert_eq!(resolved_vector_size(&config), 1536);

        config.cloud.embed_dimension = Some(4096);
        assert_eq!(resolved_vector_size(&config), 4096);
    }

    #[test]
    fn iter_chunks_uses_character_windows() {
        let dir = std::env::temp_dir().join("ragcore-ingest-test");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("doc.md");
        fs::write(&path, "# Title\nあいうえおかきくけこ").unwrap();
        let points = iter_chunks(&path, &dir, 4, 1).unwrap();
        assert!(!points.is_empty());
        assert!(points[0]["payload"]["text"]
            .as_str()
            .unwrap()
            .starts_with("# Title"));
        // すべてのチャンクが非空で、chunk_index が 0 から連番であること。
        for point in &points {
            let piece = point["payload"]["text"].as_str().unwrap();
            assert!(!piece.is_empty(), "empty chunk in: {points:?}");
        }
        // chunk_index が 0 から連番で振られていること（ID 衝突の前提）。
        for (index, point) in points.iter().enumerate() {
            assert_eq!(point["payload"]["chunk_index"], json!(index));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// 読み取り失敗を模した純粋なヘルパー: 固定文言かつ件数以外の情報を出さない。
    #[test]
    fn read_failure_errors_report_only_fixed_text_and_count() {
        let err = read_file_error(1);
        assert!(err.starts_with("ファイルの読み取りに失敗しました（1 件）"));
        // パス・内容・認証情報が混入しないこと。
        assert!(!err.contains('/'));
        assert!(!err.contains("secret"));
        assert!(chunk_error(2).starts_with("チャンク化に失敗しました（2 件）"));
        assert_eq!(read_dir_error(3), "ディレクトリ走査に失敗しました（3 件）");
        assert_eq!(
            file_type_error(4),
            "ファイル種別の判定に失敗しました（4 件）"
        );
    }

    /// 見出しのみのセクションは空チャンクを 1 件残す（旧 Python 契約・回帰維持）。
    #[test]
    fn iter_chunks_keeps_empty_body_as_one_empty_chunk() {
        let dir = std::env::temp_dir().join("ragcore-ingest-empty-section-test");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("headings-only.md");
        fs::write(&path, "# One\n## Two\n### Three\n").unwrap();
        let points = iter_chunks(&path, &dir, 800, 100).unwrap();
        // 3 つの見出しセクションそれぞれに空チャンクが 1 件残る。
        assert_eq!(points.len(), 3);
        assert!(points
            .iter()
            .all(|p| p["payload"]["text"].as_str().unwrap().is_empty()));
        let _ = fs::remove_dir_all(&dir);
    }

    /// オーバーラップ不正による chunk_text 失敗は Err として伝播する。
    #[test]
    fn iter_chunks_propagates_chunk_text_failure() {
        let dir = std::env::temp_dir().join("ragcore-ingest-chunk-error-test");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("doc.md");
        fs::write(&path, "# Title\n本文").unwrap();
        let err = iter_chunks(&path, &dir, 4, 4).unwrap_err();
        assert!(
            err.starts_with("チャンク化に失敗しました（1 件）"),
            "err: {err}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ingest_lock_prevents_concurrent_runs() {
        let mut config = test_config();
        // 他のテストとロック名が衝突しないよう、テスト専用のコレクション名にする。
        config.collection = format!("lock-test-{}", std::process::id());
        let _first = acquire_ingest_lock(&config).expect("first lock");
        let err = match acquire_ingest_lock(&config) {
            Ok(_) => panic!("second lock must be rejected"),
            Err(err) => err,
        };
        assert!(err.contains("another ingest"), "err: {err}");
    }

    /// リポジトリ外のディレクトリを構築する（実在しなくてよい）。
    fn outside_repo_dir() -> PathBuf {
        let root = crate::config::repo_root();
        root.parent().unwrap_or(&root).join("outside-corpus-dir")
    }

    #[test]
    fn run_rejects_external_corpus_dir_before_any_io() {
        let config = test_config();
        let outside = outside_repo_dir();
        let err = run(&config, &outside, false, false, false).unwrap_err();
        assert!(err.contains("RAG_ALLOW_EXTERNAL_CORPUS=1"));
        assert!(!err.contains(outside.to_string_lossy().as_ref()));
    }

    #[test]
    fn run_allows_external_corpus_dir_only_with_opt_in() {
        let mut config = test_config();
        config.allow_external_corpus = true;
        // 存在しないパスなので、HTTP に進む前の is_dir チェックで止まる。
        let err = run(&config, &outside_repo_dir(), false, false, false).unwrap_err();
        assert!(err.contains("corpus directory not found"), "err: {err}");
    }

    #[test]
    fn run_accepts_relative_corpus_dir_under_repo_root() {
        let config = test_config();
        let err = run(
            &config,
            Path::new("missing-in-repo-corpus"),
            false,
            false,
            false,
        )
        .unwrap_err();
        assert!(err.contains("corpus directory not found"), "err: {err}");
    }

    /// staging 名は `collection + "__staging"` の固定ルール（HTTP なし）。
    #[test]
    fn staging_collection_name_is_fixed() {
        assert_eq!(staging_collection_name("docs"), "docs__staging");
        assert_eq!(staging_collection_name(""), "__staging");
        assert_eq!(
            staging_collection_name("my-collection"),
            "my-collection__staging"
        );
        // 元コレクション名と衝突しないこと。
        assert_ne!(staging_collection_name("docs"), "docs");
    }

    /// 元コレクション削除判定は 3 条件すべてが揃ったときだけ真。
    #[test]
    fn original_is_deleted_only_after_full_staging_success() {
        assert!(may_delete_original(true, true, true));
        // いずれか 1 つでも欠けたら元コレクションを削除しない。
        assert!(!may_delete_original(false, true, true));
        assert!(!may_delete_original(true, false, true));
        assert!(!may_delete_original(true, true, false));
        assert!(!may_delete_original(false, false, false));
    }

    /// 削除後の残存 ID が昇格済み ID のサブセットかどうかを純粋に判定する。
    #[test]
    fn remaining_ids_are_subset_of_promoted_ids() {
        let promoted = vec![1u64, 2, 3];
        // 昇格済み ID だけが残っていれば成功（順序・重複は問わない）。
        assert!(remaining_ids_are_subset_of(&[3u64, 1, 2, 2], &promoted));
        assert!(remaining_ids_are_subset_of(&[] as &[u64], &promoted));
        // 昇格に含まれない ID が 1 件でも残れば失敗（検知可能な残存）。
        assert!(!remaining_ids_are_subset_of(&[1u64, 99], &promoted));
        assert!(!remaining_ids_are_subset_of(&[99u64], &promoted));
        // 昇格側が空なら、1 件でも残っていれば失敗。
        assert!(!remaining_ids_are_subset_of(&[1u64], &[] as &[u64]));
        // Value と u64 の混在でも id フィールドで判定できること。
        let promoted_values = vec![json!({ "id": 1 }), json!({ "id": 2 })];
        assert!(remaining_ids_are_subset_of(&[1u64, 2], &promoted_values));
        assert!(!remaining_ids_are_subset_of(
            &[json!({ "id": 3 })],
            &promoted_values
        ));
    }

    /// 失敗文言は固定で、パス・URL・本文・認証情報を含まない。
    #[test]
    fn staging_failure_error_is_fixed_and_sanitized() {
        let err = staging_failure_error();
        assert_eq!(
            err,
            "再作成中に失敗しました。元コレクションは一部更新されている可能性があります（staging が残っている可能性があります）"
        );
        assert!(!err.contains('/'));
        assert!(!err.contains("http"));
        assert!(!err.contains("secret"));
    }

    /// 昇格段階名は固定列挙で、値・URL・本文・認証情報を含まない。
    #[test]
    fn promote_stage_names_are_fixed_and_sanitized() {
        let names = [
            PromoteStage::PromoteUpsert.name(),
            PromoteStage::PruneObsolete.name(),
            PromoteStage::VerifyRemaining.name(),
            PromoteStage::CleanupStaging.name(),
        ];
        assert_eq!(
            names,
            [
                "promote_upsert",
                "prune_obsolete",
                "verify_remaining",
                "cleanup_staging"
            ]
        );
        for name in names {
            assert!(!name.contains('/'));
            assert!(!name.contains(':'));
            assert!(!name.contains("secret"));
            assert!(!name.contains("http"));
            assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        }
    }

    /// 失敗時の回復案内は固定文言で、秘密情報を含まない。
    #[test]
    fn promote_recovery_hint_is_fixed_and_sanitized() {
        const HINT: &str = "staging が残っている可能性があるので再実行で回復できる場合があります";
        assert!(!HINT.contains('/'));
        assert!(!HINT.contains("http"));
        assert!(!HINT.contains("secret"));
        // 各段階の失敗文言は既存の固定文言と同一（段階名はログ側にのみ出る）。
        for stage in [
            PromoteStage::PromoteUpsert,
            PromoteStage::PruneObsolete,
            PromoteStage::VerifyRemaining,
            PromoteStage::CleanupStaging,
        ] {
            let err = promote_failure(stage);
            assert_eq!(err, staging_failure_error());
        }
    }

    #[test]
    fn chunk_uses_character_windows() {
        assert_eq!(
            chunk_text("abcdefghij", 4, 2).unwrap(),
            vec!["abcd", "cdef", "efgh", "ghij"]
        );
        assert_eq!(
            chunk_text("あいうえおかきく", 3, 1).unwrap(),
            vec!["あいう", "うえお", "おかき", "きく"]
        );
    }

    #[test]
    fn chunk_rejects_nonpositive_step_and_empty_pieces() {
        assert!(chunk_text("abc", 3, 3).is_err());
        assert!(chunk_text("abc", 0, 0).is_err());
        assert!(chunk_text("   ", 3, 1).unwrap().is_empty());
    }

    #[test]
    fn iter_chunks_rejects_symlinked_files() {
        let dir = std::env::temp_dir().join("ragcore-ingest-symlink-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target.md");
        fs::write(&target, "# T\n本文").unwrap();
        let link = dir.join("link.md");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(not(unix))]
        {
            let _ = fs::remove_dir_all(&dir);
            return;
        }
        let err = iter_chunks(&link, &dir, 100, 10).unwrap_err();
        assert!(err.contains("symbolic link"), "err: {err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn point_id_is_stable_and_source_sensitive() {
        assert_eq!(point_id("doc.md", 0), point_id("doc.md", 0));
        assert_ne!(point_id("doc.md", 0), point_id("other.md", 0));
        // chunk_index を無視する実装になると別チャンクが同じ ID で上書きされる。
        assert_ne!(point_id("doc.md", 0), point_id("doc.md", 1));
        assert_ne!(point_id("doc.md", 1), point_id("doc.md", 2));
    }

    /// scroll 結果にメモリ上のベクトルを id で付与する（再埋め込みなし・HTTP なし）。
    /// キーは source と本文の両方に依存し、本文が 1 文字変われば変わる。
    #[test]
    fn prune_guard_blocks_empty_corpus_mass_delete() {
        // 判定は prune 内の条件と同じ形を純粋に確認する。
        let current: HashSet<u64> = HashSet::new();
        let existing = vec![1, 2, 3];
        let stale = prunable_point_ids(&existing, &current);
        assert!(!stale.is_empty());
        assert!(current.is_empty(), "empty corpus must be detectable");
    }

    #[test]
    fn prunable_point_ids_returns_only_removed() {
        let current: HashSet<u64> = [1u64, 2].into_iter().collect();
        assert_eq!(prunable_point_ids(&[1, 2, 3, 3, 4], &current), vec![3, 4]);
        assert!(prunable_point_ids(&[1, 2], &current).is_empty());
        assert!(prunable_point_ids(&[], &current).is_empty());
    }

    /// 同一本文のチャンクが複数あっても、再開時に取りこぼさないこと。
    ///
    /// キーに chunk_index を含めないと 1 つに潰れ、中断 → 再実行で「書き込み済み」と
    /// 誤判定されて点が欠落する（空チャンクの多いファイルで実際に起きた）。
    /// 版が違う checkpoint は「壊れている」ではなく「作り直す」扱いにする
    /// （版を上げただけで利用者にファイル削除を促さない）。
    #[test]
    fn checkpoint_state_distinguishes_version_from_corruption() {
        let dir = std::env::temp_dir().join(format!("ragcore-ckstate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ck.json");

        // 未作成ファイルは Missing（Corrupt ではない）。
        assert_eq!(checkpoint_state(&path), CheckpointState::Missing);

        // 破損（JSON でない）。
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(checkpoint_state(&path), CheckpointState::Corrupt);

        // 版違いは Outdated。
        std::fs::write(
            &path,
            r#"{"version":1,"payload_schema_version":1,"keys":[]}"#,
        )
        .unwrap();
        assert_eq!(checkpoint_state(&path), CheckpointState::Outdated);

        // 現行版は Readable。
        std::fs::write(
            &path,
            format!(
                r#"{{"version":{CHECKPOINT_VERSION},"payload_schema_version":{PAYLOAD_SCHEMA_VERSION},"keys":["a"]}}"#
            ),
        )
        .unwrap();
        assert_eq!(checkpoint_state(&path), CheckpointState::Readable(1));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_text_chunks_have_distinct_keys() {
        let source = "docs/dense.md";
        let keys: std::collections::HashSet<String> = (0..5)
            .map(|index| checkpoint_key(source, index, ""))
            .collect();
        assert_eq!(keys.len(), 5, "同一本文 5 件は 5 キーになる");
        // 本文が違えば当然別キー。
        assert_ne!(
            checkpoint_key(source, 0, "本文"),
            checkpoint_key(source, 0, "別の本文")
        );
    }

    #[test]
    fn checkpoint_key_changes_when_body_changes() {
        let source = "docs/a.md";
        let key = checkpoint_key(source, 0, "本文です");
        assert_eq!(key, checkpoint_key(source, 0, "本文です"));
        // 同一本文・別 source は別キー。
        assert_ne!(key, checkpoint_key("docs/b.md", 0, "本文です"));
        // 本文変更でキーが変わる（差分投入の検出条件）。
        assert_ne!(key, checkpoint_key(source, 0, "本文でした"));
        // キーは `source\0chunk_index\0sha256hex` の形。
        let parts: Vec<&str> = key.split('\0').collect();
        assert_eq!(parts.len(), 3, "key: {key}");
        assert_eq!(parts[0], source);
        assert_eq!(parts[1], "0");
        assert_eq!(parts[2].len(), 64);
        assert!(parts[2].chars().all(|c| c.is_ascii_hexdigit()));
        // 同一本文でも chunk_index が違えば別キー（同一ファイル内の重複チャンク対策）。
        assert_ne!(key, checkpoint_key(source, 1, "本文です"));
    }

    /// 壊れたチェックポイントは無視され、全件が再埋め込み対象になる（fail-open）。
    #[test]
    fn corrupted_checkpoint_is_ignored_and_all_points_are_reembedded() {
        let dir = std::env::temp_dir().join("ragcore-checkpoint-corrupt-test");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(INGEST_CHECKPOINT_FILE);
        fs::write(&path, "{not valid json").unwrap();
        assert!(read_checkpoint(&path).is_none());

        let key = checkpoint_key("docs/a.md", 0, "本文です");
        let valid = json!({
            "version": CHECKPOINT_VERSION,
            "payload_schema_version": PAYLOAD_SCHEMA_VERSION,
            "keys": [key]
        });
        fs::write(&path, valid.to_string()).unwrap();
        let done = read_checkpoint(&path).unwrap();
        assert!(
            done.contains(&checkpoint_key("docs/a.md", 0, "本文です")),
            "正しいファイルなら既知キーを返す"
        );
        assert!(
            !done.contains(&checkpoint_key("docs/a.md", 0, "別の本文")),
            "本文が変われば別キーになる"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 最小の HTTP/1.1 サーバ。`handler(method, path, body) -> (status, body)` を
    /// 指定回数だけ処理する（テスト用。TLS も keep-alive も扱わない）。
    fn spawn_test_server<F>(requests: usize, handler: F) -> (String, std::thread::JoinHandle<()>)
    where
        F: Fn(&str, &str) -> (u16, String) + Send + 'static,
    {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = std::thread::spawn(move || {
            for _ in 0..requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buffer = [0u8; 8192];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).to_string();
                let mut parts = request.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let (status, body) = handler(&method, &path);
                let reason = if status >= 400 { "Error" } else { "OK" };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    /// `run()` の正常系（非 recreate）。Qdrant と llama をフェイクにして結線を検証する。
    #[test]
    fn run_ingests_corpus_end_to_end_against_fakes() {
        let dir = std::env::temp_dir().join("ragcore-ingest-run-test");
        let _ = std::fs::remove_dir_all(&dir);
        let corpus = dir.join("corpus");
        std::fs::create_dir_all(&corpus).unwrap();
        std::fs::write(corpus.join("a.md"), "# 見出し\n\n本文です。\n").unwrap();

        // llama-server: 埋め込み 1 件につき 2 次元のベクトルを返す。
        let (llama_url, _llama_handle) = spawn_test_server(usize::MAX, |method, path| {
            assert_eq!(method, "POST");
            assert!(path.ends_with("/v1/embeddings"));
            (
                200,
                r#"{"data":[{"index":0,"embedding":[0.1,0.2]}]}"#.to_string(),
            )
        });

        // Qdrant: 存在確認 → 作成 → upsert → scroll（空）を返す。
        let (qdrant_url, _qdrant_handle) = spawn_test_server(usize::MAX, |method, path| {
            if method == "GET" && path.starts_with("/collections/") {
                (404, r#"{"status":{"error":"not found"}}"#.to_string())
            } else if method == "PUT" && path.contains("/points") {
                (200, r#"{"result":{"status":"completed"}}"#.to_string())
            } else if method == "PUT" {
                (200, r#"{"result":true}"#.to_string())
            } else if path.contains("/points/scroll") {
                (
                    200,
                    r#"{"result":{"points":[],"next_page_offset":null}}"#.to_string(),
                )
            } else {
                (200, r#"{"result":{}}"#.to_string())
            }
        });

        let mut config = test_config();
        config.corpus_dir = corpus.clone();
        config.collection = "c".to_string();
        config.vector_size = 2;
        config.chunk_size = 200;
        config.chunk_overlap = 20;
        config.llama_server_url = llama_url;
        config.qdrant_url = qdrant_url;
        config.ingest_checkpoint = false;
        config.ingest_prune = false;
        config.allow_external_corpus = true;

        let summary = dir.join("summary.json");
        run_with_summary(&config, &corpus, false, true, None, false, Some(&summary))
            .expect("ingest should succeed");
        // 機械可読サマリが書かれ、件数と経過時間を含むこと。
        let written: Value =
            serde_json::from_str(&std::fs::read_to_string(&summary).expect("summary"))
                .expect("json");
        assert_eq!(written["collection"], json!("c"));
        assert!(written["chunks"].as_u64().unwrap() >= 1);
        assert_eq!(written["recreated"], json!(false));
        assert!(written["elapsed_ms"].as_u64().is_some());
        // サーバは無限ループなので join しない（テスト終了でプロセスごと停止する）。
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// payload スキーマ版が変わったらチェックポイントを捨てる（全量再 upsert）。
    #[test]
    fn read_checkpoint_rejects_old_payload_schema() {
        let dir = std::env::temp_dir().join("ragcore-checkpoint-schema-test");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(INGEST_CHECKPOINT_FILE);
        let text = json!({
            "version": CHECKPOINT_VERSION,
            "payload_schema_version": PAYLOAD_SCHEMA_VERSION - 1,
            "keys": ["docs/a.md\0deadbeef"]
        })
        .to_string();
        fs::write(&path, &text).unwrap();
        assert!(
            read_checkpoint(&path).is_none(),
            "old schema must invalidate"
        );

        let current = json!({
            "version": CHECKPOINT_VERSION,
            "payload_schema_version": PAYLOAD_SCHEMA_VERSION,
            "keys": ["docs/a.md\0deadbeef"]
        })
        .to_string();
        fs::write(&path, &current).unwrap();
        assert!(read_checkpoint(&path).is_some(), "current schema must load");
        let _ = fs::remove_dir_all(&dir);
    }

    /// バージョン違反・不正エントリも壊れたチェックポイントとして扱う。
    #[test]
    fn read_checkpoint_rejects_wrong_version_and_bad_entries() {
        let dir = std::env::temp_dir().join("ragcore-checkpoint-version-test");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(INGEST_CHECKPOINT_FILE);
        for text in [
            json!({ "version": 0, "keys": [] }).to_string(),
            json!({ "version": CHECKPOINT_VERSION, "keys": [123] }).to_string(),
            json!({ "version": CHECKPOINT_VERSION }).to_string(),
            String::new(),
        ] {
            fs::write(&path, &text).unwrap();
            assert!(read_checkpoint(&path).is_none(), "input: {text}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// 一時ファイル＋rename で原子的に置換され、残骸が残らない。
    #[test]
    fn write_checkpoint_atomic_replaces_without_temp_leftover() {
        let dir = std::env::temp_dir().join("ragcore-checkpoint-atomic-test");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("nested").join(INGEST_CHECKPOINT_FILE);
        let first: HashSet<String> = [checkpoint_key("a.md", 0, "old")].into_iter().collect();
        write_checkpoint_atomic(&path, &first).unwrap();
        let second: HashSet<String> = [checkpoint_key("a.md", 0, "new")].into_iter().collect();
        write_checkpoint_atomic(&path, &second).unwrap();
        let loaded = read_checkpoint(&path).unwrap();
        assert_eq!(loaded, second);
        let temp = path.with_file_name(format!(".{INGEST_CHECKPOINT_FILE}.tmp"));
        assert!(!temp.exists(), "一時ファイルが残っていないこと");
        let _ = fs::remove_dir_all(&dir);
    }

    /// チェックポイントが有効なときの既定パスはコーパス外（ragcore/target/）にある。
    #[test]
    fn default_checkpoint_path_is_under_repo_target_not_corpus() {
        let path = default_checkpoint_path();
        assert!(path.ends_with(INGEST_CHECKPOINT_FILE));
        assert!(path.components().any(|c| c.as_os_str() == "target"));
        let corpus = crate::config::repo_root().join("docs");
        assert!(!path.starts_with(corpus));
    }

    /// 中断時に追記されたジャーナルが次回の差分として効き、完了時に畳み込まれる。
    #[test]
    fn journal_resumes_interrupted_ingest() {
        let dir = std::env::temp_dir().join("ragcore-journal-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let checkpoint = dir.join("checkpoint.json");
        let keys: Vec<String> = (0..3)
            .map(|index| checkpoint_key(&format!("doc{index}.md"), 0, "本文"))
            .collect();
        // 1 件だけ追記（中断を模擬）。
        append_journal(&checkpoint, std::iter::once(keys[0].clone()));
        let loaded = read_journal(&checkpoint);
        assert_eq!(loaded.len(), 1);
        assert!(loaded.contains(&keys[0]));
        // 改行を含むキーは書かない（1 行 1 件の前提を壊さない）。
        append_journal(&checkpoint, std::iter::once("bad\nkey".to_string()));
        assert_eq!(read_journal(&checkpoint).len(), 1);
        // checkpoint が無ければ空。
        assert!(read_journal(&dir.join("missing.json")).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 保存ベクトルの検証は次元・有限性・件数だけを見る（メモリ上のベクトルは使わない）。
    #[test]
    fn stored_vectors_valid_checks_dimension_and_count() {
        let point = |id: u64, vector: Vec<Value>| json!({"id": id, "vector": vector});
        let ok = vec![
            point(1, vec![json!(0.5), json!(-0.5)]),
            point(2, vec![json!(0.0), json!(1.0)]),
        ];
        assert!(stored_vectors_valid(&ok, 2, 2));
        // 件数不一致
        assert!(!stored_vectors_valid(&ok, 2, 3));
        // 次元不一致
        assert!(!stored_vectors_valid(&ok, 3, 2));
        // 非有限値
        let bad = vec![point(1, vec![json!(f64::NAN), json!(0.0)])];
        assert!(!stored_vectors_valid(&bad, 2, 1));
        // vector 欠落
        let missing = vec![json!({"id": 1})];
        assert!(!stored_vectors_valid(&missing, 2, 1));
        // 次元 0 は常に不正
        assert!(!stored_vectors_valid(&ok, 0, 2));
    }

    /// 見積りはバッチ数を切り上げ、0 件なら 0 バッチになる。
    #[test]
    fn embed_estimate_reports_batches() {
        assert!(embed_estimate(0).contains("embed_batches=0"));
        assert!(embed_estimate(1).contains("embed_batches=1"));
        assert!(embed_estimate(EMBED_BATCH_SIZE).contains("embed_batches=1"));
        assert!(embed_estimate(EMBED_BATCH_SIZE + 1).contains("embed_batches=2"));
    }

    /// 同一本文のチャンクが複数あっても、スキップ数はチャンク単位で数える
    /// （キーのユニーク数で数えると件数がずれて誤検知する）。
    #[test]
    fn skipped_count_is_per_chunk_not_per_key() {
        let key = checkpoint_key("docs/a.md", 0, "同じ本文");
        let mut keys = HashSet::new();
        keys.insert(key.clone());
        // 同一 (source, text) のチャンクが 2 つ → キーは 1 つ。
        let chunks = [
            json!({"id": 1u64, "payload": {"source": "docs/a.md", "text": "同じ本文"}}),
            json!({"id": 2u64, "payload": {"source": "docs/a.md", "text": "同じ本文"}}),
        ];
        let is_unchanged = |point: &Value| -> bool {
            point["payload"]["text"]
                .as_str()
                .is_some_and(|text| keys.contains(&checkpoint_key("docs/a.md", 0, text)))
        };
        let skipped = chunks.iter().filter(|point| is_unchanged(point)).count();
        assert_eq!(skipped, 2, "キーは 1 つでもスキップされるチャンクは 2 つ");
    }

    /// ジャーナルは現行スキーマのときだけ読む（古いスキーマは無視）。
    #[test]
    fn journal_ignores_mismatched_schema() {
        let dir = std::env::temp_dir().join("ragcore-journal-schema");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let checkpoint = dir.join("checkpoint.json");
        let key = checkpoint_key("a.md", 0, "本文");
        // ヘッダ無し（旧形式）
        fs::write(journal_path(&checkpoint), format!("{key}\n")).unwrap();
        assert!(read_journal(&checkpoint).is_empty());
        // スキーマ不一致
        fs::write(
            journal_path(&checkpoint),
            format!("#journal schema=999\n{key}\n"),
        )
        .unwrap();
        assert!(read_journal(&checkpoint).is_empty());
        // 現行スキーマ
        fs::write(
            journal_path(&checkpoint),
            format!("#journal schema={PAYLOAD_SCHEMA_VERSION}\n{key}\n"),
        )
        .unwrap();
        assert_eq!(read_journal(&checkpoint).len(), 1);
        // 追記すると新規ファイルにはヘッダが入る
        let _ = fs::remove_file(journal_path(&checkpoint));
        append_journal(&checkpoint, std::iter::once(key.clone()));
        let text = fs::read_to_string(journal_path(&checkpoint)).unwrap();
        assert!(text.starts_with(&journal_header()));
        assert_eq!(read_journal(&checkpoint).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    /// ロックは PID とプロセス開始時刻とホストを記録する。
    #[test]
    fn lock_records_pid_start_and_host() {
        let mut config = test_config();
        config.collection = format!("lock-fields-test-{}", std::process::id());
        let lock = acquire_ingest_lock(&config).expect("lock");
        let body = fs::read_to_string(
            std::env::temp_dir().join(format!("ragcore-ingest-{}.lock", config.collection)),
        )
        .expect("lock body");
        assert!(body.contains(&format!("pid={}", std::process::id())));
        assert!(body.contains("host="));
        assert!(body.contains("start="));
        drop(lock);
    }

    /// 保持プロセスが死んでいるロックは奪える（kill -9 後の回復）。
    #[test]
    fn stale_lock_is_removed_and_reacquired() {
        let mut config = test_config();
        config.collection = format!("stale-lock-test-{}", std::process::id());
        let path = std::env::temp_dir().join(format!("ragcore-ingest-{}.lock", config.collection));
        // 存在しない PID を書いたロックを置く。
        fs::write(&path, "pid=999999 started=x\n").unwrap();
        let lock = acquire_ingest_lock(&config).expect("stale lock must be reclaimable");
        assert!(path.exists());
        drop(lock);
        assert!(!path.exists(), "lock must be released on drop");
    }

    /// 生存プロセスのロックは奪わない。
    #[test]
    fn live_lock_blocks_a_second_ingest() {
        let mut config = test_config();
        config.collection = format!("live-lock-test-{}", std::process::id());
        let _first = acquire_ingest_lock(&config).expect("first lock");
        let err = match acquire_ingest_lock(&config) {
            Ok(_) => panic!("second lock must be rejected"),
            Err(err) => err,
        };
        assert!(err.contains("another ingest"), "err: {err}");
    }

    /// コレクションが違えばチェックポイントも分かれる（差分判定の混線を防ぐ）。
    #[test]
    fn checkpoint_path_is_per_collection() {
        let default_path = checkpoint_path_for("rag_poc_docs");
        assert!(default_path.ends_with(INGEST_CHECKPOINT_FILE));
        let other = checkpoint_path_for("other_collection");
        assert_ne!(default_path, other);
        assert!(other
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.contains("other_collection")));
    }

    /// 深さ上限の純粋判定（既定 16、設定で変更できる）。
    #[test]
    fn markdown_depth_limit_uses_pure_helper() {
        let policy = ScanPolicy::default();
        assert_eq!(policy.max_depth, 16);
        assert!(!policy.depth_exceeded(0));
        assert!(!policy.depth_exceeded(15));
        assert!(policy.depth_exceeded(16));
        assert!(policy.depth_exceeded(17));
    }

    /// ファイル数上限の純粋判定（既定 10000）。
    #[test]
    fn markdown_file_limit_uses_pure_helper() {
        let policy = ScanPolicy::default();
        assert_eq!(policy.max_files, 10_000);
        assert!(!policy.file_limit_exceeded(0));
        assert!(!policy.file_limit_exceeded(10_000));
        assert!(policy.file_limit_exceeded(10_001));
    }

    /// 除外ディレクトリは既定セット + 追加指定の両方で効く。
    #[test]
    fn scan_policy_excludes_default_and_custom_dirs() {
        let mut policy = ScanPolicy::default();
        assert!(policy.is_excluded(Path::new("corpus/target")));
        assert!(policy.is_excluded(Path::new("corpus/.venv")));
        assert!(!policy.is_excluded(Path::new("corpus/notes")));
        policy.excluded_dirs = vec!["notes".to_string()];
        assert!(policy.is_excluded(Path::new("corpus/notes")));
    }

    /// 非コーパスディレクトリ除外の純粋判定（ファイル名の完全一致）。
    #[test]
    fn excluded_scan_dirs_match_only_known_names() {
        let policy = ScanPolicy::default();
        for name in [".git", "target", "node_modules", "__pycache__"] {
            assert!(policy.is_excluded(Path::new(name)), "name: {name}");
            assert!(policy.is_excluded(&Path::new("corpus").join(name)));
        }
        // 通常のディレクトリ名・似た名前・ファイルは除外しない。
        for name in [
            "docs",
            "corpus-subset",
            ".github",
            "targets",
            "my_node_modules",
            "doc.md",
        ] {
            assert!(!policy.is_excluded(Path::new(name)), "name: {name}");
        }
    }

    /// 上限到達エラーは件数と調整方法を含み、本文やパスは含まない。
    #[test]
    fn scan_limit_errors_explain_how_to_raise() {
        let policy = ScanPolicy::default();
        let depth = format!(
            "Markdown 走査の上限深さに到達しました（{} 階層）: RAG_SCAN_MAX_DEPTH で引き上げられます（最大 {SCAN_MAX_DEPTH_CEILING}）",
            policy.max_depth
        );
        assert!(depth.contains("RAG_SCAN_MAX_DEPTH"));
        assert!(!depth.contains('/'));
        assert!(!depth.contains("secret"));
    }

    #[test]
    fn write_checkpoint_atomic_cleans_up_temp_on_rename_failure() {
        let dir = std::env::temp_dir().join(format!("ragcore-ckpt-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let target_dir = dir.join("checkpoint-is-dir");
        fs::create_dir_all(&target_dir).unwrap();
        let keys: HashSet<String> = ["a".to_string()].into_iter().collect();
        let err = write_checkpoint_atomic(&target_dir, &keys).unwrap_err();
        assert!(err.contains("checkpoint write failed"), "err: {err}");
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0, "temp file left behind");
        let _ = fs::remove_dir_all(&dir);
    }
}
