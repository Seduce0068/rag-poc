//! opencodeGO の OpenAI 互換 `/embeddings` / `/chat/completions` を呼ぶ blocking クライアント。
//!
//! secrecy に関する約束:
//! - API キー値は保持するが、エラー・ログ・`Debug` 出力には一切出さない。
//!   キーに言及する文言では `api_key_name`（環境変数名）のみを参照する。
//! - エラー文言に URL・レスポンス本文・入力テキストは含めない。
//!   HTTP エラーはステータスコードの数値のみを含める（reason phrase は使わない）。
//! - 429 / 500 / 502 / 503 / 504 のみ最大 3 回リトライ。
//!   Retry-After は 60 秒で cap し、解釈不能値も 60 秒待つ（fail-safe）。
//! - 接続先は https のみ。API キーを平文 HTTP へ送らない。
//! - chat リクエストだけに会話単位の `x-opencode-session` ヘッダを付与する。
//!   embed リクエストには付与しない。
//! - usage は有限数値と既知の billing_source 列挙値だけを保持し、
//!   生 usage はホワイトリストのキーのみを直近 1 リクエスト分だけ保持する。
//! - retry ログは op / attempt / status（または op / attempts）だけの固定文言で、
//!   URL・キー値・ヘッダ値・レスポンス本文・入力テキストは出さない。

use crate::config::Config;
use crate::{classify_error_message, ErrorKind};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::fmt;
use std::sync::Mutex;
use std::time::Duration;

const EMBEDDINGS_PATH: &str = "/embeddings";
const CHAT_PATH: &str = "/chat/completions";
const DEFAULT_TIMEOUT_SECS: f64 = 60.0;
const MIN_TIMEOUT_SECS: f64 = 1.0;
const MAX_TIMEOUT_SECS: f64 = 86_400.0;

/// POST ボディ。`dimensions` は指定されたときだけ現れる。
///
/// `Debug` を実装しないのは、入力テキストがデバッグ出力へ漏れるのを防ぐため。
#[derive(Serialize)]
struct EmbeddingRequest<'a> {
    model: &'a str,
    input: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    encoding_format: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_type: Option<&'a str>,
}

fn build_request_body<'a>(
    model: &'a str,
    texts: &'a [String],
    dimensions: Option<usize>,
    encoding_format: Option<&'a str>,
    input_type: Option<&'a str>,
) -> EmbeddingRequest<'a> {
    EmbeddingRequest {
        model,
        input: texts,
        dimensions,
        encoding_format,
        input_type,
    }
}

/// chat POST ボディ。`Debug` を実装しないのは message 本文を漏らさないため。
#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: &'a [Value],
    temperature: f64,
}

fn build_chat_body<'a>(model: &'a str, messages: &'a [Value], temperature: f64) -> ChatRequest<'a> {
    ChatRequest {
        model,
        messages,
        temperature,
    }
}

/// chat リクエストに付けるヘッダ名（埋め込みには付与しない）。
pub fn chat_header_name() -> &'static str {
    "x-opencode-session"
}

/// 応答本文を上限(4MiB)つきで読み、JSON としてパースする。
fn read_json_limited(response: reqwest::blocking::Response) -> Result<Value, String> {
    use std::io::Read as _;
    let mut buf = Vec::new();
    response
        .take(4_194_305)
        .read_to_end(&mut buf)
        .map_err(|_| "cloud 応答の読み取りに失敗しました".to_string())?;
    if buf.len() > 4_194_304 {
        return Err("cloud 応答が大きすぎます".to_string());
    }
    serde_json::from_slice(&buf).map_err(|_| "invalid cloud response".to_string())
}

/// `choices[0].message.content` を取り出す。欠損時は本文をエコーしない固定文言。
fn parse_chat_content(payload: &Value) -> Result<String, String> {
    let content = payload
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(Value::as_str)
        .ok_or_else(|| "chat response has no message content".to_string())?;
    Ok(content.to_string())
}

/// 数値列を検証して `f64` ベクトルに確定させる（空・次元不一致・非有限数を拒否）。
fn validate_finite_vector(
    values: Vec<f64>,
    expected_dim: Option<usize>,
) -> Result<Vec<f64>, String> {
    if values.is_empty() {
        return Err("embedding vector is empty".to_string());
    }
    if expected_dim.is_some_and(|dim| values.len() != dim) {
        return Err("embedding dimension mismatch".to_string());
    }
    if values.iter().any(|value| !value.is_finite()) {
        return Err("embedding vector contains a non-finite value".to_string());
    }
    Ok(values)
}

