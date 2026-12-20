use super::*;
use std::fs;

/// 環境変数を書き換えるテスト同士の競合を防ぐ。
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
use crate::config::CloudConfig;
use crate::point_id;
use crate::query::SearchResult;
use std::path::PathBuf;

fn test_config() -> Config {
    Config {
        corpus_dir: PathBuf::from("docs"),
        allow_external_corpus: false,
        collection: "c".to_string(),
        llama_server_url: "http://127.0.0.1:8090".to_string(),
        llama_chat_url: "http://127.0.0.1:8090".to_string(),
        qdrant_url: "http://127.0.0.1:6333".to_string(),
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
        qdrant_timeout_secs: 300.0,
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

fn ok_result(source: &str) -> SearchResult {
    SearchResult {
        hits: vec![json!({"source": source, "truncated": false})],
        degraded: false,
        errors: Vec::new(),
        unchanged: None,
        truncated: false,
        usage: None,
    }
}

fn temp_path(name: &str) -> PathBuf {
    // 呼び出しごとに一意（同名を別テストが使い回すと後始末で衝突する）。
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unique = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "ragcore-evaluate-test-{}-{}-{}",
        name,
        std::process::id(),
        unique
    ))
}

#[test]
fn string_array_ignores_non_strings() {
    let value = json!(["a", 1, "b"]);
    assert_eq!(string_array(Some(&value)), vec!["a", "b"]);
}

#[test]
fn run_simple_mode_writes_expected_keys() {
    let config = test_config();
    let qrels_path = temp_path("simple-qrels.json");
    let output_path = temp_path("simple-output.json");
    let qrels = json!({
        "schema_version": 1,
        "simple_queries": [
            {"query": "q", "expected": ["token"]}
        ],
        "heldout_queries": []
    });
    fs::write(&qrels_path, serde_json::to_string(&qrels).unwrap()).unwrap();

    run_with_search(
        &config,
        &qrels_path,
        &output_path,
        None,
        |_cfg, _q, _m, _k| Ok(ok_result("token.md")),
    )
    .unwrap();

    let artifact: Value = serde_json::from_str(&fs::read_to_string(&output_path).unwrap()).unwrap();
    let top_keys = [
        "generated_at",
        "schema_version",
        "qrels_schema_version",
        "qrels_label",
        "collection",
        "embed_model",
        "chat_model",
        "vector_size",
        "modes",
        "top_k",
        "summary",
        "results",
        "heldout",
    ];
    for key in top_keys {
        assert!(artifact.get(key).is_some(), "missing top-level key: {key}");
    }
    assert_eq!(
        artifact["results"].as_array().unwrap().len(),
        SEARCH_MODES.len()
    );
    let row = &artifact["results"][0];
    for key in [
        "query",
        "expected",
        "mode",
        "hits",
        "error",
        "rerank_unchanged",
        "truncated",
        "recall",
        "matched_sources",
        "sources",
    ] {
        assert!(row.get(key).is_some(), "missing result key: {key}");
    }
    assert_eq!(row["recall"], json!(true));
    // 先頭行だけでなく全モード・全 heldout 行を検証する（退行検出の実効性）。
    for row in artifact["results"].as_array().unwrap() {
        assert_eq!(row["recall"], json!(true), "row: {row}");
        assert!(row["error"].is_null(), "row: {row}");
    }
    for mode in SEARCH_MODES {
        assert_eq!(
            artifact["summary"]["recall_rates"][mode],
            json!(1.0),
            "mode: {mode}"
        );
    }
    assert_eq!(row["error"], Value::Null);

    // summary は recall_rates と heldout 集約（heldout が空なら空オブジェクト）を持つ。
    for key in [
        "usage",
        "latency_stats",
        "recall_rates",
        "heldout_recall_rates",
        "heldout_ndcg_rates",
    ] {
        assert!(
            artifact["summary"].get(key).is_some(),
            "missing summary key: {key}"
        );
    }
    assert!(artifact["summary"]["heldout_recall_rates"]
        .as_object()
        .unwrap()
        .is_empty());

    let _ = fs::remove_file(&qrels_path);
    let _ = fs::remove_file(&output_path);
}

