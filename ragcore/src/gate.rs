//! 公開ゲート（成果物 JSON の検証）と検索エラー分類。
//!
//! `unsafe` ブロック・関数・トレイトは一切使用しない。
//! 元々 `lib.rs` に置かれていたが、ファサード化に伴いここへ分離した。

use serde::{Deserialize, Serialize};

/// 検索エラーの型付き障害分類。
///
/// JSON 契約（`stage` / `mode` / `type` / `message`）には影響せず、
/// `error_code` / `retryable` の根拠として使う。URL やレスポンス本体は
/// 一切見ず、固定文言だけを手掛かりにする純粋判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// 応答が時間内に返らなかった（再試行してよい）。
    Timeout,
    /// 接続・5xx・レート制限など、時間をおけば回復しうる失敗。
    Connection,
    /// 認証・認可の失敗（再試行しても無駄）。
    Auth,
    /// 同じ資源を使う別プロセスが実行中（待てば成功する）。
    Busy,
    /// 応答の形が期待と違う（パース失敗など。再試行で直る場合がある）。
    InvalidResponse,
    /// 入力や設定の誤り（利用者が直すべきもの）。
    Validation,
    /// 上記に当てはまらない失敗。
    Unknown,
}

impl ErrorKind {
    /// JSON の `error_code` に出す固定文字列。
    pub fn code(self) -> &'static str {
        match self {
            ErrorKind::Timeout => "timeout",
            ErrorKind::Connection => "connection",
            ErrorKind::Auth => "auth",
            ErrorKind::Busy => "busy",
            ErrorKind::InvalidResponse => "invalid_response",
            ErrorKind::Validation => "validation",
            ErrorKind::Unknown => "unknown",
        }
    }

    /// 再試行が意味のある分類か（Auth / Validation は再試行しても成功しない）。
    ///
    /// `Busy` は「別プロセスが実行中」なので、待って再実行すれば通る＝再試行可能。
    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            ErrorKind::Timeout
                | ErrorKind::Connection
                | ErrorKind::InvalidResponse
                | ErrorKind::Busy
        )
    }
}