/// 標準 Base64 をデコードする（空白は無視、`=` パディング対応）。
fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut filtered = Vec::with_capacity(input.len());
    for byte in input.bytes() {
        if byte == b' ' || byte == b'\n' || byte == b'\r' || byte == b'\t' {
            continue;
        }
        filtered.push(byte);
    }
    if filtered.is_empty() {
        return Ok(Vec::new());
    }
    let pad_count = filtered.iter().rev().take_while(|&&b| b == b'=').count();
    if pad_count > 2 {
        return Err("invalid base64 padding".to_string());
    }
    if filtered.len() % 4 == 1 {
        return Err("invalid base64 length".to_string());
    }
    let mut padded = filtered.clone();
    while padded.len() % 4 != 0 {
        padded.push(b'=');
    }

    fn value(byte: u8) -> Result<u32, String> {
        match byte {
            b'A'..=b'Z' => Ok((byte - b'A') as u32),
            b'a'..=b'z' => Ok((byte - b'a' + 26) as u32),
            b'0'..=b'9' => Ok((byte - b'0' + 52) as u32),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("invalid base64 character".to_string()),
        }
    }

    let mut output = Vec::with_capacity(padded.len() * 3 / 4);
    for chunk in padded.chunks(4) {
        let c0 = value(chunk[0])?;
        let c1 = value(chunk[1])?;
        let (c2, pad2) = if chunk[2] == b'=' {
            (0u32, true)
        } else {
            (value(chunk[2])?, false)
        };
        let (c3, pad3) = if chunk[3] == b'=' {
            (0u32, true)
        } else {
            (value(chunk[3])?, false)
        };
        if pad2 && !pad3 {
            return Err("invalid base64 padding".to_string());
        }
        output.push(((c0 << 2) | (c1 >> 4)) as u8);
        if !pad2 {
            output.push((((c1 & 0x0f) << 4) | (c2 >> 2)) as u8);
        }
        if !pad3 {
            output.push((((c2 & 0x03) << 6) | c3) as u8);
        }
    }
    Ok(output)
}

/// `data[].embedding` を `data[].index` に従って入力順へ並べ替えて取り出す純粋ロジック。
///
/// - `data[].index` が全件省略されている場合は従来どおり配列順を採用する
///   （OpenAI 互換で index を返さない実装への互換性のため）。
/// - 一部だけ index がある場合は拒否する。
/// - index がある場合は 0..expected_count の整数がちょうど 1 回ずつ現れることを検証し、
///   検証後に index 順へ並べ替える。
///
/// エラー文言には `payload` の内容を一切含めない。
fn parse_embeddings(
    payload: &Value,
    expected_count: usize,
    expected_dim: Option<usize>,
) -> Result<Vec<Vec<f64>>, String> {
    let data = payload
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "embeddings response has no data array".to_string())?;
    if data.is_empty() {
        return Err("embeddings response has an empty data array".to_string());
    }
    if data.len() != expected_count {
        return Err("embeddings response count mismatch".to_string());
    }

    // `index` は省略され得る。実測では Gemini が先頭のみ省略するため、
    // 省略された位置は配列順で補い、重複・範囲外・非整数は拒否する。
    // 補完後に重複する場合（例: 0 番目が index 1 で 1 番目が省略）は曖昧なので拒否する。
    let mut indices = Vec::with_capacity(data.len());
    for (position, item) in data.iter().enumerate() {
        let index = match item.get("index") {
            None | Some(Value::Null) => position,
            Some(Value::Number(number)) => number
                .as_i64()
                .ok_or_else(|| "embedding index is not an integer".to_string())?
                .try_into()
                .map_err(|_| "embedding index is out of range".to_string())?,
            Some(_) => return Err("embedding index is not an integer".to_string()),
        };
        if index >= expected_count {
            return Err("embedding index is out of range".to_string());
        }
        indices.push(index);
    }
    let mut seen = vec![false; expected_count];
    for &index in &indices {
        if seen[index] {
            return Err("duplicate embedding index".to_string());
        }
        seen[index] = true;
    }

    // ベクトル検証は従来どおり維持し、index 順へ並べ替える。
    let mut vectors = vec![Vec::new(); data.len()];
    for (position, item) in data.iter().enumerate() {
        let embedding = item
            .get("embedding")
            .ok_or_else(|| format!("embedding at index {position} is missing"))?;
        let mut numbers = Vec::new();
        match embedding {
            Value::Array(values) => {
                for value in values {
                    let number = value.as_f64().ok_or_else(|| {
                        format!("embedding at index {position} has a non-numeric value")
                    })?;
                    numbers.push(number);
                }
            }
            Value::String(encoded) => {
                let bytes = decode_base64(encoded)
                    .map_err(|_| format!("embedding at index {position} is invalid base64"))?;
                let (chunks, remainder) = bytes.as_chunks::<4>();
                if !remainder.is_empty() {
                    return Err(format!(
                        "embedding at index {position} has invalid base64 length"
                    ));
                }
                for array in chunks {
                    numbers.push(f32::from_le_bytes(*array) as f64);
                }
            }
            _ => {
                return Err(format!(
                    "embedding at index {position} is missing or not an array"
                ))
            }
        }
        let vector = validate_finite_vector(numbers, expected_dim)
            .map_err(|error| format!("embedding at index {position}: {error}"))?;
        vectors[indices[position]] = vector;
    }
    Ok(vectors)
}

