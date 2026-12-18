//! Qdrant のコレクション／points API を呼ぶブロッキングクライアント。
//!
//! 挙動の基準は `rag_poc/ingest.py` と `rag_poc/query.py`。
//! - コレクション名は percent-encoding でパスへ埋め込む（`quote(name, safe="")` 相当）。
//! - エラーは `Result<_, String>` とし、ステータス >=400 は短文のマスク済み
//!   メッセージのみ（レスポンス本文・URL・キー値は含めない）。
//!
//! - scroll は最大 100 ページで打ち切り、未取得分が残る場合は `ScrollResult`
//!   の `truncated` を true にして部分結果を成功として返す（旧 Python 契約）。
//!
//! `unsafe` は使用しない。

use crate::config::ValidatedEndpoint;
use std::time::Duration;

use reqwest::blocking::Response;
use reqwest::Method;
use serde_json::{json, Value};

/// タイムアウト未指定／不正値時の既定（秒）。
const DEFAULT_TIMEOUT_SECS: f64 = 300.0;
/// `Duration::from_secs_f64` のオーバーフローを避ける上限（秒）。
const MAX_TIMEOUT_SECS: f64 = 86_400.0;
/// 通常 API 応答のサイズ上限（1 MiB）。
const DEFAULT_MAX_RESPONSE_BYTES: usize = 1_048_576;
/// payload のみの scroll 応答上限（4 MiB / 256 件）。
const SCROLL_MAX_RESPONSE_BYTES: usize = 4 * 1_048_576;
/// ベクトル付き scroll 応答上限（64 MiB / 256 件）。
/// 256 件 × 4096 次元 float 配列＋payload でも 1 ページ収まりつつ、無制限メモリ確保は防ぐ。
const VECTOR_SCROLL_MAX_RESPONSE_BYTES: usize = 64 * 1_048_576;
/// scroll の 1 ページ件数（`doctor` の走査上限表示もこの値を使う）。
pub const SCROLL_PAGE_SIZE: usize = 256;
/// scroll の最大ページ数の既定値（`RAG_QDRANT_MAX_SCROLL_PAGES` 未設定時）。
pub const DEFAULT_SCROLL_PAGES: usize = 100;
/// scroll の最大ページ数（既定値の別名。内部用途）。
const MAX_SCROLL_PAGES: usize = DEFAULT_SCROLL_PAGES;
const MAX_SCROLL_PAGES_LIMIT: usize = 10_000;

/// scroll 1 ページの応答サイズ上限（ベクトル取得の有無で切り替える）。
fn scroll_response_limit(with_vector: bool) -> usize {
    if with_vector {
        VECTOR_SCROLL_MAX_RESPONSE_BYTES
    } else {
        SCROLL_MAX_RESPONSE_BYTES
    }
}

/// scroll のページ上限（`RAG_QDRANT_MAX_SCROLL_PAGES`）。空文字は既定、不正値・範囲外はエラー。
pub fn scroll_page_limit() -> Result<usize, String> {
    // 他の数値系 env と同じ規則: 空文字は未設定、解釈できない値・範囲外はエラー
    // （黙って既定へ落とすと「上限を上げたつもりが効いていない」事故になる）。
    match std::env::var("RAG_QDRANT_MAX_SCROLL_PAGES") {
        Ok(raw) if raw.trim().is_empty() => Ok(MAX_SCROLL_PAGES),
        Ok(raw) => {
            let value: usize = raw.trim().parse().map_err(|_| {
                "RAG_QDRANT_MAX_SCROLL_PAGES must be a non-negative integer".to_string()
            })?;
            if !(1..=MAX_SCROLL_PAGES_LIMIT).contains(&value) {
                return Err(format!(
                    "RAG_QDRANT_MAX_SCROLL_PAGES must be between 1 and {MAX_SCROLL_PAGES_LIMIT}"
                ));
            }
            Ok(value)
        }
        Err(_) => Ok(MAX_SCROLL_PAGES),
    }
}

/// reqwest の送信エラーをタイムアウトと接続失敗に分けて整形する（URL や本文は含めない）。
fn send_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "Qdrant への接続がタイムアウトしました (timeout); QDRANT_URL と起動状態を確認してください"
            .to_string()
    } else {
        "Qdrant への接続に失敗しました (connection error); QDRANT_URL と起動状態を確認してください"
            .to_string()
    }
}

/// f64 秒を安全な `Duration` へ変換する（負・NaN・無限大・過大値は既定値）。
fn request_timeout(secs: f64) -> Duration {
    if secs.is_finite() && secs > 0.0 && secs <= MAX_TIMEOUT_SECS {
        Duration::from_secs_f64(secs)
    } else {
        Duration::from_secs_f64(DEFAULT_TIMEOUT_SECS)
    }
}