/// 固定文言のマッチだけで障害分類を決める純粋関数。
///
/// URL・ホスト名・レスポンス本体は使わない（マスク境界の外側にある情報を
/// 分類へ漏らさないため）。未該当は `Unknown`。
/// 判定は具体的な文言から順に行い、より広い文言（`invalid` など）は最後に置く。
pub fn classify_error_message(message: &str) -> ErrorKind {
    const TIMEOUT: &[&str] = &["timed out", "timeout", "タイムアウト"];
    const AUTH: &[&str] = &[
        "unauthorized",
        "forbidden",
        "authentication failed",
        "invalid api key",
    ];
    // 4xx/5xx は「どのステータスか」で再試行可否が変わるため個別に見る。
    const AUTH_STATUS: &[&str] = &["http 401", "http 403"];
    const RETRYABLE_STATUS: &[&str] = &[
        "http 408", "http 429", "http 500", "http 502", "http 503", "http 504",
    ];
    const CONNECTION: &[&str] = &[
        // 日本語の固定文言（Qdrant / llama-server の接続失敗）。
        "接続に失敗",
        "接続できません",
        "connection error",
        "connection refused",
        "connection reset",
        "connect failed",
        "connection error",
        "cloud embeddings request failed",
        "cloud chat request failed",
        // reqwest の送信後失敗（5xx と接続失敗）を retryable に分類する。
        // 値としてのステータス番号はマッチに使わない。
        "http 5",
    ];
    const INVALID_RESPONSE: &[&str] = &[
        // 日本語で返す「応答の形が不正」系。
        "解析できませんでした",
        "応答の読み取りに失敗",
        "embedding を取得できませんでした",
        "応答の json 解析に失敗",
        "レスポンスに data がありません",
        "content を取得できませんでした",
        "invalid cloud embeddings response",
        "invalid cloud chat response",
        "invalid response",
        "failed to parse",
        "unexpected response",
    ];
    // 利用者が直せる入力・設定の誤り。CLI の検証メッセージに合わせてある
    // （`unknown --mode` / `--top-k must be between` / `simple_queries must be an array` など）。
    const VALIDATION: &[&str] = &[
        "unknown search mode",
        "unknown --",
        "invalid parameter",
        "invalid request",
        "invalid --",
        "dimension mismatch",
        "must be",
        "must not",
        "is required",
        "not found",
        "no such file",
        "does not exist",
        // 「既にある」系は利用者が直せる（--force / 別名 / 削除）。
        "already exists",
        // 入力 JSON の欠損（stdin op モードなど）。
        "missing ",
        // 利用者が直せる入力・引数の誤り。
        "has no queries",
        "unknown preset",
        "invalid json",
        "expects an evaluation artifact",
        "expects a saved query artifact",
        // 設定値の組み合わせ不足（利用者が env を足せば直る）。
        "requires rag_",
        // フラグ同士の衝突・排他指定（利用者が直せる）。
        "cannot be used together",
        // 回帰ゲートの失敗（閾値を緩めるか、退行を直すかは利用者が決める）。
        "regression beyond",
        "regression detected",
        "do not pass --format",
        // 入力ファイル・引数の誤り。
        "is not valid json",
        "unknown op",
        // 日本語で返すメッセージ（埋め込み次元の不一致・走査上限は利用者が設定で直せる）。
        "次元が一致しません",
        "走査の上限件数に到達",
        "走査の上限深さに到達",
        // URL/入力の形が違う（利用者が直せる）。
        "クライアントを構築できません",
        "が必要です",
        // コーパス側の読み取り・走査の失敗（権限・文字コード・設定で直せる）。
        "チャンク化に失敗",
        "ディレクトリ走査に失敗",
        "ファイルの読み取りに失敗",
        "ファイル種別の判定に失敗",
    ];

    let lower = message.to_ascii_lowercase();
    // 同じコレクションを別プロセスが処理中。待てば通るので独立の分類にする。
    // 日本語の接続失敗（doctor の HTTP 送信など）。
    if lower.contains("送信に失敗しました") {
        return ErrorKind::Connection;
    }
    if lower.contains("another ingest seems to be running") {
        return ErrorKind::Busy;
    }
    // ステータス番号は固定文言（`cloud embeddings HTTP 401` 等）で届くので、
    // 再試行可否を先に決めてから汎用パターンへ落とす。
    if AUTH_STATUS.iter().any(|pattern| lower.contains(pattern)) {
        return ErrorKind::Auth;
    }
    if RETRYABLE_STATUS
        .iter()
        .any(|pattern| lower.contains(pattern))
    {
        return ErrorKind::Connection;
    }
    for phrase in TIMEOUT {
        if lower.contains(phrase) {
            return ErrorKind::Timeout;
        }
    }
    for phrase in AUTH {
        if lower.contains(phrase) {
            return ErrorKind::Auth;
        }
    }
    for phrase in CONNECTION {
        if lower.contains(phrase) {
            return ErrorKind::Connection;
        }
    }
    for phrase in INVALID_RESPONSE {
        if lower.contains(phrase) {
            return ErrorKind::InvalidResponse;
        }
    }
    for phrase in VALIDATION {
        if lower.contains(phrase) {
            return ErrorKind::Validation;
        }
    }
    ErrorKind::Unknown
}

/// eval-results-*.json の公開ゲート結果。
///
/// `diagnostics` にはファイル名とキー名のみを格納し、JSON の値は一切含めない。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateReport {
    /// 全項目が通ったか。
    pub ok: bool,
    /// 検査した項目数。
    pub checked: usize,
    /// 失敗した項目数。
    pub failed: usize,
    /// 失敗の内訳（ファイル名とキー名のみ。値は含めない）。
    pub diagnostics: Vec<String>,
}

const EVALUATE_KEYS: &[&str] = &[
    "generated_at",
    "schema_version",
    "qrels_schema_version",
    "qrels_label",
    "collection",
    "embed_model",
    "summary",
    "results",
];
const CLOUD_BENCH_KEYS: &[&str] = &[
    "generated_at",
    "model",
    "corpus",
    "qrels_label",
    "chunk_size",
    "summary",
    "results",
    "notes",
];
const FORBIDDEN_KEYS: &[&str] = &["answer", "rerank_candidates", "rerank_reply"];
/// 再帰走査の深さ上限（ルートを 0 とし、この値に達した階層は走査しない）。
const MAX_SCAN_DEPTH: u32 = 8;
/// 1 つの配列あたりの走査要素数上限。
const MAX_SCAN_ARRAY_ITEMS: usize = 1000;