/// 設定値を安全な `Duration` に丸める（NaN / 負 / 無限大でも panic しない）。
fn request_timeout(secs: f64) -> Duration {
    let secs = if secs.is_finite() && secs >= MIN_TIMEOUT_SECS {
        secs.min(MAX_TIMEOUT_SECS)
    } else {
        DEFAULT_TIMEOUT_SECS
    };
    Duration::from_secs_f64(secs)
}

/// ベース URL は `trim_end_matches('/')` 後にパスを付与する。
/// base_url 側に `/v1` が含まれるため、ここでは `/v1` を足さない。
fn embeddings_endpoint(base_url: &str) -> String {
    format!("{}{EMBEDDINGS_PATH}", base_url.trim_end_matches('/'))
}

fn chat_endpoint(base_url: &str) -> String {
    format!("{}{CHAT_PATH}", base_url.trim_end_matches('/'))
}

/// 再試行回数（総試行回数は 1 + この値）。
const RETRY_TOTAL: usize = 3;
/// backoff の基数（秒）。連続失敗 n 回目は `0.5 * 2^(n-1)` 秒。
const RETRY_BACKOFF_SECS: f64 = 0.5;
/// 再試行対象の HTTP ステータス。
const RETRY_STATUSES: [u16; 5] = [429, 500, 502, 503, 504];
/// Retry-After の上限（秒）。無限待ちを避ける。
const MAX_RETRY_AFTER_SECS: u64 = 60;

/// 埋め込み失敗のユーザー向け文言。応答本文は出さず、対処だけを案内する。
///
/// 422 はプロバイダの内容安全性フィルタで拒否された場合が多い（実測: NVIDIA NIM）。
pub fn embed_failure_message(status: u16) -> String {
    if status == 422 {
        return "cloud embeddings rejected (HTTP 422, often content safety screening); remove or rewrite the offending chunk, or use another embedding model".to_string();
    }
    format!("cloud embeddings HTTP {status}")
}

/// 失敗回数に応じた待ち時間（指数バックオフ + ジッタ）。
///
/// ジッタはスレッド間の同期崩れを避けるため時刻と単調カウンタから作る。
pub fn retry_backoff(failure_count: usize) -> Duration {
    // ジッタ用の非決定的シード。rand は使わず、時刻ナノ秒 + 単調カウンタで分散させる。
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let seed = nanos ^ counter.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let random = (seed as f64) / (u64::MAX as f64);
    retry_backoff_with_jitter(failure_count, random)
}

/// `random` (0.0..=1.0 を想定) を ±20% のジッタへ写像して適用する純粋ヘルパー。
/// 境界値を渡せば決定的に下限/上限を検証できる。
pub fn retry_backoff_with_jitter(failure_count: usize, random: f64) -> Duration {
    let exponent = failure_count.saturating_sub(1).min(16) as u32;
    let base = RETRY_BACKOFF_SECS * 2f64.powi(exponent as i32);
    let jitter = random.clamp(0.0, 1.0) * 0.4 - 0.2;
    let secs = (base * (1.0 + jitter)).clamp(0.0, MAX_RETRY_AFTER_SECS as f64);
    Duration::from_secs_f64(secs)
}

/// Retry-After の秒数だけを解釈する（HTTP-date は無視して backoff を使う）。
pub fn retry_after(value: &str) -> Option<Duration> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .map(|secs| Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS)))
}

/// retry ログの op 定数。固定文字列のみを使い、入力値を文字列として受け取らない。
const OP_EMBED: &str = "embed";
const OP_CHAT: &str = "chat";

/// 失敗 1 回の retry ログ文言を組み立てる純粋関数。
///
/// `attempt` は 1..=RETRY_TOTAL、`status` は HTTP ステータス番号、
/// 接続失敗なら 0。URL・キー・ヘッダ・本文・入力テキストは引数に取らない。
fn retry_log_line(op: &'static str, attempt: usize, status: u16) -> String {
    format!("[warn] cloud retry: op={op} attempt={attempt} status={status}")
}

/// 最終成功時の recovery ログ文言を組み立てる純粋関数。
fn retry_recovered_log_line(op: &'static str, total_attempts: usize) -> String {
    format!("[info] cloud retry recovered: op={op} attempts={total_attempts}")
}