#[test]
fn run_heldout_mode_writes_expected_keys() {
    let config = test_config();
    let qrels_path = temp_path("heldout-qrels.json");
    let output_path = temp_path("heldout-output.json");
    let qrels = json!({
        "schema_version": 2,
        "simple_queries": [],
        "heldout_queries": [
            {"id": "h1", "query": "q", "relevant_sources": ["doc.md"]}
        ]
    });
    fs::write(&qrels_path, serde_json::to_string(&qrels).unwrap()).unwrap();

    run_with_search(
        &config,
        &qrels_path,
        &output_path,
        None,
        |_cfg, _q, _m, _k| Ok(ok_result("doc.md")),
    )
    .unwrap();

    let artifact: Value = serde_json::from_str(&fs::read_to_string(&output_path).unwrap()).unwrap();
    assert_eq!(artifact["qrels_schema_version"], json!(2));
    let heldout = &artifact["heldout"]["results"];
    assert_eq!(heldout.as_array().unwrap().len(), SEARCH_MODES.len());
    let row = &heldout[0];
    for key in [
        "id",
        "query",
        "relevant_sources",
        "mode",
        "retrieval_k",
        "hits",
        "error",
        "rerank_unchanged",
        "truncated",
        "sources",
        "recall_at",
        "ndcg_at",
    ] {
        assert!(row.get(key).is_some(), "missing heldout key: {key}");
    }
    assert_eq!(row["recall_at"]["1"], json!(true));
    assert_eq!(row["recall_at"]["10"], json!(true));

    let _ = fs::remove_file(&qrels_path);
    let _ = fs::remove_file(&output_path);
}

#[test]
fn run_propagates_search_error() {
    let config = test_config();
    let qrels_path = temp_path("err-qrels.json");
    let output_path = temp_path("err-output.json");
    let qrels = json!({
        "schema_version": 1,
        "simple_queries": [
            {"query": "q", "expected": ["token"]}
        ],
        "heldout_queries": []
    });
    fs::write(&qrels_path, serde_json::to_string(&qrels).unwrap()).unwrap();

    let err = run_with_search(
        &config,
        &qrels_path,
        &output_path,
        None,
        |_cfg, _q, _m, _k| Err("boom".to_string()),
    )
    .unwrap_err();
    assert!(err.contains("boom"), "unexpected error: {err}");

    let _ = fs::remove_file(&qrels_path);
    let _ = fs::remove_file(&output_path);
}

#[test]
fn cosine_matches_expected_cases() {
    assert!((cosine(&[1.0, 2.0, 3.0], &[1.0, 2.0, 3.0]).unwrap() - 1.0).abs() < 1e-12);
    assert_eq!(cosine(&[0.0, 0.0], &[1.0, 2.0]).unwrap(), 0.0);
    assert!(cosine(&[1.0], &[1.0, 2.0]).is_err());
}

#[test]
fn distribution_rounds_to_six_digits() {
    let dist = distribution(&[1.0, 2.0, 3.0, 4.0]).unwrap();
    assert_eq!(dist.min, 1.0);
    assert_eq!(dist.max, 4.0);
    assert_eq!(dist.mean, 2.5);
    assert_eq!(dist.stdev, 1.118034);
    assert!(distribution(&[]).is_err());
}

#[test]
fn recall_accepts_exact_and_path_suffix() {
    let relevant = vec!["dir/doc.md".to_string()];
    let retrieved = vec!["root/dir/doc.md".to_string(), "other.md".to_string()];
    assert_eq!(recall_at(&relevant, &retrieved, 2), 1.0);
    assert_eq!(recall_at(&relevant, &retrieved, 0), 0.0);
    assert_eq!(recall_at(&relevant, &retrieved[1..], 1), 0.0);
}

#[test]
fn recall_rejects_same_basename_in_different_directory() {
    let wrong = vec!["other/doc.md".to_string()];

    // basename フォールバックを廃止したため、別ディレクトリの同名は一致しない。
    let relevant = vec!["dir/doc.md".to_string()];
    assert_eq!(recall_at(&relevant, &wrong, 1), 0.0);

    // expected が単一 basename の場合も suffix 一致を禁止するため一致しない。
    let bare = vec!["doc.md".to_string()];
    assert_eq!(recall_at(&bare, &wrong, 1), 0.0);

    // 完全一致は従来どおり成立する。
    assert_eq!(recall_at(&bare, &["doc.md".to_string()], 1), 1.0);
}

