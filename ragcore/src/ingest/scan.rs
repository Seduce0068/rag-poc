use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::config::Config;

use super::checkpoint::{MAX_CORPUS_FILE_BYTES, MAX_LOCK_FILE_BYTES};
use super::{chunk_text, point_id};

pub(super) const HEADING_RE: &str = "#";

/// Markdown 走査の既定上限（環境変数で引き上げられる）。
pub(super) const DEFAULT_SCAN_MAX_DEPTH: u32 = 16;
pub(super) const DEFAULT_SCAN_MAX_FILES: usize = 10_000;
/// 深さ・件数の絶対上限（設定ミスで暴走しないための歯止め）。
pub(super) const SCAN_MAX_DEPTH_CEILING: u32 = 64;
pub(super) const SCAN_MAX_FILES_CEILING: usize = 200_000;

/// 既定で走査しないディレクトリ名。`RAG_SCAN_EXCLUDE` で追加できる。
pub(super) const EXCLUDED_SCAN_DIRS: &[&str] = &[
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

    pub(super) fn depth_exceeded(&self, depth: u32) -> bool {
        depth >= self.max_depth
    }

    pub(super) fn file_limit_exceeded(&self, count: usize) -> bool {
        count > self.max_files
    }

    pub(super) fn is_excluded(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        EXCLUDED_SCAN_DIRS.contains(&name)
            || self.excluded_dirs.iter().any(|excluded| excluded == name)
    }
}

/// 文件内容・パス・認証情報を出さずに、失敗件数だけを伝える固定文言。
pub(super) fn read_dir_error(count: usize) -> String {
    format!("ディレクトリ走査に失敗しました（{count} 件）")
}

pub(super) fn file_type_error(count: usize) -> String {
    format!("ファイル種別の判定に失敗しました（{count} 件）")
}

/// エラー表示用にコーパスからの相対パスを返す（絶対パスを出さない）。
pub(super) fn display_relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(super) fn read_file_error(count: usize) -> String {
    format!(
        "ファイルの読み取りに失敗しました（{count} 件）: 権限と文字コード（UTF-8）を確認して直すか、\
読めないファイルを飛ばして続行するなら --skip-unreadable を付けて再実行してください"
    )
}

pub(super) fn chunk_error(count: usize) -> String {
    format!(
        "チャンク化に失敗しました（{count} 件）: CHUNK_SIZE / CHUNK_OVERLAP の値を確認してください（overlap は chunk_size 未満）"
    )
}

pub(super) fn is_heading(line: &str) -> bool {
    line.starts_with(HEADING_RE)
}

pub(super) fn heading_text(line: &str) -> &str {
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
pub(super) fn file_modified_rfc3339(path: &Path) -> Option<String> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(system_time_to_rfc3339(modified))
}

/// `SystemTime` を RFC3339(UTC) へ変換する（秒精度）。
pub(super) fn system_time_to_rfc3339(value: std::time::SystemTime) -> String {
    let datetime = time::OffsetDateTime::from(value);
    datetime
        .replace_nanosecond(0)
        .unwrap_or(datetime)
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// 保持者を特定できないロックを stale とみなす既定の年齢。
/// 生存している保持者には使わない（ingest は数時間かかることがある）。
const STALE_LOCK_AGE: std::time::Duration = std::time::Duration::from_secs(3600);

/// 同時 ingest を防ぐためのロック。Drop で解放する。
pub(super) struct IngestLock {
    path: PathBuf,
    /// 取得時に書いたロックファイルの内容。Drop 時の所有権確認に使う。
    owner: String,
}

impl Drop for IngestLock {
    fn drop(&mut self) {
        // 古いロックを回収した別プロセスが同じパスを取り直している可能性がある。
        // 内容が自分が書いたものであるときだけ消す。検証に失敗したロックには触れない。
        let still_owned = read_lock_file(&self.path).is_ok_and(|body| body == self.owner);
        if still_owned {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// その PID のプロセスが存在するか（Linux は /proc、他は判定不能として生存扱い）。
pub(super) fn process_is_alive(pid: u32, expected_start: Option<u64>) -> bool {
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
pub(super) fn process_start_time(pid: u32) -> Option<u64> {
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
pub(super) fn host_id() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_string())
        .unwrap_or_default()
}

/// ロック保持者の生死。`Unknown` は判定できない状態（PID 欠落・別ホスト・/proc なし）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HolderLiveness {
    Alive,
    Dead,
    Unknown,
}

/// ロックファイルの内容から保持者の生死を判定する。
fn holder_liveness(body: &str) -> HolderLiveness {
    let field = |name: &str| {
        body.split_whitespace()
            .find_map(|part| part.strip_prefix(name))
    };
    let Some(pid) = field("pid=").and_then(|pid| pid.parse::<u32>().ok()) else {
        // PID が読めないロックは、古さでしか判断できない。
        return HolderLiveness::Unknown;
    };
    let holder_host = field("host=").unwrap_or_default();
    if !holder_host.is_empty() && holder_host != host_id().as_str() {
        // 別ホストのプロセスは /proc では確認できない。
        return HolderLiveness::Unknown;
    }
    if !Path::new("/proc").is_dir() {
        // プロセスの生死を確認する手段がない。
        return HolderLiveness::Unknown;
    }
    // start=0 は開始時刻を取得できなかったときのフォールバック（不明として扱う）。
    let expected_start = field("start=")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value != 0);
    if process_is_alive(pid, expected_start) {
        HolderLiveness::Alive
    } else {
        HolderLiveness::Dead
    }
}

/// ロックファイルの更新時刻が `max_age` より古いか。取得できなければ `false`。
fn lock_is_older_than(path: &Path, max_age: std::time::Duration) -> bool {
    fs::symlink_metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age > max_age)
}

/// 取得ごとに一意な識別子（同一プロセス内の取り直しでも衝突しない）。
fn acquisition_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let pid = std::process::id();
    format!("{pid}-{counter}-{nanos}")
}

