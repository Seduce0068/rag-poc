//! llama-server の OpenAI 互換 `/v1/embeddings` を呼ぶブロッキングクライアント。
//!
//! - `POST /v1/embeddings` に `{"model": .., "input": [..]}` を送信。
//! - レスポンス `data[].embedding` を入力順に返す。
//! - prefix は送信直前に付与し、入力テキストは変更しない。
//! - 空入力は HTTP を送らず空ベクトル列を返す。
//!
//! エラー文言にはキー値・生レスポンス本文・URL を一切含めない。
//! `unsafe` は使用しない。

use crate::config::ValidatedEndpoint;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

/// タイムアウト未指定／不正値時の既定（秒）。
const DEFAULT_TIMEOUT_SECS: f64 = 300.0;
/// `Duration::from_secs_f64` のオーバーフローを避ける上限（秒）。
const MAX_TIMEOUT_SECS: f64 = 86_400.0;
/// 応答本文の読み取り上限（4 MiB、`cloud.rs` と同じ境界）。
const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

fn request_timeout(secs: f64) -> Duration {
    if secs.is_finite() && secs > 0.0 && secs <= MAX_TIMEOUT_SECS {
        Duration::from_secs_f64(secs)
    } else {
        Duration::from_secs_f64(DEFAULT_TIMEOUT_SECS)
    }
}

/// llama-server 埋め込みクライアント。
pub struct LlamaClient {
    base_url: String,
    model: String,
    client: reqwest::blocking::Client,
}

impl LlamaClient {
    /// 共有のブロッキング HTTP クライアントをタイムアウト付きで生成する。
    pub fn new(endpoint: &ValidatedEndpoint, model: &str, timeout_secs: f64) -> Self {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(request_timeout(timeout_secs))
            .build()
            .expect("llama-server HTTP client must be buildable");
        Self {
            base_url: endpoint.url().to_string(),
            model: model.to_string(),
            client,
        }
    }

    /// JSON を POST し、ステータス確認済みの JSON 値を返す。
    /// `timeout` を指定した場合はリクエストごとのタイムアウトを上書きする。
    fn post_json(
        &self,
        url: &str,
        body: &Value,
        timeout: Option<Duration>,
    ) -> Result<Value, String> {
        let mut request = self.client.post(url).json(body);
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let response = request.send().map_err(|error| {
            // reqwest::Error の Display は URL を含むため埋め込まない。
            if error.is_timeout() {
                "llama-server への接続がタイムアウトしました (timeout); LLAMA_SERVER_URL と起動状態を確認してください".to_string()
            } else {
                "llama-server への接続に失敗しました (connection error); LLAMA_SERVER_URL と起動状態を確認してください".to_string()
            }
        })?;
        if !response.status().is_success() {
            return Err(format!(
                "llama-server がエラーを返しました: status {}",
                response.status().as_u16()
            ));
        }
        read_json_limited(response, MAX_RESPONSE_BYTES)
    }

    /// テキスト列を埋め込み、入力と同じ順序でベクトルを返す。
    pub fn embed(
        &self,
        texts: &[String],
        prefix: &str,
        validate_dim: Option<usize>,
    ) -> Result<Vec<Vec<f64>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let inputs = prefixed_inputs(texts, prefix);
        let url = format!("{}/v1/embeddings", self.base_url.trim_end_matches('/'));
        let body = embed_body(&self.model, &inputs);
        let data = self.post_json(&url, &body, None)?;
        parse_embed_response(&data, inputs.len(), validate_dim)
    }

    /// OpenAI 互換 `/v1/chat/completions` を呼び、先頭 choice の content を返す。
    pub fn chat(
        &self,
        model: &str,
        messages: &[serde_json::Value],
        temperature: f64,
        timeout_secs: f64,
    ) -> Result<String, String> {
        let url = format!(
            "{}/v1/chat/completions",
            self.base_url.trim_end_matches('/')
        );
        let body = chat_body(model, messages, temperature);
        let data = self.post_json(&url, &body, Some(request_timeout(timeout_secs)))?;
        parse_chat_response(&data)
    }
}