/// `serde_json::Value` を再帰走査し、見つかった禁止キー名だけを `present` に追加する。
///
/// 値は一切収集しない（diagnostics へ漏らさないため）。深さ・配列要素数の
/// 上限により、過大な入力でも走査量が抑えられる。上限で走査を打ち切った
/// 場合は `truncated` を true にし、呼び出し側で fail-close できるようにする。
fn collect_forbidden_keys(
    value: &serde_json::Value,
    depth: u32,
    present: &mut Vec<&'static str>,
    truncated_depth: &mut bool,
    truncated_array: &mut bool,
) {
    if depth >= MAX_SCAN_DEPTH {
        *truncated_depth = true;
        return;
    }
    match value {
        serde_json::Value::Object(map) => {
            for &forbidden in FORBIDDEN_KEYS {
                if map.contains_key(forbidden) && !present.contains(&forbidden) {
                    present.push(forbidden);
                }
            }
            for child in map.values() {
                collect_forbidden_keys(child, depth + 1, present, truncated_depth, truncated_array);
            }
        }
        serde_json::Value::Array(items) => {
            if items.len() > MAX_SCAN_ARRAY_ITEMS {
                *truncated_array = true;
            }
            for item in items.iter().take(MAX_SCAN_ARRAY_ITEMS) {
                collect_forbidden_keys(item, depth + 1, present, truncated_depth, truncated_array);
            }
        }
        _ => {}
    }
}

/// 成果物名ごとの必須キー集合（ci.yml の heredoc と同じ対応表）。
fn required_keys(name: &str) -> &'static [&'static str] {
    match name {
        "eval-results.json"
        | "eval-results-baseline.json"
        | "eval-results-other-domain.json"
        | "eval-results-ruri-subset.json"
        | "eval-results-ruri-full.json"
        | "eval-results-alt.json"
        | "eval-results-cloud-pipeline.json" => EVALUATE_KEYS,
        "eval-results-cloud-subset.json"
        | "eval-results-cloud-full.json"
        | "eval-results-cloud-small-subset.json"
        | "eval-results-cloud-qwen3-subset.json" => CLOUD_BENCH_KEYS,
        _ if name.starts_with("eval-results-cloud-") => CLOUD_BENCH_KEYS,
        _ => EVALUATE_KEYS,
    }
}

fn take_digits(bytes: &[u8], pos: &mut usize, count: usize) -> bool {
    let end = *pos + count;
    if end > bytes.len() || !bytes[*pos..end].iter().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    *pos = end;
    true
}

/// うるう年を考慮した月の日数。
fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}

/// RFC3339 date-time かつ UTC オフセット（`Z` / `+00:00`）を要求する。
///
/// 桁・区切りだけでなく、月 1-12・その月の実在日（うるう年考慮）・
/// 時 0-23・分/秒 0-59 まで検証する。RFC3339 でオフセット未知を表す
/// `-00:00` は拒否する。
fn is_rfc3339_utc(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut pos = 0;
    if !take_digits(bytes, &mut pos, 4) {
        return false;
    }
    let year = std::str::from_utf8(&bytes[0..4])
        .ok()
        .and_then(|text| text.parse::<u32>().ok())
        .unwrap_or(0);
    if bytes.get(pos).copied() != Some(b'-') {
        return false;
    }
    pos += 1;
    if !take_digits(bytes, &mut pos, 2) {
        return false;
    }
    let month = std::str::from_utf8(&bytes[5..7])
        .ok()
        .and_then(|text| text.parse::<u32>().ok())
        .unwrap_or(0);
    if bytes.get(pos).copied() != Some(b'-') {
        return false;
    }
    pos += 1;
    if !take_digits(bytes, &mut pos, 2) {
        return false;
    }
    let day = std::str::from_utf8(&bytes[8..10])
        .ok()
        .and_then(|text| text.parse::<u32>().ok())
        .unwrap_or(0);
    match bytes.get(pos).copied() {
        Some(b'T') | Some(b't') => pos += 1,
        _ => return false,
    }
    if !take_digits(bytes, &mut pos, 2) {
        return false;
    }
    let hour = std::str::from_utf8(&bytes[11..13])
        .ok()
        .and_then(|text| text.parse::<u32>().ok())
        .unwrap_or(0);
    if bytes.get(pos).copied() != Some(b':') {
        return false;
    }
    pos += 1;
    if !take_digits(bytes, &mut pos, 2) {
        return false;
    }
    let minute = std::str::from_utf8(&bytes[14..16])
        .ok()
        .and_then(|text| text.parse::<u32>().ok())
        .unwrap_or(0);
    if bytes.get(pos).copied() != Some(b':') {
        return false;
    }
    pos += 1;
    if !take_digits(bytes, &mut pos, 2) {
        return false;
    }
    let second = std::str::from_utf8(&bytes[17..19])
        .ok()
        .and_then(|text| text.parse::<u32>().ok())
        .unwrap_or(0);
    if bytes.get(pos).copied() == Some(b'.') {
        pos += 1;
        let start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == start {
            return false;
        }
    }
    if !(1..=12).contains(&month) {
        return false;
    }
    if day < 1 || day > days_in_month(year, month) {
        return false;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return false;
    }
    let tail = &bytes[pos..];
    tail == &b"Z"[..] || tail == &b"+00:00"[..]
}