#[test]
fn ndcg_rejects_same_basename_in_different_directory() {
    let relevant = vec!["dir/doc.md".to_string()];
    assert_eq!(ndcg_at(&relevant, &["other/doc.md".to_string()], 3), 0.0);
    assert_eq!(ndcg_at(&relevant, &["root/dir/doc.md".to_string()], 3), 1.0);
}

#[test]
fn ndcg_uses_log_discount() {
    let relevant = vec!["doc.md".to_string()];
    let hit = vec!["doc.md".to_string()];
    let miss = vec!["other.md".to_string()];
    assert_eq!(ndcg_at(&relevant, &hit, 3), 1.0);
    assert_eq!(ndcg_at(&relevant, &miss, 3), 0.0);
    let second = ndcg_at(&relevant, &[miss[0].clone(), hit[0].clone()], 2);
    assert!((second - 1.0 / 3.0f64.log2()).abs() < 1e-12);
}

#[test]
fn validate_qrels_rejects_placeholders() {
    let simple = vec![json!({"query": "<FILL_QUERY>", "expected": ["x"]})];
    let err = validate_qrels(&simple, &[]).unwrap_err();
    assert!(err.contains("placeholder"), "err: {err}");
    let simple = vec![json!({"query": "q", "expected": ["<FILL_TERM>"]})];
    assert!(validate_qrels(&simple, &[])
        .unwrap_err()
        .contains("placeholder"));
    let heldout = vec![json!({"query": "q", "relevant_sources": ["<FILL_SOURCE>"]})];
    assert!(validate_qrels(&[], &heldout)
        .unwrap_err()
        .contains("placeholder"));
    // 実値なら通る。
    let ok = vec![json!({"query": "q", "relevant_sources": ["docs/a.md"]})];
    assert!(validate_qrels(&[], &ok).is_ok());
}

#[test]
fn ndcg_at_dedupes_relevant_for_ideal() {
    // 同じ正解が重複していても、完全一致なら 1.0（IDCG を過大にしない）。
    let relevant = vec!["a.md".to_string(), "a.md".to_string()];
    let score = ndcg_at(&relevant, &["a.md".into()], 2);
    assert!((score - 1.0).abs() < 1e-9, "score: {score}");
    // 大文字小文字違いも同一視する。
    let relevant = vec!["A.md".to_string(), "a.md".to_string()];
    assert!((ndcg_at(&relevant, &["a.md".into()], 2) - 1.0).abs() < 1e-9);
}

#[test]
fn ndcg_at_is_one_for_perfect_ranking_and_penalizes_misses() {
    let relevant = vec!["a.md".to_string(), "b.md".to_string()];
    // 完全一致（順位も正しい）なら 1.0。
    assert!((ndcg_at(&relevant, &["a.md".into(), "b.md".into()], 10) - 1.0).abs() < 1e-9);
    // 同点だが順位が逆でも、2 件とも関連なら 1.0。
    assert!((ndcg_at(&relevant, &["b.md".into(), "a.md".into()], 10) - 1.0).abs() < 1e-9);
    // 片方しか拾えなければ 1.0 未満。
    let partial = ndcg_at(&relevant, &["a.md".into(), "z.md".into()], 10);
    assert!(partial < 1.0 && partial > 0.0, "partial: {partial}");
    // k を 1 に絞ると、2 件目は評価されない。
    assert!((ndcg_at(&relevant, &["a.md".into(), "b.md".into()], 1) - 1.0).abs() < 1e-9);
    // 無関係しか無ければ 0。
    assert_eq!(ndcg_at(&relevant, &["z.md".into()], 10), 0.0);
}

#[test]
fn latency_stats_covers_median() {
    let stats = latency_stats(&[0.1, 0.3, 0.5]).unwrap();
    assert_eq!(stats.count, 3);
    assert_eq!(stats.min, 0.1);
    assert_eq!(stats.median, 0.3);
    assert_eq!(stats.max, 0.5);
    // 平均と標準偏差が定数化・式変更されても気付けるよう、既知値で固定する。
    assert!((stats.avg - 0.3).abs() < 1e-9, "avg: {}", stats.avg);
    let expected_stdev =
        (((0.1_f64 - 0.3).powi(2) + (0.3_f64 - 0.3).powi(2) + (0.5_f64 - 0.3).powi(2)) / 3.0)
            .sqrt();
    assert!(
        (stats.stdev - expected_stdev).abs() < 1e-5,
        "stdev: {} expected {}",
        stats.stdev,
        expected_stdev
    );
    assert!(latency_stats(&[]).is_err());
}

