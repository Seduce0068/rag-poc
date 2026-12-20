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

    let query = serde_json::to_value(build_request_body("m", &texts, None, None, Some("query")))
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
    let once = mask_error_message("https://example.invalid/x Bearer DUMMY_TOKEN /tmp/y sk-DUMMY");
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
