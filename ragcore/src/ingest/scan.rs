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

/// 同時 ingest を防ぐためのロック。Drop で解放する。
pub(super) struct IngestLock {
    path: PathBuf,
}

impl Drop for IngestLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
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

/// 同じコレクションへの並行 ingest を排他する（staging 名と checkpoint を共有するため）。
pub(super) fn acquire_ingest_lock(config: &Config) -> Result<IngestLock, String> {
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