/// 応答本文を上限つきで読み、JSON としてパースする。
fn read_json_limited(
    response: reqwest::blocking::Response,
    max_bytes: u64,
) -> Result<Value, String> {
    use std::io::Read as _;
    if let Some(len) = response.content_length() {
        if len > max_bytes {
            return Err("llama-server 応答が大きすぎます".to_string());
        }
    }
    let mut buf = Vec::new();
    response
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|_| "llama-server 応答の読み取りに失敗しました".to_string())?;
    if buf.len() as u64 > max_bytes {
        return Err("llama-server 応答が大きすぎます".to_string());
    }
    serde_json::from_slice(&buf)
        .map_err(|_| "llama-server の応答を解析できませんでした".to_string())
}

/// 送信直前に prefix を付与する（元の `texts` は変更しない）。
fn prefixed_inputs(texts: &[String], prefix: &str) -> Vec<String> {
    texts.iter().map(|text| format!("{prefix}{text}")).collect()
}

/// OpenAI 互換のリクエストボディ。
fn embed_body(model: &str, inputs: &[String]) -> Value {
    json!({ "model": model, "input": inputs })
}

/// 有限値だけを通す（NaN / ±inf を拒否する）。
fn finite_number(number: f64) -> Option<f64> {
    number.is_finite().then_some(number)
}

/// JSON の数値配列を f64 ベクトルへ変換する。
fn vector_from_values(items: &[Value]) -> Option<Vec<f64>> {
    if items.is_empty() {
        return None;
    }
    let mut numbers = Vec::with_capacity(items.len());
    for item in items {
        if item.is_boolean() {
            return None;
        }
        let number = item.as_f64()?;
        numbers.push(finite_number(number)?);
    }
    Some(numbers)
}

/// JSON 値が配列ならベクトルへ変換する。
fn vector_from_value(value: &Value) -> Option<Vec<f64>> {
    vector_from_values(value.as_array()?)
}

/// 次元指定がある場合だけベクトルの長さを検証する。
fn check_dimension(vector: &[f64], validate_dim: Option<usize>) -> Result<(), String> {
    if let Some(dim) = validate_dim {
        if vector.len() != dim {
            return Err("埋め込みベクトルの次元が一致しません".to_string());
        }
    }
    Ok(())
}

/// OpenAI 互換のレスポンスを解釈する（`data[].embedding`）。
///
/// - `data[].index` が全件省略されている場合は従来どおり配列順を採用する
///   （OpenAI 互換で index を返さない実装への互換性のため）。
/// - 一部だけ index がある場合は拒否する。
/// - index がある場合は 0..expected の整数がちょうど 1 回ずつ現れることを検証し、
///   検証後に index 順へ並べ替える。
fn parse_embed_response(
    data: &Value,
    expected: usize,
    validate_dim: Option<usize>,
) -> Result<Vec<Vec<f64>>, String> {
    let items = data
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "embeddings レスポンスに data がありません".to_string())?;
    if items.len() != expected {
        return Err("埋め込み件数が入力と一致しません".to_string());
    }

    // index の有無を確認する。全件省略時のみ配列順を許容し、
    // 一部だけ存在する場合は拒否する。
    let has_index: Vec<bool> = items
        .iter()
        .map(|item| item.get("index").is_some())
        .collect();
    let any_index = has_index.iter().any(|present| *present);
    let all_index = has_index.iter().all(|present| *present);
    if any_index && !all_index {
        return Err("埋め込みレスポンスの index 指定が不完全です".to_string());
    }

    // index がある場合は 0..expected の整数がちょうど 1 回ずつ現れることを検証する。
    let indices: Vec<usize> = if all_index {
        let mut parsed = Vec::with_capacity(items.len());
        for item in items {
            let index_value = item.get("index").expect("index presence checked above");
            let index = match index_value {
                Value::Number(number) => number.as_i64(),
                _ => None,
            }
            .ok_or_else(|| "埋め込みレスポンスの index が整数ではありません".to_string())?;
            if index < 0 || index as usize >= expected {
                return Err("埋め込みレスポンスの index が範囲外です".to_string());
            }
            parsed.push(index as usize);
        }
        // 重複検出。
        let mut seen = vec![false; expected];
        for &index in &parsed {
            if seen[index] {
                return Err("埋め込みレスポンスの index が重複しています".to_string());
            }
            seen[index] = true;
        }
        parsed
    } else {
        (0..expected).collect()
    };

    let mut result = vec![Vec::new(); items.len()];
    for (position, item) in items.iter().enumerate() {
        let vector = item
            .get("embedding")
            .and_then(vector_from_value)
            .ok_or_else(|| "embedding を取得できませんでした".to_string())?;
        check_dimension(&vector, validate_dim)?;
        result[indices[position]] = vector;
    }
    Ok(result)
}