/// stale ロックを回収する。
///
/// 判定に使った内容と実際に消すファイルが同じであることを保証するため、
/// まず rename でパスを排他的に確保し、確保したファイルの内容を再確認する
/// （読み取り直後に別プロセスが取り直したロックを消さないため）。
fn reclaim_stale_lock(path: &Path, observed: &str) -> Result<(), String> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ragcore-ingest.lock".to_string());
    let claim = path.with_file_name(format!(".{name}.stale-{}", acquisition_id()));
    match fs::rename(path, &claim) {
        Ok(()) => {}
        // 先に別プロセスが回収した。取得は create_new で競合させる。
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("stale ingest lock could not be reclaimed: {error}")),
    }
    let claimed = read_lock_file(&claim).unwrap_or_default();
    if claimed != observed {
        // 判定後に別プロセスが取得したロックを動かしてしまった。
        // 上書きしない hard_link で戻し、こちらの取得はあきらめる。
        let _ = fs::hard_link(&claim, path);
        let _ = fs::remove_file(&claim);
        return Err(format!(
            "another ingest is running for collection (lock: {})",
            path.display()
        ));
    }
    fs::remove_file(&claim)
        .map_err(|error| format!("stale ingest lock could not be removed: {error}"))
}

/// ロックファイル名（コレクション名はファイル名に使える文字へ正規化する）。
fn lock_file_name(collection: &str) -> String {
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
    format!("ragcore-ingest-{safe}.lock")
}

/// ロックを置くディレクトリを決める（純関数）。
///
/// 優先順:
/// 1. `$XDG_RUNTIME_DIR/ragcore`（仕様上 0700 のユーザー専用領域）
/// 2. `$HOME/.cache/ragcore`
/// 3. `temp_dir()/ragcore-<uid>`（共有 /tmp でも uid で分離する）
pub(super) fn lock_dir_from(
    xdg_runtime_dir: Option<&Path>,
    home: Option<&Path>,
    temp_dir: &Path,
    uid: Option<u32>,
) -> PathBuf {
    if let Some(dir) = xdg_runtime_dir.filter(|dir| !dir.as_os_str().is_empty()) {
        return dir.join("ragcore");
    }
    if let Some(home) = home.filter(|home| !home.as_os_str().is_empty()) {
        return home.join(".cache").join("ragcore");
    }
    match uid {
        Some(uid) => temp_dir.join(format!("ragcore-{uid}")),
        None => temp_dir.join("ragcore"),
    }
}

/// 環境変数からロックディレクトリを決め、0700 で用意して所有権を確認する。
fn lock_directory() -> Result<PathBuf, String> {
    let xdg_runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dir = lock_dir_from(
        xdg_runtime_dir.as_deref(),
        home.as_deref(),
        &std::env::temp_dir(),
        current_uid(),
    );
    ensure_private_dir(&dir)?;
    Ok(dir)
}

/// ロックファイルのパス（ディレクトリも作成する）。
pub(super) fn ingest_lock_path(collection: &str) -> Result<PathBuf, String> {
    Ok(lock_directory()?.join(lock_file_name(collection)))
}

/// ロックディレクトリを 0700 で作り、symlink や他ユーザー所有でないことを確認する。
fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir).map_err(|error| {
        format!(
            "ingest lock directory could not be created ({}): {error}",
            dir.display()
        )
    })?;
    let metadata = fs::symlink_metadata(dir).map_err(|error| {
        format!(
            "ingest lock directory could not be verified ({}): {error}",
            dir.display()
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!(
            "ingest lock directory is not a directory ({})",
            dir.display()
        ));
    }
    if let Some(uid) = current_uid() {
        if let Some(owner) = owner_mismatch(&metadata, uid) {
            return Err(format!(
                "ingest lock directory is owned by uid {owner} (expected {uid}) ({})",
                dir.display()
            ));
        }
    }
    Ok(())
}