/// `start` 位置に URL スキーム（`scheme://`）が始まるかを判定する。
///
/// スキーム名は RFC 3986 の `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`。
/// `mailto:` のような `//` を伴わない形式は対象にしない（誤マスクを避ける）。
fn url_scheme_starts_at(text: &str, start: usize) -> bool {
    let bytes = text.as_bytes();
    if !bytes
        .get(start)
        .is_some_and(|byte| byte.is_ascii_alphabetic())
    {
        return false;
    }
    let mut end = start + 1;
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric()
            || bytes[end] == b'+'
            || bytes[end] == b'-'
            || bytes[end] == b'.')
    {
        end += 1;
    }
    bytes.get(end) == Some(&b':')
        && bytes.get(end + 1) == Some(&b'/')
        && bytes.get(end + 2) == Some(&b'/')
}

/// `text` 内で最初に現れる絶対パス（`/` 始まり）または URL スキームの開始位置を返す。
fn next_url_or_path_start(text: &str) -> Option<usize> {
    for (offset, ch) in text.char_indices() {
        if ch == '/' || url_scheme_starts_at(text, offset) {
            return Some(offset);
        }
    }
    None
}

/// URL（全スキーム）/ 絶対パス（`/` 始まり）を `<masked>` へ置換する。
///
/// 既に `<masked>` が入っていても再マスクはしない（冪等）。
fn mask_urls_and_paths(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let Some(start) = next_url_or_path_start(rest) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str("<masked>");
        let after = &rest[start..];
        let end = after
            .char_indices()
            .take_while(|(_, ch)| !ch.is_whitespace() && *ch != ',' && *ch != ';' && *ch != '"')
            .map(|(index, ch)| index + ch.len_utf8())
            .last()
            .unwrap_or(0);
        rest = &after[end..];
    }
    out
}

/// `bearer` の ASCII 大小文字を区別せず一致させ、続く半角スペース/タブを消費する。
/// 改行は別行として扱うため、ここでは行頭から行末までのスライスだけを見る。
fn bearer_prefix_len(line: &str) -> Option<usize> {
    const SCHEME: &[u8; 6] = b"bearer";
    let bytes = line.as_bytes();
    if bytes.len() < SCHEME.len() {
        return None;
    }
    if !bytes[..SCHEME.len()]
        .iter()
        .zip(SCHEME)
        .all(|(actual, expected)| actual.eq_ignore_ascii_case(expected))
    {
        return None;
    }
    let mut end = SCHEME.len();
    while end < bytes.len() && (bytes[end] == b' ' || bytes[end] == b'\t') {
        end += 1;
    }
    // 区切りが 1 個も無ければトークンが存在しない。
    (end > SCHEME.len()).then_some(end)
}

/// `sk-` がトークン境界にあり、直後にトークン文字が続くときだけ成立する。
fn sk_prefix_len(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if start > 0 {
        let previous = bytes[start - 1];
        if previous.is_ascii_alphanumeric() || previous == b'_' || previous == b'-' {
            return None;
        }
    }
    let after = &text[start + 3..];
    let has_token_char = after.bytes().next().is_some_and(|byte| {
        byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b'.'
    });
    has_token_char.then_some(3)
}

/// 行内で最初に一致したマスク対象の開始位置と、消費すべき prefix 長を返す。
fn next_mask_hit(text: &str) -> Option<(usize, usize)> {
    let mut line_start = 0usize;
    while line_start <= text.len() {
        let line_end = text[line_start..]
            .find('\n')
            .map(|offset| line_start + offset)
            .unwrap_or(text.len());
        let line = &text[line_start..line_end];

        let mut best: Option<(usize, usize)> = None;
        for (offset, _) in line.char_indices() {
            let absolute = line_start + offset;
            let hit = bearer_prefix_len(&line[offset..]).map(|len| (absolute, len));
            let hit = hit.or_else(|| {
                line[offset..]
                    .strip_prefix("sk-")
                    .and_then(|_| sk_prefix_len(text, absolute).map(|len| (absolute, len)))
            });
            if let Some((start, len)) = hit {
                best = Some((start, len));
                break;
            }
        }
        if best.is_some() {
            return best;
        }
        if line_end == text.len() {
            break;
        }
        line_start = line_end + 1;
    }
    None
}

/// エラー文言に埋め込まれうる Bearer トークン / `sk-` トークンを落とす簡易マスク。
/// 実際の秘密情報はコードに置かない（テストもダミー文字列のみ）。
pub fn mask_error_message(message: &str) -> String {
    mask_error_message_with_key(message, None)
}

/// 送信失敗を原因別に分類し、次に取る行動を添える（秘密は含めない）。
fn send_failure_message(operation: &str, error: &reqwest::Error) -> String {
    let (cause, next) = if error.is_timeout() {
        (
            "timed out",
            "retry, or raise RAG_CLOUD_TIMEOUT_SECS if the model is slow",
        )
    } else if error.is_connect() {
        (
            // 分類器が再試行可能な接続障害として認識できる語にする。
            "connection error: could not connect",
            "check network access and RAG_CLOUD_BASE_URL, then retry",
        )
    } else {
        (
            "connection error: request failed",
            "check RAG_CLOUD_BASE_URL and retry",
        )
    };
    format!("cloud {operation} {cause}: {next}")
}

