use super::*;
use serde_json::json;

/// keyword の走査上限は RAG_QDRANT_MAX_SCROLL_PAGES × 256 で決まる。
#[test]
fn keyword_scan_limit_follows_env() {
    // 環境変数を触らない既定値（100 ページ = 25,600）。
    if std::env::var("RAG_QDRANT_MAX_SCROLL_PAGES").is_err() {
        assert_eq!(keyword_scan_limit(), 25_600);
    }
}

#[test]
fn make_check_preserves_fields() {
    let check = make_check("config", "ok", "message", "suggestion");
    assert_eq!(check.name, "config");
    assert_eq!(check.status, "ok");
    assert_eq!(check.message, "message");
    assert_eq!(check.suggestion, "suggestion");
}

#[test]
fn embedding_check_url_follows_backend() {
    assert_eq!(
        resolve_embedding_check_url(false, "https://ignored", "http://127.0.0.1:8090"),
        Some("http://127.0.0.1:8090/v1/models".to_string())
    );
    assert_eq!(
        resolve_embedding_check_url(true, "https://example.invalid/v1/", "http://ignored"),
        Some("https://example.invalid/v1/models".to_string())
    );
    assert_eq!(resolve_embedding_check_url(false, "x", ""), None);
}

#[test]
fn embedding_failure_hint_distinguishes_cloud_http_statuses() {
    assert!(embedding_failure_hint(true, Some(401)).contains("API key"));
    assert!(embedding_failure_hint(true, Some(403)).contains("API key"));
    assert!(embedding_failure_hint(true, Some(404)).contains("RAG_CLOUD_BASE_URL"));
    assert!(embedding_failure_hint(true, Some(500)).contains("cloud endpoint"));
    assert!(embedding_failure_hint(true, None).contains("unreachable"));
    assert!(embedding_failure_hint(false, Some(500)).contains("llama-server"));
}

fn probe_client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("probe client should build")
}

#[test]
fn embedding_probe_request_sends_bearer_auth_only_with_cloud_key() {
    let client = probe_client();
    let url = "http://127.0.0.1:1/v1/models";
    let authorization = |request: &reqwest::blocking::Request| {
        request
            .headers()
            .get(reqwest::header::AUTHORIZATION)
            .map(|value| value.to_str().expect("header should be ASCII").to_string())
    };

    let with_key = embedding_probe_request(&client, url, true, Some("unit-test-key"))
        .build()
        .expect("request should build");
    let header = authorization(&with_key).expect("Authorization should be present");
    assert!(header.starts_with("Bearer "));

    let without_key = embedding_probe_request(&client, url, true, None)
        .build()
        .expect("request should build");
    assert!(authorization(&without_key).is_none());

    let local_with_key = embedding_probe_request(&client, url, false, Some("unit-test-key"))
        .build()
        .expect("request should build");
    assert!(authorization(&local_with_key).is_none());
}

#[test]
fn auth_rejection_is_warn_only_for_cloud() {
    assert!(is_auth_rejection(true, 401));
    assert!(is_auth_rejection(true, 403));
    assert!(!is_auth_rejection(true, 404));
    assert!(!is_auth_rejection(true, 500));
    assert!(!is_auth_rejection(false, 401));
}

#[test]
fn check_line_includes_hint_only_on_error() {
    let ok = make_check("config", STATUS_OK, "fine", "No action needed.");
    assert_eq!(check_line(&ok), "[ok] config: fine");
    let err = make_check("config", STATUS_ERROR, "bad", "Fix it.");
    assert!(check_line(&err).contains("hint: Fix it."));
}

#[test]
fn split_staging_separates_recreate_leftovers() {
    let unused = vec![
        "docs__staging".to_string(),
        "other".to_string(),
        "x__staging".to_string(),
    ];
    let (staging, leftovers) = split_staging(&unused);
    assert_eq!(staging.len(), 2);
    assert_eq!(leftovers.len(), 1);
    assert_eq!(leftovers[0], "other");
}

#[test]
fn diff_collections_reports_missing_and_unused() {
    let existing = vec!["a".to_string(), "b".to_string()];
    let (present, unused) = diff_collections("a", &existing);
    assert!(present);
    assert_eq!(unused, vec!["b".to_string()]);

    let (present, unused) = diff_collections("z", &existing);
    assert!(!present);
    assert_eq!(unused, vec!["a".to_string(), "b".to_string()]);

    let (present, unused) = diff_collections("a", &[]);
    assert!(!present);
    assert!(unused.is_empty());
}