/// scroll の結果。上限到達で未取得分が残る場合は `truncated = true`。
#[derive(Debug, Clone)]
pub struct ScrollResult {
    /// 取得した point（`with_vector` 指定時は `vector` を含む）。
    pub points: Vec<serde_json::Value>,
    /// ページ上限に達して未取得分が残っているか。
    pub truncated: bool,
}

/// Qdrant コレクションを操作するクライアント。
pub struct QdrantClient {
    base_url: String,
    collection: String,
    timeout_secs: f64,
    client: reqwest::blocking::Client,
}

impl QdrantClient {
    /// 共有のブロッキング HTTP クライアントをタイムアウト付きで生成する。
    pub fn new(
        endpoint: &ValidatedEndpoint,
        collection: &str,
        timeout_secs: f64,
    ) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(request_timeout(timeout_secs))
            .build()
            .map_err(|_| "Qdrant HTTP クライアントの初期化に失敗しました".to_string())?;
        Ok(Self {
            base_url: endpoint.url().to_string(),
            collection: collection.to_string(),
            timeout_secs,
            client,
        })
    }

    /// `/collections/{name}` の URL を組み立てる。
    fn collection_url(&self) -> String {
        format!(
            "{}/collections/{}",
            self.base_url.trim_end_matches('/'),
            encode_segment(&self.collection)
        )
    }

    /// リクエストを送り、成功時に JSON ボディを返す（空ボディは `None`）。
    fn send(
        &self,
        method: Method,
        url: &str,
        body: Option<&Value>,
        context: &str,
    ) -> Result<Option<Value>, String> {
        self.send_with_limit(method, url, body, context, DEFAULT_MAX_RESPONSE_BYTES)
    }

    /// 応答サイズ上限を明示してリクエストを送る。
    fn send_with_limit(
        &self,
        method: Method,
        url: &str,
        body: Option<&Value>,
        context: &str,
        max_bytes: usize,
    ) -> Result<Option<Value>, String> {
        let mut builder = self
            .client
            .request(method, url)
            .timeout(request_timeout(self.timeout_secs));
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let response = builder.send().map_err(send_error)?;
        let status = response.status().as_u16();
        if status >= 400 {
            return Err(status_error(context, status));
        }
        read_json_with_limit(response, max_bytes)
    }

    /// 既存コレクションのベクトル次元（存在しなければ `None`）。
    ///
    /// 埋め込みを始める前に `RAG_VECTOR_SIZE` と突き合わせるために使う。
    /// 次元が違うまま埋め込みを走らせると、バッチを丸ごと無駄にしたうえで失敗する。
    pub fn collection_vector_size(&self) -> Result<Option<usize>, String> {
        let response = self
            .client
            .get(self.collection_url())
            .timeout(request_timeout(self.timeout_secs))
            .send()
            .map_err(send_error)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            // 既存の status エラー整形に合わせる（分類も `HTTP <code>` で揃う）。
            return Err(status_error("collection info", response.status().as_u16()));
        }
        let body: Value = read_json(response)?
            .ok_or_else(|| "Qdrant 応答の JSON 解析に失敗しました".to_string())?;
        let vectors = &body["result"]["config"]["params"]["vectors"];
        let size = vectors
            .get("size")
            .and_then(Value::as_u64)
            .or_else(|| {
                // 名前付きベクトルは最初の 1 つを使う。
                vectors
                    .as_object()
                    .and_then(|map| map.values().next())
                    .and_then(|first| first.get("size"))
                    .and_then(Value::as_u64)
            })
            .map(|size| size as usize);
        Ok(size)
    }

    /// コレクションが存在するか（200 系 → true、404 → false）。
    pub fn collection_exists(&self) -> Result<bool, String> {
        let response = self
            .client
            .get(self.collection_url())
            .timeout(request_timeout(self.timeout_secs))
            .send()
            .map_err(send_error)?;
        exists_from_status(response.status().as_u16())
    }

    /// 指定次元の Cosine コレクションを作る。
    pub fn create_collection(&self, size: usize) -> Result<(), String> {
        let body = create_collection_body(size);
        self.send(
            Method::PUT,
            &self.collection_url(),
            Some(&body),
            "コレクション作成",
        )?;
        Ok(())
    }

    /// コレクションを削除する（404 は既に存在しないとして成功扱い）。
    pub fn delete_collection(&self) -> Result<(), String> {
        let response = self
            .client
            .delete(self.collection_url())
            .timeout(request_timeout(self.timeout_secs))
            .send()
            .map_err(send_error)?;
        delete_from_status(response.status().as_u16())
    }

    /// 指定した point ID の集合を削除する。
    pub fn delete_points(&self, ids: &[u64]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let url = format!("{}/points/delete?wait=true", self.collection_url());
        let body = json!({ "points": ids });
        self.send(Method::POST, &url, Some(&body), "points delete")?;
        Ok(())
    }

    /// `delete_points` の別名。
    pub fn delete_point_ids(&self, ids: &[u64]) -> Result<(), String> {
        self.delete_points(ids)
    }

    /// points を投入し、実際に送信した点数を返す。
    pub fn upsert(&self, points: &[Value]) -> Result<usize, String> {
        let url = format!("{}/points?wait=true", self.collection_url());
        let body = upsert_body(points);
        self.send(Method::PUT, &url, Some(&body), "points upsert")?;
        Ok(points.len())
    }

    /// scroll API をページングして全 point を返す（最大 100 ページ）。
    ///
    /// 不正なページ形状はエラーとする。上限ページ取得後も offset が残る場合は
    /// 部分結果を成功として返し、`truncated` を true にする（旧 Python 契約）。
    pub fn scroll_all(&self) -> Result<ScrollResult, String> {
        self.scroll_all_with_vector(false)
    }

    /// scroll API をページングして全 point を返す（ベクトル取得の有無を指定）。
    pub fn scroll_all_with_vector(&self, with_vector: bool) -> Result<ScrollResult, String> {
        self.scroll_all_with_vectors_flag(with_vector)
    }

    /// 内部の保守処理（prune / promote）向け: 終端まで読み切る。
    ///
    /// 検索と違い「全件揃わないと危険」な用途なので、既定のページ上限を課さない
    /// （空ページまたは offset 終端で自然に止まる）。
    pub fn scroll_all_unbounded(&self) -> Result<ScrollResult, String> {
        self.scroll_with_pages(false, MAX_SCROLL_PAGES_LIMIT)
    }

    /// 全 point を取得する。`min_pages` を指定すると、既定の上限より大きいページ数まで読む。
    ///
    /// 昇格（`--recreate`）は全件揃わないと fail-close するため、件数から必要なページ数を
    /// 見積もって渡す。検索は既定の上限（環境変数で調整）のまま。
    pub fn scroll_all_with_vector_pages(
        &self,
        with_vector: bool,
        min_pages: usize,
    ) -> Result<ScrollResult, String> {
        let pages = scroll_page_limit()?.max(min_pages.clamp(1, MAX_SCROLL_PAGES_LIMIT));
        self.scroll_with_pages(with_vector, pages)
    }

    /// scroll API をページングして全 point を返す（フラグ別名）。
    pub fn scroll_all_with_vectors_flag(&self, with_vector: bool) -> Result<ScrollResult, String> {
        self.scroll_with_pages(with_vector, scroll_page_limit()?)
    }

    /// ページごとにコールバックへ渡し、全 point をメモリに溜めない版。
    ///
    /// keyword 検索のように「全 point を走査するが、必要なのは上位 k 件だけ」という用途で
    /// 使う（432,139 point の全件を Vec に持つと 1 GB 近くになる）。
    /// 戻り値は打ち切りフラグ。
    pub fn scroll_pages<F>(&self, pages: usize, mut on_page: F) -> Result<bool, String>
    where
        F: FnMut(Vec<Value>),
    {
        let url = format!("{}/points/scroll", self.collection_url());
        let mut offset: Option<Value> = None;
        let mut final_offset: Option<Value> = None;
        for _ in 0..pages {
            let body = scroll_body_with_vector(offset.as_ref(), false);
            let data = self
                .send_with_limit(
                    Method::POST,
                    &url,
                    Some(&body),
                    "points scroll",
                    scroll_response_limit(false),
                )?
                .ok_or_else(points_parse_error)?;
            let result = data.get("result").unwrap_or(&data);
            let batch = scroll_points(result)?;
            if batch.is_empty() {
                // 旧 Python 契約: 空ページで即終端（offset が残っても続行しない）。
                final_offset = None;
                break;
            }
            on_page(batch);
            final_offset = next_offset(result);
            if final_offset.is_none() {
                break;
            }
            offset = final_offset.clone();
        }
        Ok(scroll_truncated(&final_offset))
    }

    fn scroll_with_pages(&self, with_vector: bool, pages: usize) -> Result<ScrollResult, String> {
        let url = format!("{}/points/scroll", self.collection_url());
        let max_bytes = scroll_response_limit(with_vector);
        let mut offset: Option<Value> = None;
        let mut points = Vec::new();
        // ループ最後の offset 状態だけが truncated 判定に使う値。
        let mut final_offset: Option<Value> = None;
        for _ in 0..pages {
            let body = scroll_body_with_vector(offset.as_ref(), with_vector);
            let data = self
                .send_with_limit(Method::POST, &url, Some(&body), "points scroll", max_bytes)?
                .ok_or_else(points_parse_error)?;
            let result = data.get("result").unwrap_or(&data);
            let batch = scroll_points(result)?;
            if batch.is_empty() {
                // 旧 Python 契約: 空ページで即終端（offset が残っても続行しない）。
                final_offset = None;
                break;
            }
            points.extend(batch);
            final_offset = next_offset(result);
            if final_offset.is_none() {
                break;
            }
            offset = final_offset.clone();
        }
        Ok(ScrollResult {
            points,
            truncated: scroll_truncated(&final_offset),
        })
    }

    /// 密ベクトルで points/query を呼び、point の配列を返す。
    pub fn query_dense(&self, vector: &[f64], limit: usize) -> Result<Vec<Value>, String> {
        let url = format!("{}/points/query", self.collection_url());
        let body = query_body(vector, limit);
        let data = self
            .send(Method::POST, &url, Some(&body), "points query")?
            .ok_or_else(points_parse_error)?;
        points_from_response(&data)
    }
}