/// 現在のユーザー ID。取得できない環境では `None`（所有者検証を省略する）。
#[cfg(unix)]
pub(super) fn current_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    // /proc は process_is_alive と同じく前提にしている情報源（Linux）。
    fs::metadata(Path::new("/proc").join(std::process::id().to_string()))
        .ok()
        .map(|metadata| metadata.uid())
}

#[cfg(not(unix))]
pub(super) fn current_uid() -> Option<u32> {
    None
}

/// `metadata` の所有者が `uid` と違えば実際の uid を返す。
fn owner_mismatch(metadata: &fs::Metadata, uid: u32) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let owner = metadata.uid();
        (owner != uid).then_some(owner)
    }
    #[cfg(not(unix))]
    {
        let _ = (metadata, uid);
        None
    }
}

/// ロックとして読む前の検証（純関数）。
///
/// - symlink は拒否する（読み先が任意ファイルになり、内容がエラー文へ載りうる）
/// - 通常ファイル以外は拒否する（FIFO 等は open で無期限に停止する）
/// - `uid` が分かる場合は現在ユーザー所有のみ許可する
pub(super) fn validate_lock_metadata(
    metadata: &fs::Metadata,
    uid: Option<u32>,
) -> Result<(), String> {
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        return Err("lock path is a symbolic link; refusing to read it".to_string());
    }
    if !file_type.is_file() {
        return Err("lock path is not a regular file; refusing to read it".to_string());
    }
    if let Some(uid) = uid {
        if let Some(owner) = owner_mismatch(metadata, uid) {
            return Err(format!(
                "lock file is owned by uid {owner} (expected {uid}); refusing to read it"
            ));
        }
    }
    Ok(())
}

/// ロックファイルを検証してから読む。
///
/// 共有ディレクトリに symlink や他人のファイルを置かれても読まないよう、
/// `symlink_metadata` で型と所有者を確認し、`O_NOFOLLOW` で開き、
/// 開いた実体でもう一度確認してから上限付きで読む。
pub(super) fn read_lock_file(path: &Path) -> std::io::Result<String> {
    let uid = current_uid();
    let before = fs::symlink_metadata(path)?;
    validate_lock_metadata(&before, uid).map_err(invalid_lock)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    // 検証と open の間に差し替えられても、開いた実体で再検証する。
    let opened = file.metadata()?;
    validate_lock_metadata(&opened, uid).map_err(invalid_lock)?;
    crate::fsutil::read_to_string_limited_from(file, MAX_LOCK_FILE_BYTES)
}

/// 検証失敗を「内容は読んでいない」ことが分かる I/O エラーへ変換する。
fn invalid_lock(reason: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, reason)
}

/// 同じコレクションへの並行 ingest を排他する（staging 名と checkpoint を共有するため）。
pub(super) fn acquire_ingest_lock(config: &Config) -> Result<IngestLock, String> {
    // コーパス配下にロックを置くと、存在しないコーパスを暗黙に作ってしまう。
    // ロックはユーザー専用のランタイム/キャッシュ領域へ置く（外部コーパスでも同じ扱い）。
    let path = ingest_lock_path(&config.collection)?;
    // 既存ロックが残っている場合は、保持プロセスが消えていれば奪う。
    // kill -9 等で異常終了すると Drop が走らずロックが残るため、PID の生存を確認する。
    match read_lock_file(&path) {
        Ok(body) => {
            let stale = match holder_liveness(&body) {
                HolderLiveness::Alive => false,
                HolderLiveness::Dead => true,
                // 保持者を特定できない場合だけ、古さを根拠に回収する。
                HolderLiveness::Unknown => lock_is_older_than(&path, STALE_LOCK_AGE),
            };
            if !stale {
                return Err(format!(
                    "another ingest seems to be running for collection '{}' (lock: {}): {}",
                    config.collection,
                    path.display(),
                    body.trim()
                ));
            }
            reclaim_stale_lock(&path, &body)?;
            eprintln!("[ingest] removed stale lock: {}", path.display());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        // symlink・他人所有・非通常ファイルは読まずに失敗する（安全側）。
        Err(error) => {
            return Err(format!(
                "ingest lock is not safe to use ({}): {error}",
                path.display()
            ));
        }
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = match options.open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!(
                "another ingest is running for collection '{}' (lock: {})",
                config.collection,
                path.display()
            ));
        }
        Err(error) => {
            return Err(format!(
                "ingest lock could not be created ({}): {error}",
                path.display()
            ));
        }
    };
    let owner = format!(
        "pid={} start={} host={} started={} token={}\n",
        std::process::id(),
        process_start_time(std::process::id()).unwrap_or(0),
        host_id(),
        system_time_to_rfc3339(std::time::SystemTime::now()),
        acquisition_id()
    );
    use std::io::Write as _;
    if let Err(error) = file.write_all(owner.as_bytes()) {
        // 内容を書けなかったロックは自分でも識別できないため、残さない。
        let _ = fs::remove_file(&path);
        return Err(format!("ingest lock could not be written: {error}"));
    }
    Ok(IngestLock { path, owner })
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