#[test]
fn exit_code_is_one_when_any_check_errors() {
    let checks = vec![
        make_check("config", "ok", "ok", "none"),
        make_check("corpus", "error", "missing", "fix"),
    ];
    assert_eq!(exit_code(&checks), 1);
    assert!(has_error(&checks));
}

#[test]
fn exit_code_is_zero_without_errors() {
    let checks = vec![
        make_check("config", "ok", "ok", "none"),
        make_check("corpus", "skip", "skipped", "none"),
    ];
    assert_eq!(exit_code(&checks), 0);
    assert!(!has_error(&checks));
}

#[test]
fn parse_collections_response_reads_names() {
    let value = json!({
        "result": {
            "collections": [
                { "name": "rag_poc_docs" },
                { "name": "other" }
            ]
        }
    });
    assert_eq!(
        parse_collections_response(&value).unwrap(),
        vec!["rag_poc_docs".to_string(), "other".to_string()]
    );
}

#[test]
fn parse_collections_response_rejects_missing_collections() {
    let value = json!({ "result": {} });
    assert!(parse_collections_response(&value).is_err());
}

#[test]
fn collection_summary_includes_points_and_status() {
    let info = json!({"result": {"points_count": 81, "status": "green"}});
    assert_eq!(collection_summary(&info), ", points_count=81, status=green");
    // 片方だけでも出す。
    let partial = json!({"result": {"points_count": 3}});
    assert_eq!(collection_summary(&partial), ", points_count=3");
    // 取得できない場合は空文字（メッセージを汚さない）。
    assert_eq!(collection_summary(&json!({"result": {}})), "");
}

#[test]
fn collection_dimension_reads_unnamed_vector_size() {
    let value = json!({
        "result": {
            "config": {
                "params": {
                    "vectors": {
                        "size": 1536,
                        "distance": "Cosine"
                    }
                }
            }
        }
    });
    assert_eq!(collection_dimension(&value), Some(1536));
}

#[test]
fn collection_dimension_reads_named_vector_size() {
    let value = json!({
        "result": {
            "config": {
                "params": {
                    "vectors": {
                        "text": { "size": 768, "distance": "Cosine" }
                    }
                }
            }
        }
    });
    assert_eq!(collection_dimension(&value), Some(768));
}

#[test]
fn collection_dimension_returns_none_for_missing_size() {
    let value = json!({
        "result": {
            "config": {
                "params": {
                    "vectors": { "distance": "Cosine" }
                }
            }
        }
    });
    assert_eq!(collection_dimension(&value), None);
}

fn spawn_single_http_response(status_line: &str, body: Vec<u8>) -> String {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let status_line = status_line.to_string();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let header = format!(
                "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    format!("http://{addr}")
}

#[test]
fn list_collections_rejects_oversized_response() {
    let base =
        spawn_single_http_response("200 OK", vec![b' '; MAX_QDRANT_DOCTOR_RESPONSE_BYTES + 16]);
    let cfg = ragcore::config::Config {
        qdrant_url: base,
        ..ragcore::config::Config::from_env().expect("config")
    };
    let endpoint = cfg.qdrant_endpoint().expect("url");
    let err = list_collections(&endpoint, 2.0).expect_err("oversized response must fail");
    assert!(err.contains("大きすぎます"), "unexpected: {err}");
}

#[test]
fn fetch_collection_rejects_oversized_response() {
    let base =
        spawn_single_http_response("200 OK", vec![b' '; MAX_QDRANT_DOCTOR_RESPONSE_BYTES + 16]);
    let cfg = ragcore::config::Config {
        qdrant_url: base,
        ..ragcore::config::Config::from_env().expect("config")
    };
    let endpoint = cfg.qdrant_endpoint().expect("url");
    let err = fetch_collection(&endpoint, "docs", 2.0).expect_err("oversized response must fail");
    assert!(err.contains("大きすぎます"), "unexpected: {err}");
}

#[test]
fn embedding_check_url_enforces_endpoint_validation() {
    let mut cfg = ragcore::config::Config::from_env().expect("config");
    cfg.cloud.enabled = false;
    cfg.allow_remote_endpoints = false;
    cfg.llama_server_url = "https://untrusted.example.invalid:8090".to_string();
    assert_eq!(embedding_check_url(&cfg), None);

    cfg.llama_server_url = "http://127.0.0.1:8090".to_string();
    assert_eq!(
        embedding_check_url(&cfg),
        Some("http://127.0.0.1:8090/v1/models".to_string())
    );

    cfg.cloud.enabled = true;
    cfg.cloud.base_url = "http://127.0.0.1:8090/v1".to_string();
    assert_eq!(
        embedding_check_url(&cfg),
        None,
        "cloud endpoint must require https"
    );
}