/// レスポンス本文を既定上限（1 MiB）で読み、空なら `None` を返す。
fn read_json(response: Response) -> Result<Option<Value>, String> {
    read_json_with_limit(response, DEFAULT_MAX_RESPONSE_BYTES)
}

/// レスポンス本文を指定上限で読み、空なら `None` を返す。
fn read_json_with_limit(response: Response, max_bytes: usize) -> Result<Option<Value>, String> {
    read_json_reader(response, max_bytes)
}

/// 任意の `Read` から指定上限で JSON を読む。上限超過時は fail-close でエラーを返す。
fn read_json_reader<R: std::io::Read>(
    reader: R,
    max_bytes: usize,
) -> Result<Option<Value>, String> {
    use std::io::Read as _;
    let mut buf = Vec::new();
    let cap = (max_bytes as u64).saturating_add(1);
    reader
        .take(cap)
        .read_to_end(&mut buf)
        .map_err(|_| "Qdrant 応答の読み取りに失敗しました".to_string())?;
    if buf.len() > max_bytes {
        return Err("Qdrant 応答が大きすぎます".to_string());
    }
    let text = String::from_utf8_lossy(&buf);
    if text.trim().is_empty() {
        return Ok(None);
    }
    serde_json::from_str::<Value>(&text)
        .map(Some)
        .map_err(|_| "Qdrant 応答の JSON 解析に失敗しました".to_string())
}