/// 設定済み API キーの実値も伏せる版（呼び出し側がキーを知っている場合に使う）。
pub fn mask_error_message_with_key(message: &str, api_key: Option<&str>) -> String {
    let message = mask_urls_and_paths(message);
    // 既知の秘密は完全一致で伏せる（Bearer/sk- のパターンに当たらない鍵もあるため）。
    let message = match api_key {
        Some(key) if key.len() >= 8 => message.replace(key, "<masked>"),
        _ => message,
    };
    let mut out = String::with_capacity(message.len());
    let mut rest = &message[..];
    while !rest.is_empty() {
        let Some((start, prefix_len)) = next_mask_hit(rest) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str("<masked>");
        let after = &rest[start + prefix_len..];
        let token_len = after
            .char_indices()
            .take_while(|(_, ch)| !ch.is_whitespace() && *ch != ',' && *ch != ';' && *ch != '"')
            .map(|(index, ch)| index + ch.len_utf8())
            .last()
            .unwrap_or(0);
        rest = &after[token_len..];
    }
    out
}

/// 直近の embed / chat の試行回数と障害分類のスナップショット。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CallSnapshot {
    attempts: u32,
    error_kind: ErrorKind,
}

impl Default for CallSnapshot {
    fn default() -> Self {
        Self {
            attempts: 0,
            error_kind: ErrorKind::Unknown,
        }
    }
}

/// 呼び出しの最終結果。成功は `Unknown`、失敗は分類済み `ErrorKind` を記録する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallOutcome {
    Success,
    Failure(ErrorKind),
}

/// 1 回の試行を記録した状態を返す純粋関数（失敗時も `attempts` は落とさない）。
fn with_attempt(current: CallSnapshot) -> CallSnapshot {
    CallSnapshot {
        attempts: current.attempts.saturating_add(1),
        error_kind: current.error_kind,
    }
}

/// 最終結果を記録した状態を返す純粋関数。成功時は `Unknown` に戻す。
fn with_outcome(current: CallSnapshot, outcome: CallOutcome) -> CallSnapshot {
    let error_kind = match outcome {
        CallOutcome::Success => ErrorKind::Unknown,
        CallOutcome::Failure(kind) => kind,
    };
    CallSnapshot {
        attempts: current.attempts,
        error_kind,
    }
}

/// 呼び出し状態。`&self` から更新できるよう内部を `Mutex` にしている。
#[derive(Debug)]
struct CallState {
    inner: Mutex<CallSnapshot>,
}

impl Default for CallState {
    fn default() -> Self {
        Self {
            inner: Mutex::new(CallSnapshot::default()),
        }
    }
}

impl CallState {
    fn new() -> Self {
        Self::default()
    }

    fn snapshot(&self) -> std::sync::MutexGuard<'_, CallSnapshot> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn update(&self, change: impl FnOnce(CallSnapshot) -> CallSnapshot) {
        let mut snapshot = self.snapshot();
        *snapshot = change(*snapshot);
    }

    /// 呼び出し開始時に状態を初期値へ戻す。
    fn begin(&self) {
        *self.snapshot() = CallSnapshot::default();
    }

    fn note_attempt(&self) {
        self.update(with_attempt);
    }

    fn note_outcome(&self, outcome: CallOutcome) {
        self.update(|snapshot| with_outcome(snapshot, outcome));
    }

    fn read(&self) -> CallSnapshot {
        *self.snapshot()
    }

    /// HTTP なしで公開 getter を検証するためのテスト専用 setter。
    #[cfg(test)]
    fn set(&self, snapshot: CallSnapshot) {
        *self.snapshot() = snapshot;
    }
}

/// `billing_source` の既知列挙値。これ以外の文字列は破棄する。
const BILLING_SOURCES: [&str; 5] = ["free", "balance", "go", "go-plus", "byok"];

/// usage の蓄積状態。実レスポンスの値ではなく有限数値だけを保持する。
#[derive(Debug, Default)]
struct UsageSnapshot {
    prompt_tokens: f64,
    completion_tokens: f64,
    total_tokens: f64,
    cost: f64,
    cost_usd: f64,
    allowance: f64,
    list_cost: f64,
    billing_source: Option<String>,
    last_raw: Option<Value>,
}

/// chat / embed の使用量。`&self` から更新できるよう内部を `Mutex` にしている
/// （`CloudClient::usage()` が `&Usage` を返す契約を満たすため）。
#[derive(Debug, Default)]
pub struct Usage {
    inner: Mutex<UsageSnapshot>,
}

