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
                if bytes.len() % 4 != 0 {
                    return Err(format!(
                        "embedding at index {position} has invalid base64 length"
                    ));
                }
                for chunk in bytes.chunks_exact(4) {
                    let array: [u8; 4] = chunk.try_into().expect("chunk length checked");
                    numbers.push(f32::from_le_bytes(array) as f64);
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
mod tests {
    use super::*;
    use crate::config::{CloudConfig, Config};
    use std::path::PathBuf;

    /// ダミーキー文字列のみを使うテスト用設定（HTTP は一切送らない）。
    fn test_config() -> Config {
        Config {
            corpus_dir: PathBuf::from("docs"),
            collection: "c".to_string(),
            llama_server_url: "http://127.0.0.1:8090".to_string(),
            llama_chat_url: "http://127.0.0.1:8090".to_string(),
            qdrant_url: "http://127.0.0.1:6333".to_string(),
            allow_remote_endpoints: true,
            ingest_checkpoint: false,
            ingest_prune: true,
            keyword_ngram: false,
            chat_session_id: "ragcore-session".to_string(),
            allow_external_corpus: false,
            allowed_endpoint_hosts: vec!["example.invalid".to_string()],
            embed_model: "qwen2.5:3b".to_string(),
            chat_model: "qwen2.5:3b".to_string(),
            vector_size: 3,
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
                enabled: true,
                chat_enabled: false,
                base_url: "https://example.invalid/v1/".to_string(),
                embed_model: "embed-model".to_string(),
                embed_dimension: Some(3),
                model: "chat-model".to_string(),
                timeout_secs: 60.0,
                api_key: Some("dummy-test-key".to_string()),
                api_key_name: Some("DUMMY_KEY_ENV"),
                encoding_format: None,
                input_type_query: None,
                input_type_passage: None,
            },
        }
    }

    #[test]
    fn request_body_carries_input_type_only_when_set() {
        let texts = vec!["one".to_string()];

        let without =
            serde_json::to_value(build_request_body("m", &texts, None, None, None)).expect("json");
        assert!(without.get("input_type").is_none());

        let query =
            serde_json::to_value(build_request_body("m", &texts, None, None, Some("query")))
                .expect("json");
        assert_eq!(query["input_type"], json!("query"));

        let passage =
            serde_json::to_value(build_request_body("m", &texts, None, None, Some("passage")))
                .expect("json");
        assert_eq!(passage["input_type"], json!("passage"));
    }

    #[test]
    fn client_exposes_configured_input_types_per_role() {
        let client = CloudClient::from_config(&test_config()).expect("client");
        assert!(client.input_type_query().is_none());
        assert!(client.input_type_passage().is_none());
    }

    #[test]
    fn request_body_has_model_input_and_optional_dimensions() {
        let texts = vec!["first".to_string(), "second".to_string()];

        let with_dim = serde_json::to_value(build_request_body(
            "embed-model",
            &texts,
            Some(3),
            None,
            None,
        ))
        .expect("serializable request");
        let object = with_dim.as_object().expect("request is an object");
        assert_eq!(object.len(), 3);
        assert_eq!(
            object.get("model").and_then(Value::as_str),
            Some("embed-model")
        );
        let input = object
            .get("input")
            .and_then(Value::as_array)
            .expect("input array");
        assert_eq!(
            input.iter().map(|value| value.as_str()).collect::<Vec<_>>(),
            vec![Some("first"), Some("second")]
        );
        assert_eq!(object.get("dimensions").and_then(Value::as_u64), Some(3));
        assert!(!object.contains_key("x-opencode-session"));

        let without_dim =
            serde_json::to_value(build_request_body("embed-model", &texts, None, None, None))
                .expect("serializable request");
        let object = without_dim.as_object().expect("request is an object");
        assert_eq!(object.len(), 2);
        assert!(!object.contains_key("dimensions"));
        assert!(!object.contains_key("x-opencode-session"));
    }

    #[test]
    fn embeddings_endpoint_trims_trailing_slashes_without_adding_v1() {
        assert_eq!(
            embeddings_endpoint("https://example.invalid/v1///"),
            "https://example.invalid/v1/embeddings"
        );
        assert_eq!(
            embeddings_endpoint("https://example.invalid/v1"),
            "https://example.invalid/v1/embeddings"
        );
    }

    #[test]
    fn chat_header_name_is_x_opencode_session() {
        assert_eq!(chat_header_name(), "x-opencode-session");
    }

    #[test]
    fn chat_endpoint_trims_trailing_slashes_without_adding_v1() {
        assert_eq!(
            chat_endpoint("https://example.invalid/v1///"),
            "https://example.invalid/v1/chat/completions"
        );
        assert_eq!(
            chat_endpoint("https://example.invalid/v1"),
            "https://example.invalid/v1/chat/completions"
        );
    }

    #[test]
    fn chat_request_body_has_model_messages_and_temperature() {
        let messages = vec![json!({"role": "user", "content": "DUMMY_INPUT"})];
        let body = serde_json::to_value(build_chat_body("chat-model", &messages, 0.25))
            .expect("serializable chat request");
        let object = body.as_object().expect("chat request is an object");
        assert_eq!(object.len(), 3);
        assert_eq!(
            object.get("model").and_then(Value::as_str),
            Some("chat-model")
        );
        assert_eq!(
            object["messages"][0]["content"].as_str(),
            Some("DUMMY_INPUT")
        );
        assert_eq!(
            object.get("temperature").and_then(Value::as_f64),
            Some(0.25)
        );
        assert!(!object.contains_key(chat_header_name()));
    }

    #[test]
    fn chat_content_parse_uses_first_choice_and_fixed_error() {
        let payload = json!({
            "choices": [
                {"message": {"content": "DUMMY_ANSWER"}},
                {"message": {"content": "SECOND_ANSWER"}}
            ]
        });
        assert_eq!(
            parse_chat_content(&payload).expect("first content"),
            "DUMMY_ANSWER"
        );

        let missing = json!({"choices": [{"message": {}}], "note": "SECRET_BODY"});
        let error = parse_chat_content(&missing).unwrap_err();
        assert_eq!(error, "chat response has no message content");
        assert!(!error.contains("SECRET_BODY"));
    }

    #[test]
    fn disabled_chat_fails_immediately_without_secrets() {
        let config = test_config();
        let client = CloudClient::from_config(&config).expect("enabled cloud config");
        let messages = vec![json!({"role": "user", "content": "SECRET_INPUT"})];
        let error = client
            .chat(&messages, 0.0, "dummy-session")
            .expect_err("chat disabled");
        assert_eq!(error, "cloud chat is disabled");
        assert!(!error.contains("SECRET_INPUT"));
        assert!(!error.contains("example.invalid"));
        assert!(!error.contains("dummy-test-key"));
        assert_eq!(client.usage().last()["prompt_tokens"].as_f64(), Some(0.0));
        assert!(client.usage().last_raw().is_none());
    }

    #[test]
    fn usage_accumulates_finite_numbers_and_rejects_non_finite() {
        let mut usage = Usage::new();
        let first = json!({
            "usage": {
                "prompt_tokens": 2.0,
                "completion_tokens": 1.0,
                "total_tokens": 3.0,
                "cost": 0.0,
                "cost_usd": f64::INFINITY,
                "opencode": {"allowance": 0.25, "list_cost": 1.5},
                "secret_field": "SECRET_VALUE"
            }
        });
        accumulate_usage(&mut usage, &first);

        let second = json!({
            "usage": {
                "prompt_tokens": 4.0,
                "cost_usd": f64::NAN,
                "opencode": {"allowance": f64::NEG_INFINITY}
            }
        });
        accumulate_usage(&mut usage, &second);

        let last = usage.last();
        assert_eq!(last["prompt_tokens"].as_f64(), Some(6.0));
        assert_eq!(last["completion_tokens"].as_f64(), Some(1.0));
        assert_eq!(last["total_tokens"].as_f64(), Some(3.0));
        assert_eq!(last["cost"].as_f64(), Some(0.0));
        assert_eq!(last["cost_usd"].as_f64(), Some(0.0));
        assert_eq!(last["allowance"].as_f64(), Some(0.25));
        assert_eq!(last["list_cost"].as_f64(), Some(1.5));

        let raw = usage.last_raw().expect("last raw usage");
        let raw_text = raw.to_string();
        assert_eq!(raw["prompt_tokens"].as_f64(), Some(4.0));
        assert!(!raw_text.contains("secret_field"));
        assert!(!raw_text.contains("SECRET_VALUE"));
        assert!(!raw_text.contains("cost_usd"));
        let keys = raw.as_object().expect("raw is object");
        assert!(keys.keys().all(|key| [
            "prompt_tokens",
            "completion_tokens",
            "total_tokens",
            "cost",
            "cost_usd",
            "allowance",
            "list_cost",
            "billing_source"
        ]
        .contains(&key.as_str())));
    }

    /// 2026-12-01 に OpenCode Console のキーレス認証（`opencode-console token`）で
    /// console 接続先 `/inference/custom/<conn>/chat/completions` を実測した応答の
    /// `usage` 形状。`cost` と `allowance` は存在せず、`opencode` は
    /// `billing_source` / `list_cost` / `tokens` を返す。
    #[test]
    fn measured_console_usage_shape_is_tolerated() {
        let mut usage = Usage::new();
        let measured = json!({
            "usage": {
                "completion_tokens": 8,
                "completion_tokens_details": {"reasoning_tokens": 8},
                "prompt_tokens": 17,
                "prompt_tokens_details": {"cached_tokens": 0},
                "total_tokens": 25,
                "opencode": {
                    "billing_source": "byok",
                    "list_cost": 0,
                    "tokens": {
                        "input": 17,
                        "output": 8,
                        "reasoning": 8,
                        "cache_read": 0,
                        "cache_write_5m": 0,
                        "cache_write_1h": 0
                    }
                }
            }
        });
        accumulate_usage(&mut usage, &measured);

        let last = usage.last();
        assert_eq!(last["prompt_tokens"].as_f64(), Some(17.0));
        assert_eq!(last["completion_tokens"].as_f64(), Some(8.0));
        assert_eq!(last["total_tokens"].as_f64(), Some(25.0));
        // 実応答に cost / allowance は無い。欠落は 0 として扱い、失敗させない。
        assert_eq!(last["cost"].as_f64(), Some(0.0));
        assert_eq!(last["allowance"].as_f64(), Some(0.0));
        assert_eq!(last["list_cost"].as_f64(), Some(0.0));
        assert_eq!(last["billing_source"], json!("byok"));
    }

    #[test]
    fn billing_source_unknown_values_are_discarded() {
        let mut usage = Usage::new();
        accumulate_usage(
            &mut usage,
            &json!({"usage": {"opencode": {"billing_source": "unknown-source"}}}),
        );
        assert!(usage.last().get("billing_source").is_none());
        assert!(!usage
            .last_raw()
            .expect("raw")
            .to_string()
            .contains("unknown-source"));

        accumulate_usage(
            &mut usage,
            &json!({"usage": {"opencode": {"billing_source": "go"}}}),
        );
        assert_eq!(usage.last()["billing_source"].as_str(), Some("go"));
        assert_eq!(
            usage.last_raw().expect("raw")["billing_source"].as_str(),
            Some("go")
        );

        // 未知値は既知の最後の値を上書きしない。
        accumulate_usage(
            &mut usage,
            &json!({"opencode": {"billing_source": "mystery"}}),
        );
        assert_eq!(usage.last()["billing_source"].as_str(), Some("go"));
        assert!(!usage
            .last_raw()
            .expect("raw")
            .to_string()
            .contains("mystery"));
    }

    #[test]
    fn usage_reset_clears_accumulated_state() {
        let mut usage = Usage::new();
        accumulate_usage(
            &mut usage,
            &json!({"usage": {"prompt_tokens": 7.0, "opencode": {"billing_source": "byok"}}}),
        );
        assert_eq!(usage.last()["prompt_tokens"].as_f64(), Some(7.0));
        usage.reset();
        assert_eq!(usage.last()["prompt_tokens"].as_f64(), Some(0.0));
        assert!(usage.last().get("billing_source").is_none());
        assert!(usage.last_raw().is_none());
    }

    #[test]
    fn mask_error_message_with_key_redacts_configured_key() {
        // パターンに当たらない任意文字列の鍵でも伏せる。
        assert_eq!(
            mask_error_message_with_key("failed with key Ab3dEf9hIj", Some("Ab3dEf9hIj")),
            "failed with key <masked>"
        );
        // 短すぎる値は誤爆を避けて伏せない。
        assert_eq!(
            mask_error_message_with_key("tiny abc", Some("abc")),
            "tiny abc"
        );
    }

    /// 429 → 200 の実サーバ応答でリトライ経路そのものを検証する。
    #[test]
    fn embed_retries_on_429_and_recovers() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            for attempt in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buffer = [0u8; 2048];
                let _ = stream.read(&mut buffer);
                let response = if attempt == 0 {
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 0\r\n\r\n"
                        .to_string()
                } else {
                    let body = r#"{"data":[{"embedding":[0.1,0.2]}],"usage":{"prompt_tokens":3}}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                let _ = stream.write_all(response.as_bytes());
            }
        });

        let client = CloudClient {
            http: reqwest::blocking::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("client"),
            endpoint: format!("http://127.0.0.1:{port}/v1/embeddings"),
            chat_endpoint: format!("http://127.0.0.1:{port}/v1/chat/completions"),
            model: "m".to_string(),
            chat_model: "c".to_string(),
            dimensions: Some(2),
            encoding_format: None,
            input_type_query: None,
            input_type_passage: None,
            chat_enabled: false,
            chat_timeout: Duration::from_secs(5),
            api_key: "test-key".to_string(),
            usage: Usage::new(),
            call_state: CallState::default(),
        };

        let vectors = client.embed(&["hello".to_string()], None).expect("embed");
        assert_eq!(vectors, vec![vec![0.1, 0.2]]);
        // 1 回目の 429 を数えて、2 回目で回復していること。
        assert!(client.last_attempts() >= 2);
        server.join().expect("server");
    }

    #[test]
    fn mask_error_message_redacts_bearer_and_sk_tokens() {
        assert_eq!(
            mask_error_message("request failed: Bearer DUMMY_TOKEN"),
            "request failed: <masked>"
        );
        assert_eq!(
            mask_error_message("prefix sk-DUMMY and sk-OTHER"),
            "prefix <masked> and <masked>"
        );
        assert_eq!(mask_error_message("plain error"), "plain error");
    }

    #[test]
    fn mask_error_message_handles_bearer_case_tab_and_sk_word_boundary() {
        // 小文字 / 大文字 / 混在の bearer と、スペース・タブの複数区切り。
        assert_eq!(mask_error_message("low bearer DUMMY_TOKEN"), "low <masked>");
        assert_eq!(
            mask_error_message("loud BEARER DUMMY_TOKEN"),
            "loud <masked>"
        );
        assert_eq!(
            mask_error_message("mixed Bearer\t\tDUMMY_TOKEN"),
            "mixed <masked>"
        );
        assert_eq!(
            mask_error_message("tab bearer\tDUMMY_TOKEN"),
            "tab <masked>"
        );

        // 一般語の "task-force" / "ask-force" はマスクしない。
        assert_eq!(
            mask_error_message("task-force and ask-force are ordinary words"),
            "task-force and ask-force are ordinary words"
        );

        // 改行は跨がない: 区切りが無い行の Bearer はマスクしない。
        assert_eq!(
            mask_error_message("header Bearer\nDUMMY_TOKEN"),
            "header Bearer\nDUMMY_TOKEN"
        );
        assert_eq!(
            mask_error_message("first bearer X\nsecond sk-DUMMY"),
            "first <masked>\nsecond <masked>"
        );

        // 既存の sk- トークンは維持。
        assert_eq!(
            mask_error_message("prefix sk-DUMMY and sk-OTHER"),
            "prefix <masked> and <masked>"
        );
        assert_eq!(mask_error_message("plain error"), "plain error");
    }

    #[test]
    fn response_embeddings_follow_input_order() {
        let payload = serde_json::json!({
            "data": [
                {"index": 0, "embedding": [0.1, 0.2, 0.3]},
                {"index": 1, "embedding": [1.1, 1.2, 1.3]},
                {"index": 2, "embedding": [2.1, 2.2, 2.3]}
            ]
        });
        let vectors = parse_embeddings(&payload, 3, Some(3)).expect("valid response");
        assert_eq!(
            vectors,
            vec![
                vec![0.1, 0.2, 0.3],
                vec![1.1, 1.2, 1.3],
                vec![2.1, 2.2, 2.3],
            ]
        );
    }

    #[test]
    fn response_reorders_out_of_order_indices() {
        let payload = serde_json::json!({
            "data": [
                {"index": 2, "embedding": [2.1, 2.2, 2.3]},
                {"index": 0, "embedding": [0.1, 0.2, 0.3]},
                {"index": 1, "embedding": [1.1, 1.2, 1.3]}
            ]
        });
        let vectors = parse_embeddings(&payload, 3, Some(3)).expect("valid response");
        assert_eq!(
            vectors,
            vec![
                vec![0.1, 0.2, 0.3],
                vec![1.1, 1.2, 1.3],
                vec![2.1, 2.2, 2.3],
            ]
        );
    }

    #[test]
    fn response_rejects_duplicate_index() {
        let payload = serde_json::json!({
            "data": [
                {"index": 0, "embedding": [0.1, 0.2, 0.3]},
                {"index": 0, "embedding": [1.1, 1.2, 1.3]}
            ]
        });
        assert!(parse_embeddings(&payload, 2, Some(3)).is_err());
    }

    #[test]
    fn response_rejects_out_of_range_index() {
        let payload = serde_json::json!({
            "data": [
                {"index": 0, "embedding": [0.1, 0.2, 0.3]},
                {"index": 5, "embedding": [1.1, 1.2, 1.3]}
            ]
        });
        assert!(parse_embeddings(&payload, 2, Some(3)).is_err());
    }

    #[test]
    fn response_accepts_unambiguous_partial_index() {
        // Gemini は先頭の index を省略する。省略位置は配列順で補う。
        let payload = serde_json::json!({
            "data": [
                {"embedding": [0.1, 0.2, 0.3]},
                {"index": 1, "embedding": [1.1, 1.2, 1.3]}
            ]
        });
        let vectors =
            parse_embeddings(&payload, 2, Some(3)).expect("partial index with omissible head");
        assert_eq!(vectors[0], vec![0.1, 0.2, 0.3]);
        assert_eq!(vectors[1], vec![1.1, 1.2, 1.3]);
    }

    #[test]
    fn response_rejects_ambiguous_partial_index() {
        // 0 番目が index 1、1 番目は省略（=1）で衝突するため曖昧として拒否する。
        let payload = serde_json::json!({
            "data": [
                {"index": 1, "embedding": [0.1, 0.2, 0.3]},
                {"embedding": [1.1, 1.2, 1.3]}
            ]
        });
        assert!(parse_embeddings(&payload, 2, Some(3)).is_err());
    }

    #[test]
    fn response_allows_all_omitted_indices() {
        let payload = serde_json::json!({
            "data": [
                {"embedding": [0.1, 0.2, 0.3]},
                {"embedding": [1.1, 1.2, 1.3]}
            ]
        });
        let vectors = parse_embeddings(&payload, 2, Some(3)).expect("valid response");
        assert_eq!(vectors, vec![vec![0.1, 0.2, 0.3], vec![1.1, 1.2, 1.3]]);
    }

    #[test]
    fn response_rejects_invalid_vectors() {
        let wrong_count = serde_json::json!({"data": [{"embedding": [1.0, 2.0, 3.0]}]});
        assert!(parse_embeddings(&wrong_count, 2, None).is_err());

        let empty_data = serde_json::json!({"data": []});
        assert!(parse_embeddings(&empty_data, 0, None).is_err());

        let empty_vector = serde_json::json!({"data": [{"embedding": []}]});
        assert!(parse_embeddings(&empty_vector, 1, None).is_err());

        let bool_value = serde_json::json!({"data": [{"embedding": [true, 2.0, 3.0]}]});
        assert!(parse_embeddings(&bool_value, 1, None).is_err());

        let string_value = serde_json::json!({"data": [{"embedding": ["0.1", 2.0, 3.0]}]});
        assert!(parse_embeddings(&string_value, 1, None).is_err());

        let wrong_dim = serde_json::json!({"data": [{"embedding": [1.0, 2.0, 3.0]}]});
        assert!(parse_embeddings(&wrong_dim, 1, Some(2)).is_err());

        assert!(validate_finite_vector(vec![f64::NAN, 1.0], None).is_err());
        assert!(validate_finite_vector(vec![f64::INFINITY], None).is_err());
        assert!(validate_finite_vector(vec![f64::NEG_INFINITY], None).is_err());
        assert!(validate_finite_vector(vec![1.0, 2.0], None).is_ok());
    }

    #[test]
    fn disabled_config_returns_error_without_creating_client() {
        let mut config = test_config();
        config.cloud.enabled = false;
        // キーが設定されていても disabled 判定が優先される。
        config.cloud.api_key = Some("dummy-test-key".to_string());
        assert_eq!(
            CloudClient::from_config(&config).err().as_deref(),
            Some("cloud is disabled")
        );
    }

    #[test]
    fn missing_key_error_mentions_only_the_key_name() {
        let mut config = test_config();
        config.cloud.api_key = None;
        config.cloud.api_key_name = Some("DUMMY_KEY_ENV");
        let error = CloudClient::from_config(&config).unwrap_err();
        assert!(error.contains("DUMMY_KEY_ENV"));
        assert!(!error.contains("dummy-test-key"));
    }

    #[test]
    fn parse_errors_do_not_echo_payload_content() {
        let payload = serde_json::json!({
            "data": [{"embedding": ["SECRET_RESPONSE_BODY"]}],
            "note": "SECRET_RESPONSE_BODY"
        });
        let error = parse_embeddings(&payload, 1, None).unwrap_err();
        assert!(!error.contains("SECRET_RESPONSE_BODY"));
        assert!(!error.contains("example.invalid"));
    }

    #[test]
    fn embed_failure_message_explains_content_safety() {
        let message = embed_failure_message(422);
        assert!(message.contains("content safety"));
        assert!(message.contains("another embedding model"));
        assert_eq!(embed_failure_message(500), "cloud embeddings HTTP 500");
    }

    #[test]
    fn retry_policy_matches_python_defaults() {
        assert_eq!(RETRY_TOTAL, 3);
        assert_eq!(RETRY_STATUSES, [429, 500, 502, 503, 504]);
        for _ in 0..64 {
            let first = retry_backoff(1).as_secs_f64();
            assert!((0.5 * 0.8..=0.5 * 1.2).contains(&first));
            let second = retry_backoff(2).as_secs_f64();
            assert!((1.0 * 0.8..=1.0 * 1.2).contains(&second));
            let third = retry_backoff(3).as_secs_f64();
            assert!((2.0 * 0.8..=2.0 * 1.2).contains(&third));
        }
        // 境界値は純粋ヘルパーで決定的に検証する。
        assert_eq!(retry_backoff_with_jitter(1, 0.0).as_secs_f64(), 0.5 * 0.8);
        assert_eq!(retry_backoff_with_jitter(1, 1.0).as_secs_f64(), 0.5 * 1.2);
        assert_eq!(retry_backoff_with_jitter(1, 0.5).as_secs_f64(), 0.5);
        assert_eq!(retry_after("7"), Some(Duration::from_secs(7)));
        assert_eq!(retry_after("Wed, 21 Oct 2015 07:28:00 GMT"), None);
    }

    #[test]
    fn mask_error_message_handles_multibyte_input() {
        let masked = mask_error_message("日本語のエラー Bearer DUMMY_TOKEN と sk-DUMMY を含みます");
        assert!(masked.contains("<masked>"));
        assert!(!masked.contains("DUMMY_TOKEN"));
    }

    #[test]
    fn mask_error_message_redacts_all_absolute_paths_and_url_schemes() {
        // 従来の /home/・http(s)・file に加え、任意の絶対パスと全スキームを落とす。
        assert_eq!(
            mask_error_message("failed at /home/user/doc.txt"),
            "failed at <masked>"
        );
        assert_eq!(
            mask_error_message("failed at /tmp/scratch.log"),
            "failed at <masked>"
        );
        assert_eq!(mask_error_message("file:///tmp/foo.txt"), "<masked>");
        assert_eq!(mask_error_message("ftp://example.invalid/pub"), "<masked>");
        assert_eq!(mask_error_message("http://example.invalid/v1"), "<masked>");
        assert_eq!(mask_error_message("https://example.invalid/v1"), "<masked>");
    }

    #[test]
    fn mask_error_message_is_idempotent_with_placeholders() {
        let once =
            mask_error_message("https://example.invalid/x Bearer DUMMY_TOKEN /tmp/y sk-DUMMY");
        let twice = mask_error_message(&once);
        assert_eq!(once, twice);
        assert!(once.contains("<masked>"));
        assert!(!once.contains("example.invalid"));
        assert!(!once.contains("DUMMY"));
    }

    #[test]
    fn call_state_pure_helpers_track_attempts_and_error_kind() {
        let initial = CallSnapshot::default();
        assert_eq!(initial.attempts, 0);
        assert_eq!(initial.error_kind, ErrorKind::Unknown);

        let first = with_attempt(initial);
        assert_eq!(first.attempts, 1);
        let second = with_attempt(first);
        assert_eq!(second.attempts, 2);
        assert_eq!(second.error_kind, ErrorKind::Unknown);

        // 失敗時も試行回数は保持され、分類が記録される。
        let failed = with_outcome(second, CallOutcome::Failure(ErrorKind::Connection));
        assert_eq!(failed.attempts, 2);
        assert_eq!(failed.error_kind, ErrorKind::Connection);

        // 成功時は Unknown へ戻るが試行回数は維持される。
        let recovered = with_outcome(failed, CallOutcome::Success);
        assert_eq!(recovered.attempts, 2);
        assert_eq!(recovered.error_kind, ErrorKind::Unknown);
    }

    #[test]
    fn cloud_client_exposes_last_attempts_and_last_error_kind_without_http() {
        let config = test_config();
        let client = CloudClient::from_config(&config).expect("enabled config");
        assert_eq!(client.last_attempts(), 0);
        assert_eq!(client.last_error_kind(), ErrorKind::Unknown);

        // HTTP を使わず pure ヘルパーの結果を状態へ反映して getter を検証する。
        let snapshot = with_outcome(
            with_attempt(CallSnapshot::default()),
            CallOutcome::Failure(ErrorKind::Timeout),
        );
        client.call_state.set(snapshot);
        assert_eq!(client.last_attempts(), 1);
        assert_eq!(client.last_error_kind(), ErrorKind::Timeout);

        client.call_state.begin();
        assert_eq!(client.last_attempts(), 0);
        assert_eq!(client.last_error_kind(), ErrorKind::Unknown);
    }

    #[test]
    fn debug_output_redacts_api_key() {
        let mut config = test_config();
        config.cloud.chat_enabled = true;
        let client = CloudClient::from_config(&config).expect("enabled config");
        let rendered = format!("{client:?}");
        assert!(rendered.contains("CloudClient"));
        assert!(rendered.contains("chat_enabled"));
        assert!(!rendered.contains("dummy-test-key"));
        assert!(!rendered.contains("example.invalid"));
    }

    #[test]
    fn usage_safe_excludes_unknown_keys_and_non_finite_values() {
        let mut usage = Usage::new();
        accumulate_usage(
            &mut usage,
            &json!({
                "usage": {
                    "prompt_tokens": 3.0,
                    "cost_usd": f64::INFINITY,
                    "opencode": {"billing_source": "byok"},
                    "secret_field": "SECRET_VALUE"
                }
            }),
        );
        let safe = usage.safe();
        let text = safe.to_string();
        assert_eq!(safe["prompt_tokens"].as_f64(), Some(3.0));
        assert_eq!(safe["billing_source"].as_str(), Some("byok"));
        assert!(!text.contains("secret_field"));
        assert!(!text.contains("SECRET_VALUE"));
        // cost_usd はホワイトリスト内。非有限入力は finite な値として現れるか null になる。
        assert!(
            safe["cost_usd"].is_null()
                || safe["cost_usd"]
                    .as_f64()
                    .is_some_and(|value| value.is_finite())
        );
        assert!(!text.contains("Infinity"));
        assert!(!text.contains("NaN"));
        let allowed = [
            "prompt_tokens",
            "completion_tokens",
            "total_tokens",
            "cost",
            "cost_usd",
            "allowance",
            "list_cost",
            "billing_source",
        ];
        assert!(safe
            .as_object()
            .expect("safe is object")
            .keys()
            .all(|key| allowed.contains(&key.as_str())));
    }

    #[test]
    fn usage_snapshot_matches_usage_safe() {
        let config = test_config();
        let client = CloudClient::from_config(&config).expect("enabled config");
        assert_eq!(client.usage_snapshot(), client.usage().safe());
        assert_eq!(client.usage_snapshot(), client.usage().last());
    }

    #[test]
    fn retry_log_lines_are_fixed_and_contain_no_secrets() {
        assert_eq!(
            retry_log_line(OP_EMBED, 1, 429),
            "[warn] cloud retry: op=embed attempt=1 status=429"
        );
        assert_eq!(
            retry_log_line(OP_CHAT, 3, 0),
            "[warn] cloud retry: op=chat attempt=3 status=0"
        );
        assert_eq!(
            retry_recovered_log_line(OP_EMBED, 2),
            "[info] cloud retry recovered: op=embed attempts=2"
        );
        assert_eq!(
            retry_recovered_log_line(OP_CHAT, 3),
            "[info] cloud retry recovered: op=chat attempts=3"
        );
        for line in [
            retry_log_line(OP_EMBED, 2, 503),
            retry_log_line(OP_CHAT, 1, 0),
            retry_recovered_log_line(OP_EMBED, 3),
        ] {
            assert!(!line.contains("example.invalid"));
            assert!(!line.contains("dummy-test-key"));
            assert!(!line.contains("SECRET_INPUT"));
            assert!(!line.contains("SECRET_RESPONSE_BODY"));
            assert!(!line.contains('/'));
            assert!(!line.contains('@'));
        }
    }
}