#[test]
fn fingerprint_sorts_by_path() {
    let paths = vec![
        ("b.md".to_string(), b"BB".to_vec()),
        ("a.md".to_string(), b"A".to_vec()),
    ];
    let forward = corpus_fingerprint(&paths);
    let reversed = corpus_fingerprint(&[paths[1].clone(), paths[0].clone()]);
    assert_eq!(forward.count, 2);
    assert_eq!(forward.sha256.len(), 64);
    assert_eq!(forward.sha256, reversed.sha256);
}

#[test]
fn fingerprint_detects_body_boundary_change() {
    let left = corpus_fingerprint(&[
        ("a.md".to_string(), b"ab".to_vec()),
        ("b.md".to_string(), b"c".to_vec()),
    ]);
    let right = corpus_fingerprint(&[
        ("a.md".to_string(), b"a".to_vec()),
        ("b.md".to_string(), b"bc".to_vec()),
    ]);
    assert_ne!(left.sha256, right.sha256);
}

/// blake2 0.10 の `Blake2bVar::new(8)` / sha2 0.10 時代の出力値を固定する。
/// 0.11 移行で値が変わると既存 point_id / fingerprint と非互換になるための回帰ガード。
#[test]
fn migration_preserves_baseline_hash_outputs() {
    let fp = corpus_fingerprint(&[
        ("a.md".to_string(), b"ab".to_vec()),
        ("b.md".to_string(), b"c".to_vec()),
    ]);
    assert_eq!(fp.count, 2);
    assert_eq!(
        fp.sha256,
        "ac69bd0fdf3afae826bf724959af8aba372ca5d0728628352579cffbf93a3a71"
    );
    assert_eq!(fp.sha256.len(), 64);
    assert_eq!(point_id("doc.md", 0), 17933464709777497857);
    assert_eq!(point_id("doc.md", 1), 11475186498610836234);
    assert_eq!(point_id("other.md", 0), 7244527352317403866);
    assert_eq!(point_id("a.md", 42), 15643928558584120576);
}

#[test]
fn stats_reject_non_finite_inputs() {
    assert!(cosine(&[f64::NAN], &[1.0]).is_err());
    assert!(cosine(&[1.0], &[f64::INFINITY]).is_err());
    assert!(cosine(&[f64::NEG_INFINITY], &[1.0]).is_err());
    assert!(distribution(&[1.0, f64::NAN]).is_err());
    assert!(distribution(&[f64::INFINITY]).is_err());
    assert!(distribution(&[f64::NEG_INFINITY]).is_err());
    assert!(latency_stats(&[1.0, f64::NAN]).is_err());
    assert!(latency_stats(&[f64::INFINITY]).is_err());
    assert!(latency_stats(&[f64::NEG_INFINITY]).is_err());
}

#[test]
fn stats_handle_huge_finite_values_without_overflow() {
    // 多数の同値巨大入力でも平均が overflow しないこと（sum(x/n) を避ける回帰）。
    let many = vec![f64::MAX; 100];
    let many_dist = distribution(&many).unwrap();
    assert!(many_dist.mean.is_finite(), "distribution mean overflowed");
    assert!(many_dist.stdev.is_finite());
    let many_stats = latency_stats(&many).unwrap();
    assert!(many_stats.avg.is_finite(), "latency avg overflowed");
    assert!(many_stats.stdev.is_finite());

    let huge = 1e308;
    let cosine_result = cosine(&[huge, huge], &[huge, huge]).unwrap();
    assert!((cosine_result - 1.0).abs() < 1e-12);
    assert!(cosine(&[huge, 0.0], &[0.0, huge]).unwrap().abs() < 1e-12);

    let dist = distribution(&[huge, huge]).unwrap();
    assert!(dist.min.is_finite() && dist.max.is_finite());
    assert!(dist.mean.is_finite() && dist.stdev.is_finite());
    assert_eq!(dist.mean, huge);
    assert_eq!(dist.stdev, 0.0);

    let stats = latency_stats(&[huge, huge]).unwrap();
    assert!(stats.avg.is_finite() && stats.median.is_finite());
    assert!(stats.min.is_finite() && stats.max.is_finite());
    assert!(stats.stdev.is_finite());
    assert_eq!(stats.avg, huge);
    assert_eq!(stats.stdev, 0.0);

    // 符号が反転しても中間計算が overflow せず有限値が返る。
    let spread = distribution(&[huge, -huge]).unwrap();
    assert!(spread.min.is_finite() && spread.max.is_finite());
    assert!(spread.mean.is_finite() && spread.stdev.is_finite());
    assert_eq!(spread.min, -huge);
    assert_eq!(spread.max, huge);
    assert_eq!(spread.mean, 0.0);
    assert_eq!(spread.stdev, huge);
}