/// パス segment の percent-encoding（unreserved 以外を %XX、英大文字 hex）。
/// `url::form_urlencoded` と違い、空白は `+` ではなく `%20` になる。
fn encode_segment(value: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            other => {
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

/// ステータスだけを含む短文エラー（本文・URL は渡さない）。
fn status_error(context: &str, status: u16) -> String {
    format!("Qdrant {context} に失敗: HTTP {status}")
}

/// GET /collections/{name} のステータス解釈。
fn exists_from_status(status: u16) -> Result<bool, String> {
    match status {
        200..=299 => Ok(true),
        404 => Ok(false),
        other => Err(status_error("コレクション確認", other)),
    }
}

/// DELETE /collections/{name} のステータス解釈（404 は成功）。
fn delete_from_status(status: u16) -> Result<(), String> {
    match status {
        200..=299 => Ok(()),
        404 => Ok(()),
        other => Err(status_error("コレクション削除", other)),
    }
}

/// コレクション作成ボディ。
fn create_collection_body(size: usize) -> Value {
    json!({ "vectors": { "size": size, "distance": "Cosine" } })
}

/// points upsert ボディ。
fn upsert_body(points: &[Value]) -> Value {
    json!({ "points": points })
}

#[cfg(test)]
#[allow(dead_code)]
/// scroll ボディ（offset がある場合だけキーを追加）。
fn scroll_body(offset: Option<&Value>) -> Value {
    let mut body = json!({
        "limit": SCROLL_PAGE_SIZE,
        "with_payload": true,
        "with_vector": false,
    });
    if let Some(offset) = offset {
        body["offset"] = (*offset).clone();
    }
    body
}

/// scroll ボディ（ベクトル取得の有無を指定）。
fn scroll_body_with_vector(offset: Option<&Value>, with_vector: bool) -> Value {
    let mut body = json!({
        "limit": SCROLL_PAGE_SIZE,
        "with_payload": true,
        "with_vector": with_vector,
    });
    if let Some(offset) = offset {
        body["offset"] = (*offset).clone();
    }
    body
}

/// dense query ボディ。
fn query_body(vector: &[f64], limit: usize) -> Value {
    json!({ "query": vector, "limit": limit, "with_payload": true })
}

/// exact count ボディ。
#[cfg(test)]
fn count_body() -> Value {
    json!({ "exact": true })
}

/// points 抽出失敗時の固定文言エラー（URL・本文は含まない）。
fn points_parse_error() -> String {
    "Qdrant points 応答を解析できませんでした".to_string()
}

/// Qdrant レスポンスから point 配列を取り出す。
///
/// 受理するのは `result` 配列 / `result.points` 配列 / トップレベル `points`
/// 配列 / bare 配列（旧 Python 契約）。正規の空配列は `Ok(vec![])`、
/// 欠落・型不正は固定文言の `Err`。
fn points_from_response(data: &Value) -> Result<Vec<Value>, String> {
    let result = data.get("result").unwrap_or(data);
    if let Some(array) = result.as_array() {
        return Ok(array.clone());
    }
    if let Some(array) = result.get("points").and_then(Value::as_array) {
        return Ok(array.clone());
    }
    if let Some(array) = data.get("points").and_then(Value::as_array) {
        return Ok(array.clone());
    }
    Err(points_parse_error())
}

/// scroll 1 ページの `result.points` を配列として取り出す。
/// scroll では `result.points` のみを受理し、それ以外はエラーとする。
fn scroll_points(result: &Value) -> Result<Vec<Value>, String> {
    result
        .get("points")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(points_parse_error)
}

/// `next_page_offset` を取得する（null は終端）。
fn next_offset(result: &Value) -> Option<Value> {
    result
        .get("next_page_offset")
        .cloned()
        .filter(|value| !value.is_null())
}

/// ループ最後の offset 状態だけから truncated を判定する純粋関数。
/// offset が残っていれば上限到達による部分結果とみなす。
fn scroll_truncated(final_offset: &Option<Value>) -> bool {
    final_offset
        .as_ref()
        .map(|value| !value.is_null())
        .unwrap_or(false)
}

/// count レスポンスから件数を取り出す。
#[cfg(test)]
fn count_from_response(data: &Value) -> Result<usize, String> {
    let value = data
        .get("result")
        .and_then(|result| result.get("count"))
        .or_else(|| data.get("count"))
        .ok_or_else(|| "Qdrant count 応答を解析できませんでした".to_string())?;
    if let Some(count) = value.as_u64() {
        return usize::try_from(count).map_err(|_| "Qdrant count が大きすぎます".to_string());
    }
    if let Some(count) = value.as_f64() {
        if count.is_finite() && count >= 0.0 && count.fract() == 0.0 && count < usize::MAX as f64 {
            return Ok(count as usize);
        }
    }
    Err("Qdrant count 応答を解析できませんでした".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 環境変数を書き換えるテスト同士の競合を防ぐ。
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    use crate::config::{CloudConfig, Config};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::thread;

    fn loopback_config(url: &str) -> Config {
        Config {
            corpus_dir: PathBuf::from("docs"),
            allow_external_corpus: false,
            collection: "c".to_string(),
            llama_server_url: "http://127.0.0.1:8090".to_string(),
            llama_chat_url: "http://127.0.0.1:8090".to_string(),
            qdrant_url: url.to_string(),
            allow_remote_endpoints: false,
            ingest_checkpoint: false,
            ingest_prune: true,
            keyword_ngram: false,
            chat_session_id: "ragcore-session".to_string(),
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
            qdrant_timeout_secs: 5.0,
            answer_timeout_secs: 60.0,
            cloud: CloudConfig {
                enabled: false,
                chat_enabled: false,
                base_url: "https://opencode.ai/inference/go/openai/v1".to_string(),
                embed_model: String::new(),
                embed_dimension: None,
                model: "deepseek-v4.1-flash".to_string(),
                timeout_secs: 60.0,
                api_key: None,
                api_key_name: None,
                encoding_format: None,
                input_type_query: None,
                input_type_passage: None,
            },
        }
    }

    /// ループバックで 1 リクエストだけ受け取り、固定レスポンスを返す。
    /// 受け取った HTTP リクエスト全文（ヘッダー + ボディ）をスレッドの戻り値とする。
    fn serve_once(
        status_line: &'static str,
        body: &'static str,
    ) -> (String, thread::JoinHandle<String>) {
        serve_once_owned(status_line, body.to_string())
    }

    fn serve_once_owned(
        status_line: &'static str,
        body: String,
    ) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback bind must succeed");
        let url = format!(
            "http://{}",
            listener.local_addr().expect("local_addr must succeed")
        );
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("exactly one request must arrive");
            let mut request = Vec::new();
            let mut buffer = [0_u8; 4096];
            let header_end = loop {
                let read = stream.read(&mut buffer).expect("request read must succeed");
                assert!(read > 0, "connection closed before request headers");
                request.extend_from_slice(&buffer[..read]);
                if let Some(pos) = request.windows(4).position(|w| *w == *b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let header_text = String::from_utf8_lossy(&request[..header_end]).into_owned();
            let content_length = header_text
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    if name.eq_ignore_ascii_case("content-length") {
                        value.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            while request.len() < header_end + content_length {
                let read = stream
                    .read(&mut buffer)
                    .expect("request body read must succeed");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            let body_end = (header_end + content_length).min(request.len());
            let request_body = String::from_utf8_lossy(&request[header_end..body_end]).into_owned();

            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .expect("response write must succeed");
            stream.flush().expect("response flush must succeed");
            drop(stream);

            format!("{header_text}{request_body}")
        });
        (url, handle)
    }

    #[test]
    fn query_dense_sends_expected_request_over_loopback() {
        let (url, server) = serve_once("200 OK", r#"{"result":{"points":[{"id":1}]}}"#);
        let config = loopback_config(&url);
        let endpoint = config.qdrant_endpoint().unwrap();
        let client = QdrantClient::new(&endpoint, "c", 5.0).unwrap();

        let points = client.query_dense(&[0.5, 0.25], 7).unwrap();
        assert_eq!(points, vec![json!({ "id": 1 })]);

        let request = server.join().expect("mock server must finish");
        let request_line = request.lines().next().unwrap();
        assert_eq!(request_line, "POST /collections/c/points/query HTTP/1.1");
        let body = request.split("\r\n\r\n").nth(1).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(body).unwrap(),
            json!({ "query": [0.5, 0.25], "limit": 7, "with_payload": true })
        );
    }

    #[test]
    fn query_dense_rejects_malformed_response_over_loopback() {
        let (url, server) = serve_once("200 OK", r#"{"result":{"points":"oops"}}"#);
        let config = loopback_config(&url);
        let endpoint = config.qdrant_endpoint().unwrap();
        let client = QdrantClient::new(&endpoint, "c", 5.0).unwrap();

        let error = client.query_dense(&[0.1], 1).unwrap_err();
        assert_eq!(error, points_parse_error());
        server.join().expect("mock server must finish");
    }

    #[test]
    fn query_dense_maps_status_error_over_loopback() {
        let (url, server) = serve_once("503 Service Unavailable", "SECRET_BODY");
        let config = loopback_config(&url);
        let endpoint = config.qdrant_endpoint().unwrap();
        let client = QdrantClient::new(&endpoint, "c", 5.0).unwrap();

        let error = client.query_dense(&[0.1], 1).unwrap_err();
        assert_eq!(error, status_error("points query", 503));
        assert!(!error.contains("SECRET_BODY"));
        assert!(!error.contains("http://"));
        server.join().expect("mock server must finish");
    }

    #[test]
    fn vector_scroll_allows_responses_over_1_mib_over_loopback() {
        // 256 件 × 768〜4096 次元の vector scroll ページは容易に 1 MiB を超える。
        let large_text = "x".repeat(1_200_000);
        let body = json!({
            "result": {
                "points": [{ "id": 1, "vector": [0.25, 0.75], "payload": { "text": large_text } }],
                "next_page_offset": null
            }
        })
        .to_string();
        assert!(body.len() > DEFAULT_MAX_RESPONSE_BYTES);
        let (url, server) = serve_once_owned("200 OK", body);
        let config = loopback_config(&url);
        let endpoint = config.qdrant_endpoint().unwrap();
        let client = QdrantClient::new(&endpoint, "c", 5.0).unwrap();

        let scrolled = client.scroll_all_with_vector_pages(true, 1).unwrap();
        assert!(!scrolled.truncated);
        assert_eq!(scrolled.points.len(), 1);
        assert_eq!(scrolled.points[0]["id"], json!(1));
        server.join().expect("mock server must finish");
    }

    #[test]
    fn read_json_reader_enforces_response_limit() {
        let payload = format!(r#"{{"pad":"{}"}}"#, "a".repeat(128));
        assert!(read_json_reader(payload.as_bytes(), payload.len())
            .unwrap()
            .is_some());
        let err = read_json_reader(payload.as_bytes(), payload.len() - 1).unwrap_err();
        assert_eq!(err, "Qdrant 応答が大きすぎます");
        assert!(
            scroll_response_limit(true) > scroll_response_limit(false)
                && scroll_response_limit(false) > DEFAULT_MAX_RESPONSE_BYTES
        );
    }

    #[test]
    fn collection_name_uses_percent_encoding_not_form_encoding() {
        assert_eq!(encode_segment("plain_name-1.ok~"), "plain_name-1.ok~");
        assert_eq!(encode_segment("a b/c?d#e&f"), "a%20b%2Fc%3Fd%23e%26f");
        assert_eq!(encode_segment("100%"), "100%25");
        assert_eq!(encode_segment("あ"), "%E3%81%82");
    }

    #[test]
    fn request_bodies_match_qdrant_shape() {
        assert_eq!(
            create_collection_body(768),
            json!({ "vectors": { "size": 768, "distance": "Cosine" } })
        );
        let points = vec![json!({ "id": 1, "vector": [0.1], "payload": {} })];
        assert_eq!(
            upsert_body(&points),
            json!({ "points": vec![json!({ "id": 1, "vector": [0.1], "payload": {} })] })
        );
        assert_eq!(count_body(), json!({ "exact": true }));
        assert_eq!(
            query_body(&[0.5, 0.25], 7),
            json!({ "query": [0.5, 0.25], "limit": 7, "with_payload": true })
        );
    }

    #[test]
    fn scroll_body_uses_256_limit_and_optional_offset() {
        let first = scroll_body(None);
        assert_eq!(
            first,
            json!({ "limit": 256, "with_payload": true, "with_vector": false })
        );
        let second = scroll_body(Some(&json!(42)));
        assert_eq!(second["offset"], json!(42));
        assert_eq!(second["limit"], json!(256));
    }

    #[test]
    fn collection_exists_maps_200_and_404() {
        assert!(exists_from_status(200).unwrap());
        assert!(!exists_from_status(404).unwrap());
        assert!(exists_from_status(500).is_err());
    }

    #[test]
    fn delete_treats_404_as_success() {
        assert!(delete_from_status(200).is_ok());
        assert!(delete_from_status(204).is_ok());
        assert!(delete_from_status(404).is_ok());
        assert!(delete_from_status(301).is_err());
        assert!(delete_from_status(400).is_err());
        assert!(delete_from_status(500).is_err());
    }

    #[test]
    fn status_errors_stay_short_and_do_not_include_body() {
        let error = status_error("コレクション作成", 503);
        assert!(error.contains("503"));
        assert!(!error.contains("SECRET_BODY"));
        assert!(!error.contains("http://"));
    }

    #[test]
    fn points_and_count_are_extracted_from_nested_results() {
        let query = json!({ "result": { "points": [{ "id": 1 }] } });
        assert_eq!(
            points_from_response(&query).unwrap(),
            vec![json!({ "id": 1 })]
        );
        let scroll = json!({ "result": { "points": [{ "id": 2 }], "next_page_offset": null } });
        assert_eq!(
            points_from_response(&scroll).unwrap(),
            vec![json!({ "id": 2 })]
        );
        // `{}` は正規の空配列ではないため Err。
        assert!(points_from_response(&json!({})).is_err());

        let count = json!({ "result": { "count": 12 } });
        assert_eq!(count_from_response(&count).unwrap(), 12);
        assert!(count_from_response(&json!({ "result": {} })).is_err());
    }

    #[test]
    fn points_from_response_accepts_empty_array_and_rejects_malformed_shapes() {
        // 正規の空配列は Ok(empty)。
        assert_eq!(
            points_from_response(&json!({ "result": [] })).unwrap(),
            Vec::<Value>::new()
        );
        assert_eq!(
            points_from_response(&json!({ "result": { "points": [] } })).unwrap(),
            Vec::<Value>::new()
        );
        assert_eq!(
            points_from_response(&json!({ "points": [] })).unwrap(),
            Vec::<Value>::new()
        );
        // result 配列形式。
        assert_eq!(
            points_from_response(&json!({ "result": [{ "id": 7 }] })).unwrap(),
            vec![json!({ "id": 7 })]
        );
        // トップレベル points 配列形式。
        assert_eq!(
            points_from_response(&json!({ "points": [{ "id": 8 }] })).unwrap(),
            vec![json!({ "id": 8 })]
        );

        // 欠落・型不正・{}・null・プリミティブは固定文言の Err。
        for bad in [
            json!({}),
            json!(null),
            json!(42),
            json!("points"),
            json!({ "result": {} }),
            json!({ "result": null }),
            json!({ "result": 7 }),
            json!({ "result": { "points": null } }),
            json!({ "result": { "points": "oops" } }),
            json!({ "points": {} }),
            json!({ "points": 1 }),
        ] {
            let err = points_from_response(&bad).unwrap_err();
            assert_eq!(err, points_parse_error());
            assert!(!err.contains("http://"));
        }
    }

    #[test]
    fn scroll_truncated_depends_only_on_final_offset() {
        // 100 ページ目に offset が残る → truncated。
        let last_offset = Some(json!(123));
        assert!(scroll_truncated(&last_offset));
        // offset が null / 無し → 正常終端。
        assert!(!scroll_truncated(&None));
        assert!(!scroll_truncated(&Some(Value::Null)));
        // 途中で offset が無くなった場合（final が None）は truncated にならない。
        let final_offset = next_offset(&json!({
            "points": [],
            "next_page_offset": null
        }));
        assert!(!scroll_truncated(&final_offset));

        // null 以外の JSON はそのまま次の offset として扱われる。
        let final_offset = next_offset(&json!({
            "points": [{ "id": 3 }],
            "next_page_offset": { "id": 3 }
        }));
        assert!(scroll_truncated(&final_offset));
    }

    #[test]
    fn scroll_points_rejects_missing_or_non_array_points() {
        assert_eq!(
            scroll_points(&json!({ "points": [{ "id": 1 }] })).unwrap(),
            vec![json!({ "id": 1 })]
        );
        assert_eq!(
            scroll_points(&json!({ "points": [] })).unwrap(),
            Vec::<Value>::new()
        );
        for bad in [
            json!({}),
            json!(null),
            json!({ "points": null }),
            json!({ "points": {} }),
            json!({ "points": 3 }),
        ] {
            assert_eq!(scroll_points(&bad).unwrap_err(), points_parse_error());
        }
    }

    #[test]
    fn query_dense_malformed_shape_is_error_via_pure_parser() {
        // query_dense と同じ経路（points_from_response の ? 伝播）を検証。
        // HTTP を使わず pure パーサの Err を確認する。
        let malformed = json!({ "result": { "points": "not-an-array" } });
        let propagated = points_from_response(&malformed).map(|_| ());
        assert_eq!(propagated.unwrap_err(), points_parse_error());

        let valid = json!({ "result": { "points": [{ "id": 9 }] } });
        assert_eq!(
            points_from_response(&valid).unwrap(),
            vec![json!({ "id": 9 })]
        );
    }
    /// スクロールページ上限の env は、他の数値系 env と同じ規則で解釈する。
    #[test]
    fn scroll_page_limit_env_rules() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        std::env::remove_var("RAG_QDRANT_MAX_SCROLL_PAGES");
        assert_eq!(scroll_page_limit().unwrap(), MAX_SCROLL_PAGES);

        std::env::set_var("RAG_QDRANT_MAX_SCROLL_PAGES", "");
        assert_eq!(
            scroll_page_limit().unwrap(),
            MAX_SCROLL_PAGES,
            "空文字は未設定"
        );

        std::env::set_var("RAG_QDRANT_MAX_SCROLL_PAGES", "50");
        assert_eq!(scroll_page_limit().unwrap(), 50);

        std::env::set_var("RAG_QDRANT_MAX_SCROLL_PAGES", "abc");
        assert!(scroll_page_limit().is_err(), "解釈できない値はエラー");

        std::env::set_var("RAG_QDRANT_MAX_SCROLL_PAGES", "0");
        assert!(scroll_page_limit().is_err(), "0 は範囲外");

        std::env::set_var("RAG_QDRANT_MAX_SCROLL_PAGES", "999999");
        assert!(scroll_page_limit().is_err(), "上限超えは範囲外");

        std::env::remove_var("RAG_QDRANT_MAX_SCROLL_PAGES");
    }

    #[test]
    fn timeout_is_classified_as_timeout_not_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (_stream, _) = listener.accept().expect("accept");
            let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
        });
        let mut cfg = crate::config::Config::from_env().expect("config");
        cfg.qdrant_url = format!("http://127.0.0.1:{port}");
        let endpoint = cfg.qdrant_endpoint().expect("endpoint");
        let client = QdrantClient::new(&endpoint, "test_col", 0.1).expect("client");
        let err = client.collection_exists().expect_err("must time out");
        let _ = tx.send(());
        let _ = server.join();
        assert!(err.contains("timeout"), "err: {err}");
        assert_eq!(
            crate::gate::classify_error_message(&err),
            crate::gate::ErrorKind::Timeout
        );
    }
}