impl Usage {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(UsageSnapshot::default()),
        }
    }

    fn snapshot(&self) -> std::sync::MutexGuard<'_, UsageSnapshot> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn reset(&mut self) {
        *self.snapshot() = UsageSnapshot::default();
    }

    /// 呼び出し開始時に `&self` から状態をクリアする。
    fn begin_request(&self) {
        *self.snapshot() = UsageSnapshot::default();
    }

    /// 安全に公開できる加算済み usage。未知キー・非有限値は一切含まない。
    ///
    /// `billing_source` は既知値があるときだけ現れる。
    pub fn safe(&self) -> Value {
        let snapshot = self.snapshot();
        let mut out = Map::new();
        for (key, number) in [
            ("prompt_tokens", snapshot.prompt_tokens),
            ("completion_tokens", snapshot.completion_tokens),
            ("total_tokens", snapshot.total_tokens),
            ("cost", snapshot.cost),
            ("cost_usd", snapshot.cost_usd),
            ("allowance", snapshot.allowance),
            ("list_cost", snapshot.list_cost),
        ] {
            if number.is_finite() {
                out.insert(key.to_string(), json!(number));
            }
        }
        if let Some(source) = &snapshot.billing_source {
            if BILLING_SOURCES.contains(&source.as_str()) {
                out.insert("billing_source".to_string(), json!(source));
            }
        }
        Value::Object(out)
    }

    /// 加算済み usage。`safe()` と同じホワイトリスト内容を返す（後方互換）。
    #[cfg(test)]
    pub(crate) fn last(&self) -> Value {
        self.safe()
    }

    /// 直近 1 リクエスト分のホワイトリスト済み生 usage。
    #[cfg(test)]
    pub(crate) fn last_raw(&self) -> Option<Value> {
        self.snapshot().last_raw.clone()
    }

    fn accumulate(&self, value: &Value) {
        let mut snapshot = self.snapshot();
        if let Some(number) = top_number(value, "prompt_tokens") {
            snapshot.prompt_tokens += number;
        }
        if let Some(number) = top_number(value, "completion_tokens") {
            snapshot.completion_tokens += number;
        }
        if let Some(number) = top_number(value, "total_tokens") {
            snapshot.total_tokens += number;
        }
        if let Some(number) = top_number(value, "cost") {
            snapshot.cost += number;
        }
        if let Some(number) = top_number(value, "cost_usd") {
            snapshot.cost_usd += number;
        }
        if let Some(number) = special_number(value, "allowance") {
            snapshot.allowance += number;
        }
        if let Some(number) = special_number(value, "list_cost") {
            snapshot.list_cost += number;
        }
        if let Some(source) = billing_source(value) {
            snapshot.billing_source = Some(source.to_string());
        }
        snapshot.last_raw = Some(raw_usage(value));
    }
}

/// 公開 API の加算エントリポイント。`&mut Usage` を受け取る。
#[cfg(test)]
pub(crate) fn accumulate_usage(usage: &mut Usage, value: &Value) {
    usage.accumulate(value);
}

/// レスポンスの `usage` ラッパー（無ければルート）を返す。
fn usage_container(value: &Value) -> &Value {
    match value.get("usage") {
        Some(usage) if usage.is_object() => usage,
        _ => value,
    }
}

fn finite_number(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
}

fn top_number(value: &Value, key: &str) -> Option<f64> {
    finite_number(usage_container(value).get(key)).or_else(|| finite_number(value.get(key)))
}

fn opencode_field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    usage_container(value)
        .get("opencode")
        .and_then(|opencode| opencode.get(key))
        .or_else(|| value.get("opencode").and_then(|opencode| opencode.get(key)))
}

/// `opencode.allowance` / `opencode.list_cost` を優先し、平置きも許容する。
fn special_number(value: &Value, key: &str) -> Option<f64> {
    finite_number(opencode_field(value, key)).or_else(|| top_number(value, key))
}

fn billing_source(value: &Value) -> Option<&str> {
    let candidate = opencode_field(value, "billing_source")
        .or_else(|| usage_container(value).get("billing_source"))
        .or_else(|| value.get("billing_source"))
        .and_then(Value::as_str)?;
    BILLING_SOURCES.contains(&candidate).then_some(candidate)
}

/// 直近リクエストの生 usage をホワイトリストだけに絞る。
fn raw_usage(value: &Value) -> Value {
    let mut raw = Map::new();
    for key in [
        "prompt_tokens",
        "completion_tokens",
        "total_tokens",
        "cost",
        "cost_usd",
    ] {
        if let Some(number) = top_number(value, key) {
            raw.insert(key.to_string(), json!(number));
        }
    }
    for key in ["allowance", "list_cost"] {
        if let Some(number) = special_number(value, key) {
            raw.insert(key.to_string(), json!(number));
        }
    }
    if let Some(source) = billing_source(value) {
        raw.insert("billing_source".to_string(), json!(source));
    }
    Value::Object(raw)
}