/// (ファイル名, JSON 文字列) の組を検証する。
///
/// 検査内容はci.yml の heredoc と同一: 必須キー、禁止キー不在、
/// 全成果物の `generated_at` UTC。禁止キーは JSON 全体を再帰走査して検出し、
/// 値は diagnostics に一切含めない。
pub fn check_eval_results(files: &[(String, String)]) -> GateReport {
    let mut diagnostics = Vec::new();
    let mut failed = 0usize;
    for (name, content) in files {
        let data: serde_json::Value = match serde_json::from_str(content) {
            Ok(data) => data,
            Err(_) => {
                diagnostics.push(format!("{name}: invalid JSON"));
                failed += 1;
                continue;
            }
        };
        let object = match data.as_object() {
            Some(object) => object,
            None => {
                diagnostics.push(format!("{name}: top-level object required"));
                failed += 1;
                continue;
            }
        };
        let mut file_failed = false;

        let mut missing: Vec<&str> = required_keys(name)
            .iter()
            .copied()
            .filter(|key| !object.contains_key(*key))
            .collect();
        missing.sort_unstable();
        if !missing.is_empty() {
            diagnostics.push(format!("{}: missing keys: {}", name, missing.join(", ")));
            file_failed = true;
        }

        // generated_at は全成果物の必須キー。cloud-* に限らず UTC オフセットを要求する。
        if required_keys(name).contains(&"generated_at") {
            let valid = object
                .get("generated_at")
                .and_then(serde_json::Value::as_str)
                .map(is_rfc3339_utc)
                .unwrap_or(false);
            if !valid {
                diagnostics.push(format!("{name}: generated_at requires RFC3339 UTC"));
                file_failed = true;
            }
        }

        // トップレベルと results 直下に限らず、JSON 全体を再帰走査する。
        let mut present: Vec<&'static str> = Vec::new();
        let mut truncated_depth = false;
        let mut truncated_array = false;
        collect_forbidden_keys(
            &data,
            0,
            &mut present,
            &mut truncated_depth,
            &mut truncated_array,
        );
        present.sort_unstable();
        if !present.is_empty() {
            diagnostics.push(format!(
                "ERROR: {}: forbidden keys present: {}",
                name,
                present.join(", ")
            ));
            file_failed = true;
        }
        // 上限到達で走査を打ち切った場合は全走査が完了していないため fail-close。
        // diagnostics にはファイル名と理由のみを残し、値は一切含めない。
        if truncated_depth {
            diagnostics.push(format!("{name}: scan truncated (depth limit)"));
            file_failed = true;
        }
        if truncated_array {
            diagnostics.push(format!("{name}: scan truncated (array limit)"));
            file_failed = true;
        }

        if file_failed {
            failed += 1;
        }
    }
    GateReport {
        ok: failed == 0,
        checked: files.len(),
        failed,
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// クラウドの HTTP ステータス文言が再試行可否まで含めて分類される。
    /// 日本語の固定文言（接続失敗・タイムアウト）も分類できる。
    /// 「既にある」系のメッセージは validation（利用者が --force 等で直せる）。
    /// 入力起因の失敗（JSON 不正・不明な op・次元不一致）は validation。
    /// 走査上限に達したときのエラーも validation（環境変数で直せる入力・設定の誤り）。
    /// 日本語で返す「応答の形が不正」は invalid_response、URL/入力の誤りは validation。
    #[test]
    fn classify_japanese_response_and_input_failures() {
        for message in [
            "embeddings レスポンスに data がありません",
            "llama-server の応答を解析できませんでした",
            "Qdrant points 応答を解析できませんでした",
            "Qdrant count 応答を解析できませんでした",
            "chat 応答の content を取得できませんでした",
        ] {
            let kind = classify_error_message(message);
            assert_eq!(kind, ErrorKind::InvalidResponse, "message: {message}");
            assert!(kind.is_retryable(), "message: {message}");
        }
        for message in [
            "Qdrant クライアントを構築できません（QDRANT_URL の形式を確認してください）",
            "paths の各要素には content（または text）が必要です",
        ] {
            assert_eq!(
                classify_error_message(message),
                ErrorKind::Validation,
                "message: {message}"
            );
        }
    }

    /// stdin op モードの入力欠損は validation（利用者が直せる）。
    #[test]
    fn classify_missing_input_as_validation() {
        for message in [
            "missing or invalid array field: relevant",
            "missing \"op\" field; see docs/reference.md for the available ops",
            "collection 'x' does not exist; run ingest first",
        ] {
            assert_eq!(
                classify_error_message(message),
                ErrorKind::Validation,
                "message: {message}"
            );
        }
    }

    #[test]
    fn classify_scan_limits_as_validation() {
        for message in [
            "Markdown 走査の上限件数に到達しました（10000 件）: RAG_SCAN_MAX_FILES で引き上げられます",
            "Markdown 走査の上限深さに到達しました（16 階層）: RAG_SCAN_MAX_DEPTH で引き上げられます",
        ] {
            assert_eq!(
                classify_error_message(message),
                ErrorKind::Validation,
                "message: {message}"
            );
        }
    }

    #[test]
    fn classify_user_input_failures_as_validation() {
        for message in [
            "/tmp/bad.json is not valid JSON: expected ident at line 1 column 2",
            "unknown op: nope",
            "埋め込みベクトルの次元が一致しません; keyword search does not need embeddings",
        ] {
            assert_eq!(
                classify_error_message(message),
                ErrorKind::Validation,
                "message: {message}"
            );
        }
    }

    #[test]
    fn classify_already_exists_as_validation() {
        for message in [
            ".env already exists; pass --force to overwrite",
            "/tmp/qrels.json already exists; pass --force to overwrite",
        ] {
            assert_eq!(
                classify_error_message(message),
                ErrorKind::Validation,
                "message: {message}"
            );
        }
        // 別プロセス実行中は「待てば通る」ので busy（再試行可能）。
        let busy = classify_error_message("another ingest seems to be running for collection 'x'");
        assert_eq!(busy, ErrorKind::Busy);
        assert!(busy.is_retryable());
    }

    #[test]
    fn classify_japanese_connection_messages() {
        use ErrorKind::*;
        assert_eq!(
            classify_error_message("Qdrant への接続に失敗しました (connection error: x)"),
            Connection
        );
        assert!(classify_error_message("llama-server への接続に失敗しました").is_retryable());
        assert_eq!(
            classify_error_message("リクエストがタイムアウトしました"),
            Timeout
        );
        // コーパス不在などの設定誤りは validation（非 retryable）。
        assert_eq!(
            classify_error_message("corpus directory not found; set --corpus-dir"),
            Validation
        );
    }

    #[test]
    fn classify_cloud_http_status() {
        use ErrorKind::*;
        // 認証系は再試行しない
        assert_eq!(classify_error_message("cloud embeddings HTTP 401"), Auth);
        assert_eq!(classify_error_message("cloud chat HTTP 403"), Auth);
        // レート制限・サーバエラー・タイムアウトは再試行する
        for status in [408, 429, 500, 502, 503, 504] {
            let message = format!("cloud embeddings HTTP {status}");
            assert_eq!(
                classify_error_message(&message),
                Connection,
                "status {status}"
            );
            assert!(
                classify_error_message(&message).is_retryable(),
                "status {status}"
            );
        }
        // 4xx のうち再試行しても無駄なものは Unknown のまま（誤って retryable にしない）
        assert_eq!(classify_error_message("cloud embeddings HTTP 400"), Unknown);
        assert!(!classify_error_message("cloud embeddings HTTP 400").is_retryable());
    }

    #[test]
    fn classify_error_message_covers_all_kinds() {
        use ErrorKind::*;
        assert_eq!(classify_error_message("request timed out"), Timeout);
        assert_eq!(classify_error_message("request timeout after 60s"), Timeout);
        assert_eq!(classify_error_message("connection refused"), Connection);
        assert_eq!(classify_error_message("HTTP connection error"), Connection);
        assert_eq!(classify_error_message("401 unauthorized"), Auth);
        assert_eq!(classify_error_message("invalid api key"), Auth);
        assert_eq!(
            classify_error_message("invalid cloud embeddings response"),
            InvalidResponse
        );
        assert_eq!(
            classify_error_message("failed to parse JSON"),
            InvalidResponse
        );
        assert_eq!(
            classify_error_message("unknown search mode: bogus"),
            Validation
        );
        assert_eq!(
            classify_error_message("overlap must be smaller than chunk_size"),
            Validation
        );
        assert_eq!(classify_error_message("unexpected failure"), Unknown);
    }

    #[test]
    fn error_kind_code_and_retryable_flags_are_stable() {
        assert_eq!(ErrorKind::Timeout.code(), "timeout");
        assert_eq!(ErrorKind::Connection.code(), "connection");
        assert_eq!(ErrorKind::Auth.code(), "auth");
        assert_eq!(ErrorKind::InvalidResponse.code(), "invalid_response");
        assert_eq!(ErrorKind::Validation.code(), "validation");
        assert_eq!(ErrorKind::Unknown.code(), "unknown");

        assert!(ErrorKind::Timeout.is_retryable());
        assert!(ErrorKind::Connection.is_retryable());
        assert!(ErrorKind::InvalidResponse.is_retryable());
        assert!(!ErrorKind::Auth.is_retryable());
        assert!(!ErrorKind::Validation.is_retryable());
        assert!(!ErrorKind::Unknown.is_retryable());
    }

    #[test]
    fn eval_results_gate_accepts_valid_artifacts() {
        let evaluate = r#"{
            "generated_at":"2026-11-26T00:00:00Z",
            "schema_version":1,"qrels_schema_version":1,"qrels_label":"qrels.json",
            "collection":"c","embed_model":"m","summary":{},"results":[]
        }"#;
        let cloud = r#"{
            "generated_at":"2026-11-26T00:00:00+00:00",
            "model":"m","corpus":"c","qrels_label":"qrels.json",
            "chunk_size":512,"summary":{},"results":[],"notes":[]
        }"#;
        let files = vec![
            ("eval-results.json".to_string(), evaluate.to_string()),
            (
                "eval-results-cloud-subset.json".to_string(),
                cloud.to_string(),
            ),
        ];
        let report = check_eval_results(&files);
        assert!(report.ok);
        assert_eq!(report.checked, 2);
        assert_eq!(report.failed, 0);
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn eval_results_gate_allows_new_error_classification_keys() {
        // error_code / retryable / attempts は禁止キーではない。
        let json = r#"{
            "generated_at":"2026-11-26T00:00:00Z",
            "schema_version":1,"qrels_schema_version":1,"qrels_label":"q",
            "collection":"c","embed_model":"m","summary":{},
            "results":[{
                "id":"q0",
                "errors":[{
                    "stage":"dense","mode":"hybrid","type":"Error",
                    "message":"request timed out",
                    "error_code":"timeout","retryable":true,"attempts":0
                }]
            }]
        }"#;
        let files = vec![("eval-results.json".to_string(), json.to_string())];
        let report = check_eval_results(&files);
        assert!(report.ok, "diagnostics: {:?}", report.diagnostics);
        assert_eq!(report.failed, 0);
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn eval_results_gate_rejects_forbidden_keys_without_values() {
        let json = r#"{
            "generated_at":"2026-11-26T00:00:00Z",
            "schema_version":1,"qrels_schema_version":1,"qrels_label":"q",
            "collection":"c","embed_model":"m","summary":{},
            "results":[{"id":"q0","answer":"SECRET_VALUE"}],
            "rerank_reply":"ANOTHER_SECRET"
        }"#;
        let files = vec![("eval-results.json".to_string(), json.to_string())];
        let report = check_eval_results(&files);
        assert!(!report.ok);
        let joined = report.diagnostics.join("\n");
        assert!(joined.contains("eval-results.json"));
        assert!(joined.contains("answer"));
        assert!(joined.contains("rerank_reply"));
        assert!(!joined.contains("SECRET_VALUE"));
        assert!(!joined.contains("ANOTHER_SECRET"));
    }

    #[test]
    fn eval_results_gate_requires_offset_on_cloud_generated_at() {
        let json = r#"{
            "generated_at":"2026-11-26T00:00:00",
            "model":"m","corpus":"c","qrels_label":"q",
            "chunk_size":512,"summary":{},"results":[],"notes":[]
        }"#;
        let files = vec![("eval-results-cloud-full.json".to_string(), json.to_string())];
        let report = check_eval_results(&files);
        assert!(!report.ok);
        assert!(report
            .diagnostics
            .iter()
            .any(|line| { line.contains("generated_at requires RFC3339 UTC") }));
    }

    #[test]
    fn eval_results_gate_checks_forbidden_keys_on_non_cloud_artifacts() {
        let json = r#"{
            "generated_at":"2026-11-26T00:00:00Z",
            "schema_version":1,"qrels_schema_version":1,"qrels_label":"q",
            "collection":"c","embed_model":"m","summary":{},
            "results":[{"rerank_candidates":["SECRET_VALUE"]}]
        }"#;
        let files = vec![("eval-results-custom.json".to_string(), json.to_string())];
        let report = check_eval_results(&files);
        assert!(!report.ok);
        let joined = report.diagnostics.join("\n");
        assert!(joined.contains("eval-results-custom.json"));
        assert!(joined.contains("rerank_candidates"));
        assert!(!joined.contains("SECRET_VALUE"));
    }

    /// `summary` 配下に `wrappers` 段の入れ子を置き、最内側に `answer` を持つ成果物。
    fn artifact_with_nested_answer(wrappers: usize) -> String {
        let mut nested = r#"{"answer":"SECRET_VALUE"}"#.to_string();
        for _ in 0..wrappers {
            nested = format!("{{\"n\":{nested}}}");
        }
        format!(
            r#"{{"generated_at":"2026-11-26T00:00:00Z","schema_version":1,"qrels_schema_version":1,"qrels_label":"q","collection":"c","embed_model":"m","summary":{nested},"results":[]}}"#
        )
    }

    /// `results` の `at_index` 番目（0-based）だけに `answer` を持つ成果物。
    fn artifact_with_results_answer(at_index: usize) -> String {
        let entries: Vec<String> = (0..=1001)
            .map(|index| {
                if index == at_index {
                    r#"{"id":"q","answer":"SECRET_VALUE"}"#.to_string()
                } else {
                    r#"{"id":"q"}"#.to_string()
                }
            })
            .collect();
        format!(
            r#"{{"generated_at":"2026-11-26T00:00:00Z","schema_version":1,"qrels_schema_version":1,"qrels_label":"q","collection":"c","embed_model":"m","summary":{{}},"results":[{}]}}"#,
            entries.join(",")
        )
    }

    #[test]
    fn eval_results_gate_requires_offset_on_non_cloud_generated_at() {
        let json = r#"{
            "generated_at":"2026-11-26T00:00:00",
            "schema_version":1,"qrels_schema_version":1,"qrels_label":"q",
            "collection":"c","embed_model":"m","summary":{},"results":[]
        }"#;
        let files = vec![("eval-results-baseline.json".to_string(), json.to_string())];
        let report = check_eval_results(&files);
        assert!(!report.ok);
        assert!(report
            .diagnostics
            .iter()
            .any(|line| { line.contains("generated_at requires RFC3339 UTC") }));
    }

    #[test]
    fn eval_results_gate_accepts_utc_offset_on_non_cloud_generated_at() {
        let json = r#"{
            "generated_at":"2026-11-26T00:00:00+00:00",
            "schema_version":1,"qrels_schema_version":1,"qrels_label":"q",
            "collection":"c","embed_model":"m","summary":{},"results":[]
        }"#;
        let files = vec![(
            "eval-results-ruri-subset.json".to_string(),
            json.to_string(),
        )];
        let report = check_eval_results(&files);
        assert!(report.ok);
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn eval_results_gate_detects_nested_forbidden_key() {
        let files = vec![(
            "eval-results.json".to_string(),
            artifact_with_nested_answer(1),
        )];
        let report = check_eval_results(&files);
        assert!(!report.ok);
        let joined = report.diagnostics.join("\n");
        assert!(joined.contains("answer"));
        assert!(!joined.contains("SECRET_VALUE"));
    }

    #[test]
    fn eval_results_gate_depth_limit_stops_recursion() {
        // summary(深さ1) + 6 段 = 禁止キーのあるオブジェクトが深さ7 → 検出される。
        let within = vec![(
            "eval-results-baseline.json".to_string(),
            artifact_with_nested_answer(6),
        )];
        let within_report = check_eval_results(&within);
        assert!(!within_report.ok);
        assert!(within_report
            .diagnostics
            .iter()
            .any(|line| line.contains("answer")));

        // 7 段では深さ8 となり上限に達するため走査されない。
        // 黙って完了せず fail-close し、打ち切り理由のみを diagnostics に残す。
        let beyond = vec![(
            "eval-results-baseline.json".to_string(),
            artifact_with_nested_answer(7),
        )];
        let report = check_eval_results(&beyond);
        assert!(!report.ok);
        assert_eq!(report.failed, 1);
        let joined = report.diagnostics.join("\n");
        assert!(joined.contains("eval-results-baseline.json"));
        assert!(joined.contains("scan truncated"));
        assert!(!joined.contains("SECRET_VALUE"));
    }

    #[test]
    fn eval_results_gate_array_item_limit_stops_recursion() {
        // 先頭 1000 要素（index 0..=999）は走査される。
        let within = vec![(
            "eval-results.json".to_string(),
            artifact_with_results_answer(999),
        )];
        let within_report = check_eval_results(&within);
        assert!(!within_report.ok);
        assert!(within_report
            .diagnostics
            .iter()
            .any(|line| line.contains("answer")));

        // 1001 要素目（index 1000）は上限を超えるため走査されない。
        let beyond = vec![(
            "eval-results.json".to_string(),
            artifact_with_results_answer(1000),
        )];
        let report = check_eval_results(&beyond);
        assert!(!report.ok);
        assert_eq!(report.failed, 1);
        let joined = report.diagnostics.join("\n");
        assert!(joined.contains("eval-results.json"));
        assert!(joined.contains("scan truncated"));
        assert!(!joined.contains("SECRET_VALUE"));
    }

    #[test]
    fn eval_results_gate_accepts_artifact_within_scan_limits() {
        // 最内の葉は深さ7（上限未満）、results はちょうど 1000 要素（上限内）。
        let mut nested = r#"{"leaf":"ok"}"#.to_string();
        for _ in 0..5 {
            nested = format!("{{\"n\":{nested}}}");
        }
        let entries: Vec<String> = (0..1000)
            .map(|index| format!(r#"{{"id":"q{index}"}}"#))
            .collect();
        let json = format!(
            r#"{{"generated_at":"2026-11-26T00:00:00Z","schema_version":1,"qrels_schema_version":1,"qrels_label":"q","collection":"c","embed_model":"m","summary":{nested},"results":[{}]}}"#,
            entries.join(",")
        );
        let files = vec![("eval-results.json".to_string(), json)];
        let report = check_eval_results(&files);
        assert!(report.ok);
        assert_eq!(report.checked, 1);
        assert_eq!(report.failed, 0);
        assert!(report.diagnostics.is_empty());
        assert!(!report
            .diagnostics
            .iter()
            .any(|line| line.contains("scan truncated")));
    }

    #[test]
    fn rfc3339_utc_rejects_nonexistent_datetime() {
        assert!(!is_rfc3339_utc("2026-13-40T25:61:61Z"));
        assert!(!is_rfc3339_utc("2026-00-01T00:00:00Z"));
        assert!(!is_rfc3339_utc("2026-01-00T00:00:00Z"));
        assert!(!is_rfc3339_utc("2026-04-31T00:00:00Z"));
        assert!(!is_rfc3339_utc("2026-01-01T24:00:00Z"));
        assert!(!is_rfc3339_utc("2026-01-01T00:60:00Z"));
        assert!(!is_rfc3339_utc("2026-01-01T00:00:60Z"));
    }

    #[test]
    fn rfc3339_utc_rejects_unknown_offset_and_accepts_z_or_plus_zero() {
        assert!(!is_rfc3339_utc("2026-11-26T00:00:00-00:00"));
        assert!(is_rfc3339_utc("2026-11-26T00:00:00Z"));
        assert!(is_rfc3339_utc("2026-11-26T00:00:00+00:00"));
        assert!(is_rfc3339_utc("2026-11-26t00:00:00.123Z"));
    }

    #[test]
    fn rfc3339_utc_handles_leap_years() {
        assert!(is_rfc3339_utc("2024-02-29T12:34:56Z"));
        assert!(!is_rfc3339_utc("2025-02-29T12:34:56Z"));
        assert!(!is_rfc3339_utc("1900-02-29T12:34:56Z"));
        assert!(is_rfc3339_utc("2000-02-29T12:34:56Z"));
    }
}