#[derive(Serialize)]
struct ChatRequestBody<'a> {
    model: &'a str,
    messages: &'a [Value],
    temperature: f64,
    stream: bool,
}

/// OpenAI 互換の chat リクエストボディを組み立てる。
fn chat_body(model: &str, messages: &[Value], temperature: f64) -> Value {
    let body = ChatRequestBody {
        model,
        messages,
        temperature,
        stream: false,
    };
    serde_json::to_value(body).unwrap_or_else(|_| {
        json!({
            "model": model,
            "messages": messages,
            "temperature": temperature,
            "stream": false
        })
    })
}

/// OpenAI 互換の chat レスポンスから先頭 choice の content を取り出す。
fn parse_chat_response(data: &Value) -> Result<String, String> {
    let content = data
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(Value::as_str)
        .ok_or_else(|| "chat 応答の content を取得できませんでした".to_string())?;
    if content.is_empty() {
        return Err("chat 応答の content を取得できませんでした".to_string());
    }
    Ok(content.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_body_has_openai_shape() {
        let inputs = vec!["a".to_string(), "b".to_string()];
        assert_eq!(
            embed_body("model-x", &inputs),
            json!({ "model": "model-x", "input": ["a", "b"] })
        );
    }

    #[test]
    fn prefix_is_applied_at_send_time_only() {
        let texts = vec!["first".to_string(), "second".to_string()];
        assert_eq!(
            prefixed_inputs(&texts, "クエリ: "),
            vec!["クエリ: first", "クエリ: second"]
        );
        assert_eq!(prefixed_inputs(&texts, ""), texts);
    }

    #[test]
    fn vector_validation_rejects_empty_bool_non_number_and_non_finite() {
        assert_eq!(
            vector_from_values(&[json!(1), json!(2.5)]),
            Some(vec![1.0, 2.5])
        );
        assert!(vector_from_values(&[]).is_none());
        assert!(vector_from_values(&[json!(true), json!(1)]).is_none());
        assert!(vector_from_values(&[json!("1")]).is_none());
        assert!(finite_number(f64::NAN).is_none());
        assert!(finite_number(f64::INFINITY).is_none());
    }

    #[test]
    fn parse_reorders_out_of_order_indices() {
        let data = json!({
            "data": [
                {"index": 1, "embedding": [3.0, 4.0]},
                {"index": 0, "embedding": [1.0, 2.0]},
            ]
        });
        assert_eq!(
            parse_embed_response(&data, 2, None).unwrap(),
            vec![vec![1.0, 2.0], vec![3.0, 4.0]]
        );
    }

    #[test]
    fn parse_rejects_duplicate_index() {
        let data = json!({
            "data": [
                {"index": 0, "embedding": [1.0, 2.0]},
                {"index": 0, "embedding": [3.0, 4.0]},
            ]
        });
        assert!(parse_embed_response(&data, 2, None).is_err());
    }

    #[test]
    fn parse_rejects_out_of_range_index() {
        let data = json!({
            "data": [
                {"index": 0, "embedding": [1.0, 2.0]},
                {"index": 5, "embedding": [3.0, 4.0]},
            ]
        });
        assert!(parse_embed_response(&data, 2, None).is_err());
    }

    #[test]
    fn parse_rejects_partial_index() {
        let data = json!({
            "data": [
                {"index": 0, "embedding": [1.0, 2.0]},
                {"embedding": [3.0, 4.0]},
            ]
        });
        assert!(parse_embed_response(&data, 2, None).is_err());
    }

    #[test]
    fn parse_allows_all_omitted_indices() {
        let data = json!({
            "data": [
                {"embedding": [1.0, 2.0]},
                {"embedding": [3.0, 4.0]},
            ]
        });
        assert_eq!(
            parse_embed_response(&data, 2, None).unwrap(),
            vec![vec![1.0, 2.0], vec![3.0, 4.0]]
        );
    }

    #[test]
    fn parse_reads_openai_embeddings_in_order() {
        let data = json!({
            "data": [
                {"embedding": [1.0, 2.0]},
                {"embedding": [3.0, 4.0]},
            ]
        });
        assert_eq!(
            parse_embed_response(&data, 2, None).unwrap(),
            vec![vec![1.0, 2.0], vec![3.0, 4.0]]
        );
    }

    #[test]
    fn dimension_mismatch_fails_without_leaking_values() {
        let data = json!({"data": [{"embedding": [1.0, 2.0, 3.0]}]});
        let err = parse_embed_response(&data, 1, Some(2)).unwrap_err();
        assert!(err.contains("次元"));
        assert!(!err.contains("3.0"));
        assert!(!err.contains("SECRET_MODEL"));
    }

    /// 期待次元と一致する埋め込みは受理され、値も入力順で保たれる（HTTP なし）。
    #[test]
    fn dimension_match_is_accepted_in_order() {
        let data = json!({
            "data": [
                {"index": 1, "embedding": [3.0, 4.0]},
                {"index": 0, "embedding": [1.0, 2.0]},
            ]
        });
        let vectors = parse_embed_response(&data, 2, Some(2)).unwrap();
        assert_eq!(vectors, vec![vec![1.0, 2.0], vec![3.0, 4.0]]);

        // 検証指定なし（クラウド経路相当）でも従来处理は変わらない。
        let vectors = parse_embed_response(&data, 2, None).unwrap();
        assert_eq!(vectors, vec![vec![1.0, 2.0], vec![3.0, 4.0]]);
    }

    #[test]
    fn chat_body_has_expected_shape() {
        let messages = vec![
            json!({"role": "system", "content": "you are helpful"}),
            json!({"role": "user", "content": "hello"}),
        ];
        let body = chat_body("test-model", &messages, 0.7);
        assert_eq!(
            body,
            json!({
                "model": "test-model",
                "messages": [
                    {"role": "system", "content": "you are helpful"},
                    {"role": "user", "content": "hello"}
                ],
                "temperature": 0.7,
                "stream": false
            })
        );
    }

    #[test]
    fn parse_chat_response_extracts_first_choice_content_in_order() {
        let data = json!({
            "choices": [
                {"message": {"role": "assistant", "content": "first"}},
                {"message": {"role": "assistant", "content": "second"}}
            ]
        });
        assert_eq!(parse_chat_response(&data).unwrap(), "first");
    }

    #[test]
    fn parse_chat_response_rejects_invalid_responses_with_fixed_error() {
        let fixed = "chat 応答の content を取得できませんでした";
        let cases = vec![
            json!({}),
            json!({"choices": []}),
            json!({"choices": [{"message": {}}]}),
            json!({"choices": [{"message": {"content": ""}}]}),
            json!({"choices": [{"message": {"content": 123}}]}),
            json!({"choices": [{"message": {"content": null}}]}),
        ];
        for data in cases {
            let err = parse_chat_response(&data).unwrap_err();
            assert_eq!(err, fixed);
            assert!(!err.contains("http"));
            assert!(!err.contains("SECRET"));
        }
    }

    #[test]
    fn connection_error_does_not_leak_endpoint_url() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);

        let mut config = crate::config::Config::from_env().expect("config");
        config.llama_server_url = format!("http://127.0.0.1:{port}/secret-path");
        let endpoint = config.llama_endpoint().expect("endpoint");
        let client = LlamaClient::new(&endpoint, "test-model", 2.0);
        let err = client
            .embed(&["hello".to_string()], "", None)
            .expect_err("closed port must fail");
        assert!(err.contains("connection error"), "err: {err}");
        assert!(!err.contains("127.0.0.1"), "URL host leaked: {err}");
        assert!(!err.contains(&port.to_string()), "URL port leaked: {err}");
        assert!(!err.contains("secret-path"), "URL path leaked: {err}");
    }

    #[test]
    fn oversized_response_is_rejected_without_leaking_body() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let total = (MAX_RESPONSE_BYTES as usize) + 64;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(header.as_bytes());
                let chunk = vec![b' '; 65536];
                let mut sent = 0usize;
                while sent < total {
                    let n = (total - sent).min(chunk.len());
                    if stream.write_all(&chunk[..n]).is_err() {
                        break;
                    }
                    sent += n;
                }
            }
        });

        let mut config = crate::config::Config::from_env().expect("config");
        config.llama_server_url = format!("http://127.0.0.1:{port}");
        let endpoint = config.llama_endpoint().expect("endpoint");
        let client = LlamaClient::new(&endpoint, "test-model", 5.0);
        let err = client
            .embed(&["hello".to_string()], "", None)
            .expect_err("oversized response must be rejected");
        assert_eq!(err, "llama-server 応答が大きすぎます");
        let _ = handle.join();
    }
}