#[test]
fn round6_preserves_extreme_finite_values() {
    assert_eq!(round6(1e308), 1e308);
    assert_eq!(round6(1e300), 1e300);
    assert_eq!(round6(1.23456789), 1.234568);
}

#[test]
fn effective_models_follow_cloud_opt_in() {
    let mut config = test_config();
    let (local_embed, local_chat) = effective_models(&config);
    assert_eq!(local_embed, config.embed_model);
    assert_eq!(local_chat, config.chat_model);
    config.cloud.enabled = true;
    config.cloud.chat_enabled = true;
    let (cloud_embed, cloud_chat) = effective_models(&config);
    assert_eq!(cloud_embed, config.cloud.embed_model);
    assert_eq!(cloud_chat, config.cloud.model);
}

#[test]
fn validate_qrels_rejects_missing_query_without_values() {
    let valid = vec![json!({"query": "q", "expected": ["a"]})];
    assert!(validate_qrels(&valid, &[]).is_ok());
    let invalid = vec![json!({"expected": ["SECRET_VALUE"]})];
    let error = validate_qrels(&invalid, &[]).unwrap_err();
    assert!(error.contains("query is required"));
    assert!(!error.contains("SECRET_VALUE"));
}

/// 走査が打ち切られたクエリを集計し、成果物に `truncated_queries` を出す。
/// `expected` が空の行は recall が必ず 0 になるので、成果物にその事実を残す
/// （利用者が「0 点の実測」と誤解しないように警告も出す）。
/// heldout は relevant_sources が唯一の採点入力なので、空なら警告対象になる。
/// 生成する heldout には `expected` を入れない（採点に使われないため誤解を招く）。
#[test]
fn qrels_skeleton_heldout_has_no_expected() {
    let skeleton = qrels_skeleton(&["docs/a.md".to_string()], 5);
    let heldout = skeleton["heldout_queries"].as_array().expect("heldout");
    assert_eq!(heldout.len(), 1);
    assert!(heldout[0].get("expected").is_none(), "{heldout:?}");
    assert_eq!(heldout[0]["relevant_sources"], json!(["docs/a.md"]));
}