/// opencodeGO の `/embeddings` と `/chat/completions` クライアント。フィールドはすべて private。
pub struct CloudClient {
    http: reqwest::blocking::Client,
    endpoint: String,
    chat_endpoint: String,
    model: String,
    chat_model: String,
    dimensions: Option<usize>,
    encoding_format: Option<String>,
    input_type_query: Option<String>,
    input_type_passage: Option<String>,
    chat_enabled: bool,
    chat_timeout: Duration,
    api_key: String,
    usage: Usage,
    call_state: CallState,
}

/// API キー値と接続先 URL を出力しないカスタム `Debug`。
impl fmt::Debug for CloudClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudClient")
            .field("model", &self.model)
            .field("chat_model", &self.chat_model)
            .field("dimensions", &self.dimensions)
            .field("encoding_format", &self.encoding_format)
            .field("input_type_query", &self.input_type_query)
            .field("input_type_passage", &self.input_type_passage)
            .field("chat_enabled", &self.chat_enabled)
            .field("usage", &self.usage)
            .field("last_attempts", &self.last_attempts())
            .field("last_error_kind", &self.last_error_kind())
            .field("api_key", &"<redacted>")
            .finish()
    }
}

impl CloudClient {
    /// 無効時は外部クライアントを一切生成せず即座にエラーを返す。
    pub fn from_config(config: &Config) -> Result<Self, String> {
        let cloud = &config.cloud;
        if !cloud.enabled {
            return Err("cloud is disabled".to_string());
        }

        // キー値はエラー文言に出さず、参照名（環境変数名）だけを使う。
        let api_key = cloud.api_key.as_deref().ok_or_else(|| {
            format!(
                "{} is required for cloud embeddings",
                cloud.api_key_name.unwrap_or("cloud API key")
            )
        })?;
        // endpoint は Config が検証済みで返す（URL の再検証は不要）。
        let endpoint = config.cloud_endpoint()?;
        if cloud.embed_model.is_empty() {
            return Err("RAG_CLOUD_EMBED_MODEL must be set explicitly".to_string());
        }

        let http = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(request_timeout(cloud.timeout_secs))
            .build()
            .map_err(|_| "failed to build cloud HTTP client".to_string())?;

        Ok(Self {
            http,
            endpoint: embeddings_endpoint(endpoint.url()),
            chat_endpoint: chat_endpoint(endpoint.url()),
            model: cloud.embed_model.clone(),
            chat_model: cloud.model.clone(),
            dimensions: config.cloud_embed_dimension(),
            encoding_format: cloud.encoding_format.clone(),
            input_type_query: cloud.input_type_query.clone(),
            input_type_passage: cloud.input_type_passage.clone(),
            chat_enabled: cloud.chat_enabled,
            chat_timeout: request_timeout(config.effective_answer_timeout()),
            api_key: api_key.to_string(),
            usage: Usage::new(),
            call_state: CallState::new(),
        })
    }

    /// 入力テキストを埋め込みベクトルへ変換し、入力順で返す。
    ///
    /// `reqwest::Error` の `Display` は URL を含む可能性があるため、そのまま
    /// エラー文言にせず固定文言へ変換する。レスポンス本文も一切保持しない。
    pub fn embed(
        &self,
        texts: &[String],
        input_type: Option<&str>,
    ) -> Result<Vec<Vec<f64>>, String> {
        self.usage.begin_request();
        self.call_state.begin();
        let result = self.embed_inner(texts, input_type);
        self.finish_call(result)
    }

    /// query 用 `input_type`（未設定なら `None`）。
    pub fn input_type_query(&self) -> Option<&str> {
        self.input_type_query.as_deref()
    }

    /// passage 用 `input_type`（未設定なら `None`）。
    pub fn input_type_passage(&self) -> Option<&str> {
        self.input_type_passage.as_deref()
    }