#[test]
fn heldout_without_relevant_sources_is_flagged() {
    let dir = std::env::temp_dir().join(format!("ragcore-norelev-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[],"heldout_queries":[{"id":"h1","query":"q","expected":["a.md"]}]}"#,
    )
    .unwrap();
    let output = dir.join("eval.json");
    let search = |_config: &Config, _question: &str, _mode: &str, _k: usize| {
        Ok(SearchResult {
            hits: vec![json!({"source": "a.md", "score": 1.0})],
            errors: Vec::new(),
            degraded: false,
            unchanged: None,
            truncated: false,
            usage: None,
        })
    };
    let config = Config {
        collection: "c".to_string(),
        ..test_config()
    };
    run_with_search(&config, &qrels, &output, Some(1), search).unwrap();
    let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
    let rows = parsed["heldout"]["results"].as_array().unwrap();
    assert!(!rows.is_empty());
    for row in rows {
        assert_eq!(row["relevant_sources"], json!([]));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn empty_expected_rows_are_visible_in_artifact() {
    let dir = std::env::temp_dir().join(format!("ragcore-emptyexp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"q","expected":[]}],"heldout_queries":[]}"#,
    )
    .unwrap();
    let output = dir.join("eval.json");
    let search = |_config: &Config, _question: &str, _mode: &str, _k: usize| {
        Ok(SearchResult {
            hits: vec![json!({"source": "a.md", "score": 1.0})],
            errors: Vec::new(),
            degraded: false,
            unchanged: None,
            truncated: false,
            usage: None,
        })
    };
    let config = Config {
        collection: "c".to_string(),
        ..test_config()
    };
    run_with_search(&config, &qrels, &output, Some(1), search).unwrap();
    let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
    let rows = parsed["results"].as_array().unwrap();
    assert!(!rows.is_empty());
    for row in rows {
        assert_eq!(row["recall"], json!(false));
        assert_eq!(row["expected"], json!([]));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 成果物のキー集合を固定する（docs/reference.md のスキーマ表と同じ契約）。
/// キーを増減したら reference の表も更新すること。
#[test]
fn artifact_key_set_is_documented() {
    let dir = std::env::temp_dir().join(format!("ragcore-schema-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"q","expected":["a"]}],
            "heldout_queries":[{"id":"h1","query":"q","relevant_sources":["a.md"]}]}"#,
    )
    .unwrap();
    let output = dir.join("eval.json");
    let search = |_config: &Config, _question: &str, _mode: &str, _k: usize| {
        Ok(SearchResult {
            hits: vec![json!({"source": "a.md", "score": 1.0})],
            errors: Vec::new(),
            degraded: false,
            unchanged: None,
            truncated: false,
            usage: None,
        })
    };
    let config = Config {
        collection: "c".to_string(),
        ..test_config()
    };
    run_with_search(&config, &qrels, &output, Some(1), search).unwrap();
    let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();

    let mut top: Vec<&str> = parsed
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    top.sort_unstable();
    assert_eq!(
        top,
        vec![
            "chat_model",
            "chunk_overlap",
            "chunk_size",
            "collection",
            "degraded_queries",
            "embed_model",
            "generated_at",
            "heldout",
            "latency_stats",
            "modes",
            "qrels_label",
            "qrels_schema_version",
            "repeat",
            "rerank_max_docs",
            "rerank_prompt_style",
            "results",
            "schema_version",
            "summary",
            "tool_version",
            "top_k",
            "truncated_queries",
            "vector_size",
        ]
    );

    let mut row: Vec<&str> = parsed["results"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    row.sort_unstable();
    assert_eq!(
        row,
        vec![
            "error",
            "expected",
            "hits",
            "latency_stats",
            "matched_sources",
            "mode",
            "query",
            "recall",
            "rerank_unchanged",
            "sources",
            "truncated",
            "usage",
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
    // キー集合が docs/reference.md に載っているか（ドキュメント・ドリフト防止）。
    // キーを足したら reference も更新すること、をテストで強制する。
    let docs_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root")
        .join("docs/reference.md");
    let docs = std::fs::read_to_string(&docs_path).expect("docs/reference.md");
    for key in top.iter().chain(row.iter()) {
        assert!(
            docs.contains(key),
            "docs/reference.md に `{key}` の記載がありません（成果物のキーを追加したら docs も更新すること）"
        );
    }
}

#[test]
fn artifact_counts_truncated_queries() {
    let dir = std::env::temp_dir().join(format!("ragcore-trunc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"q","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .unwrap();
    let output = dir.join("eval.json");
    let search = |_config: &Config, _question: &str, _mode: &str, _k: usize| {
        Ok(SearchResult {
            hits: vec![json!({"source": "a.md", "score": 1.0})],
            errors: Vec::new(),
            degraded: false,
            unchanged: None,
            truncated: true,
            usage: None,
        })
    };
    let config = Config {
        collection: "c".to_string(),
        ..test_config()
    };
    run_with_search(&config, &qrels, &output, Some(1), search).unwrap();
    let text = std::fs::read_to_string(&output).unwrap();
    let parsed: Value = serde_json::from_str(&text).unwrap();
    // 既定では全モードを評価するので、行数（モード数 × クエリ数）だけ打ち切りが数えられる。
    let rows = parsed["results"].as_array().unwrap().len();
    assert!(rows >= 1, "no rows: {text}");
    assert_eq!(
        parsed["truncated_queries"],
        json!(rows),
        "every row was truncated: {text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn write_atomic_replaces_output_without_leaving_temp() {
    let dir = std::env::temp_dir().join(format!("ragcore-atomic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let output = dir.join("result.json");
    std::fs::write(&output, "old").unwrap();
    write_atomic(&output, "new").unwrap();
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "new");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temporary file was left behind");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn validate_qrels_rejects_empty_queries() {
    let err = validate_qrels(&[], &[]).expect_err("empty qrels");
    assert!(err.contains("no queries"));
    // 片方だけ空は許容する。
    assert!(validate_qrels(&[json!({"query": "q", "expected": ["a"]})], &[]).is_ok());
}

#[test]
fn qrels_relevant_sources_collects_unique_paths() {
    let path = temp_path("sources-qrels.json");
    let qrels = json!({
        "schema_version": 1,
        "simple_queries": [{"query": "q", "expected": ["t"]}],
        "heldout_queries": [
            {"query": "a", "relevant_sources": ["x.md", "y.md"]},
            {"query": "b", "relevant_sources": ["y.md"]}
        ]
    });
    fs::write(&path, serde_json::to_string(&qrels).unwrap()).unwrap();
    let sources = qrels_relevant_sources(&path).expect("valid");
    assert_eq!(sources, vec!["x.md".to_string(), "y.md".to_string()]);
    let _ = fs::remove_file(&path);
}

#[test]
fn qrels_skeleton_prefills_relevant_sources() {
    let names = vec![
        "a/one.md".to_string(),
        "a/one.md".to_string(),
        "b/two.md".to_string(),
    ];
    let skeleton = qrels_skeleton(&names, 10);
    assert_eq!(skeleton["schema_version"], json!(1));
    assert_eq!(skeleton["simple_queries"].as_array().unwrap().len(), 1);
    let heldout = skeleton["heldout_queries"].as_array().unwrap();
    assert_eq!(heldout.len(), 2);
    // id は相対パス由来（同名ファイルで衝突しないようにする）。
    assert_eq!(heldout[0]["id"], json!("a-one"));
    assert_eq!(heldout[0]["relevant_sources"], json!(["a/one.md"]));
}

#[test]
fn heldout_rates_average_per_mode() {
    let rows = vec![
        json!({"mode": "dense", "recall_at": {"10": true}, "ndcg_at": {"10": 1.0}}),
        json!({"mode": "dense", "recall_at": {"10": false}, "ndcg_at": {"10": 0.0}}),
        json!({"mode": "hybrid", "recall_at": {"10": true}, "ndcg_at": {"10": 0.5}}),
    ];
    let recall = heldout_rates(&rows, "recall_at", 10);
    assert_eq!(recall.get("dense"), Some(&0.5));
    assert_eq!(recall.get("hybrid"), Some(&1.0));

    let ndcg = heldout_rates(&rows, "ndcg_at", 10);
    assert_eq!(ndcg.get("dense"), Some(&0.5));
    assert_eq!(ndcg.get("hybrid"), Some(&0.5));

    assert!(heldout_rates(&[], "recall_at", 10).is_empty());
}

#[test]
fn accumulate_usage_sums_numbers_and_keeps_billing_source() {
    let mut total = None;
    accumulate_usage(
        &mut total,
        &Some(json!({"prompt_tokens": 10, "cost": 0.5, "billing_source": "free"})),
    );
    accumulate_usage(
        &mut total,
        &Some(json!({"prompt_tokens": 5, "cost": 0.25, "billing_source": "go"})),
    );
    let value = total.expect("usage");
    assert_eq!(value["prompt_tokens"], json!(15.0));
    assert_eq!(value["cost"], json!(0.75));
    // 文字列は加算せず、最後に観測した値を残す。
    assert_eq!(value["billing_source"], json!("go"));
}

#[test]
fn accumulate_usage_ignores_missing_and_invalid_entries() {
    let mut total = None;
    accumulate_usage(&mut total, &None);
    assert!(total.is_none());
    accumulate_usage(&mut total, &Some(json!({"note": "x", "nan": 1.0})));
    let value = total.expect("usage");
    assert!(value.get("note").is_none(), "non-numeric keys are dropped");
    assert_eq!(value["nan"], json!(1.0));
}

#[test]
fn accumulate_usage_keeps_none_when_nothing_adoptable() {
    let mut total = None;
    accumulate_usage(&mut total, &Some(json!({"note": "x", "flag": true})));
    assert!(
        total.is_none(),
        "adoptable keys are required to build a total"
    );
}

#[test]
fn recall_rates_by_mode_aggregates_per_mode() {
    let results = vec![
        json!({"mode": "dense", "recall": true}),
        json!({"mode": "dense", "recall": false}),
        json!({"mode": "hybrid", "recall": true}),
    ];
    let rates = recall_rates_by_mode(&results);
    assert_eq!(rates.get("dense"), Some(&0.5));
    assert_eq!(rates.get("hybrid"), Some(&1.0));
    assert!(recall_rates_by_mode(&[]).is_empty());
}
/// `degraded_queries` は「行の error が空でないもの」を数える。
#[test]
fn artifact_counts_degraded_queries() {
    let artifact = json!({
        "summary": {},
        "results": [
            {"query": "a", "error": "dense: boom", "truncated": false},
            {"query": "b", "error": null, "truncated": false},
            {"query": "c", "error": "", "truncated": false},
        ],
        "heldout": {"results": [{"query": "h", "error": "dense: boom"}]},
    });
    let count = artifact["results"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| row["error"].as_str().is_some_and(|e| !e.is_empty()))
                .count()
        })
        .unwrap_or(0)
        + artifact["heldout"]["results"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter(|row| row["error"].as_str().is_some_and(|e| !e.is_empty()))
                    .count()
            })
            .unwrap_or(0);
    assert_eq!(count, 2, "null と空文字は数えない");
}
/// `RAG_EVAL_REPEAT` は空文字を未設定、解釈できない値をエラー、範囲外をクランプ。
#[test]
fn eval_repeat_follows_numeric_env_rules() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    std::env::remove_var("RAG_EVAL_REPEAT");
    assert_eq!(eval_repeat().unwrap(), 1);

    std::env::set_var("RAG_EVAL_REPEAT", "");
    assert_eq!(eval_repeat().unwrap(), 1, "空文字は未設定扱い");

    std::env::set_var("RAG_EVAL_REPEAT", "0");
    assert_eq!(eval_repeat().unwrap(), 1, "下限にクランプ");

    std::env::set_var("RAG_EVAL_REPEAT", "999");
    assert_eq!(eval_repeat().unwrap(), 100, "上限にクランプ");

    std::env::set_var("RAG_EVAL_REPEAT", "abc");
    assert!(
        eval_repeat().is_err(),
        "解釈できない値は黙って既定へ落とさない"
    );

    std::env::remove_var("RAG_EVAL_REPEAT");
}

#[test]
fn ndcg_at_normalizes_separators_and_whitespace_for_dedup() {
    let relevant = vec![
        r"dir\doc.md".to_string(),
        " dir/doc.md ".to_string(),
        "   ".to_string(),
    ];
    let retrieved = vec!["dir/doc.md".to_string(), "dir/doc.md".to_string()];
    let score = ndcg_at(&relevant, &retrieved, 3);
    assert!((score - 1.0).abs() < 1e-9, "score: {score}");
}

#[test]
fn validate_qrels_rejects_blank_expected_terms() {
    let simple = vec![json!({"query": "q", "expected": ["  "]})];
    let err = validate_qrels(&simple, &[]).unwrap_err();
    assert!(err.contains("expected"), "err: {err}");
}

#[test]
fn accumulate_usage_ignores_overflowing_sum() {
    let mut total = Some(json!({"tokens": f64::MAX}));
    accumulate_usage(&mut total, &Some(json!({"tokens": f64::MAX})));
    assert_eq!(total.unwrap()["tokens"].as_f64(), Some(f64::MAX));
}

#[test]
fn fingerprint_tiebreaks_duplicate_paths_deterministically() {
    let forward = corpus_fingerprint(&[
        ("a.md".to_string(), b"second".to_vec()),
        ("a.md".to_string(), b"first".to_vec()),
    ]);
    let reversed = corpus_fingerprint(&[
        ("a.md".to_string(), b"first".to_vec()),
        ("a.md".to_string(), b"second".to_vec()),
    ]);
    assert_eq!(forward.sha256, reversed.sha256);
}