    fn embed_inner(
        &self,
        texts: &[String],
        input_type: Option<&str>,
    ) -> Result<Vec<Vec<f64>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }

        let body = build_request_body(
            &self.model,
            texts,
            self.dimensions,
            self.encoding_format.as_deref(),
            input_type,
        );
        let mut failures = 0usize;
        loop {
            self.call_state.note_attempt();
            let response = self
                .http
                .post(&self.endpoint)
                .bearer_auth(&self.api_key)
                .json(&body)
                .send()
                .map_err(|error| send_failure_message("embeddings", &error));

            let response = match response {
                Ok(response) => response,
                Err(err) => {
                    if failures >= RETRY_TOTAL {
                        return Err(err);
                    }
                    eprintln!("{}", retry_log_line(OP_EMBED, failures + 1, 0));
                    failures += 1;
                    std::thread::sleep(retry_backoff(failures));
                    continue;
                }
            };

            let status = response.status();
            if status.is_success() {
                let payload: Value = read_json_limited(response)
                    .map_err(|_| "invalid cloud embeddings response".to_string())?;
                let vectors = parse_embeddings(&payload, texts.len(), self.dimensions)?;
                self.usage.accumulate(&payload);
                if failures > 0 {
                    eprintln!("{}", retry_recovered_log_line(OP_EMBED, failures + 1));
                }
                return Ok(vectors);
            }

            let code = status.as_u16();
            if !RETRY_STATUSES.contains(&code) || failures >= RETRY_TOTAL {
                return Err(embed_failure_message(code));
            }
            eprintln!("{}", retry_log_line(OP_EMBED, failures + 1, code));
            let delay = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(retry_after)
                .unwrap_or_else(|| retry_backoff(failures + 1));
            failures += 1;
            std::thread::sleep(delay);
        }
    }

    /// chat 補完を呼び、先頭 choice の message.content を返す。
    ///
    /// `chat_enabled=false` なら HTTP を一切送らず即座にエラーを返す。
    /// ヘッダは bearer_auth / Content-Type: application/json /
    /// `x-opencode-session: session_id` の 3 つだけ。
    pub fn chat(
        &self,
        messages: &[serde_json::Value],
        temperature: f64,
        session_id: &str,
    ) -> Result<String, String> {
        self.usage.begin_request();
        self.call_state.begin();
        let result = self.chat_inner(messages, temperature, session_id);
        self.finish_call(result)
    }

    fn chat_inner(
        &self,
        messages: &[serde_json::Value],
        temperature: f64,
        session_id: &str,
    ) -> Result<String, String> {
        if !self.chat_enabled {
            return Err("cloud chat is disabled".to_string());
        }
        if session_id.is_empty()
            || session_id.len() > 128
            || !session_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err("invalid chat session id".to_string());
        }

        let body = build_chat_body(&self.chat_model, messages, temperature);
        let mut failures = 0usize;
        loop {
            self.call_state.note_attempt();
            let response = self
                .http
                .post(&self.chat_endpoint)
                .timeout(self.chat_timeout)
                .bearer_auth(&self.api_key)
                .header(
                    reqwest::header::CONTENT_TYPE,
                    reqwest::header::HeaderValue::from_static("application/json"),
                )
                .header(chat_header_name(), session_id)
                .json(&body)
                .send()
                .map_err(|error| {
                    mask_error_message_with_key(
                        &send_failure_message("chat", &error),
                        Some(self.api_key.as_str()),
                    )
                });

            let response = match response {
                Ok(response) => response,
                Err(err) => {
                    if failures >= RETRY_TOTAL {
                        return Err(err);
                    }
                    eprintln!("{}", retry_log_line(OP_CHAT, failures + 1, 0));
                    failures += 1;
                    std::thread::sleep(retry_backoff(failures));
                    continue;
                }
            };

            let status = response.status();
            if status.is_success() {
                let payload: Value = read_json_limited(response)
                    .map_err(|_| "invalid cloud chat response".to_string())?;
                let content = parse_chat_content(&payload)?;
                self.usage.accumulate(&payload);
                if failures > 0 {
                    eprintln!("{}", retry_recovered_log_line(OP_CHAT, failures + 1));
                }
                return Ok(content);
            }

            let code = status.as_u16();
            if !RETRY_STATUSES.contains(&code) || failures >= RETRY_TOTAL {
                return Err(mask_error_message_with_key(
                    &format!("cloud chat HTTP {code}"),
                    Some(self.api_key.as_str()),
                ));
            }
            eprintln!("{}", retry_log_line(OP_CHAT, failures + 1, code));
            let delay = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(retry_after)
                .unwrap_or_else(|| retry_backoff(failures + 1));
            failures += 1;
            std::thread::sleep(delay);
        }
    }

    /// 直近の結果を呼び出し状態へ記録する。成功は `Unknown`、失敗は固定文言から分類する。
    fn finish_call<T>(&self, result: Result<T, String>) -> Result<T, String> {
        let outcome = match &result {
            Ok(_) => CallOutcome::Success,
            Err(err) => CallOutcome::Failure(classify_error_message(err)),
        };
        self.call_state.note_outcome(outcome);
        result
    }

    /// 直近の embed / chat で実際に行った試行回数。未呼び出し時は 0。
    pub fn last_attempts(&self) -> u32 {
        self.call_state.read().attempts
    }

    /// 直近の障害分類。成功時・未呼び出し時は `ErrorKind::Unknown`。
    pub fn last_error_kind(&self) -> crate::ErrorKind {
        self.call_state.read().error_kind
    }

    /// 直近の chat / embed で蓄積した usage。
    #[cfg(test)]
    pub(crate) fn usage(&self) -> &Usage {
        &self.usage
    }

    /// 公開用の安全な usage スナップショット（ホワイトリスト済み数値のみ）。
    pub fn usage_snapshot(&self) -> Value {
        self.usage.safe()
    }
}

#[cfg(test)]
mod tests;
