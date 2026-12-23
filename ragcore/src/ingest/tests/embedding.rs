use super::*;

#[test]
fn cloud_path_uses_resolved_embed_dimension() {
    let mut config = test_config();
    assert_eq!(resolved_vector_size(&config), 2048);

    config.cloud.enabled = true;
    config.cloud.embed_model = "text-embedding-3-small".to_string();
    config.vector_size = 1536;
    assert_eq!(resolved_vector_size(&config), 1536);

    config.cloud.embed_dimension = Some(4096);
    assert_eq!(resolved_vector_size(&config), 4096);
}

/// staging 名は `collection + "__staging"` の固定ルール（HTTP なし）。
#[test]
fn staging_collection_name_is_fixed() {
    assert_eq!(staging_collection_name("docs"), "docs__staging");
    assert_eq!(staging_collection_name(""), "__staging");
    assert_eq!(
        staging_collection_name("my-collection"),
        "my-collection__staging"
    );
    // 元コレクション名と衝突しないこと。
    assert_ne!(staging_collection_name("docs"), "docs");
}

/// 元コレクション削除判定は 3 条件すべてが揃ったときだけ真。
#[test]
fn original_is_deleted_only_after_full_staging_success() {
    assert!(may_delete_original(true, true, true));
    // いずれか 1 つでも欠けたら元コレクションを削除しない。
    assert!(!may_delete_original(false, true, true));
    assert!(!may_delete_original(true, false, true));
    assert!(!may_delete_original(true, true, false));
    assert!(!may_delete_original(false, false, false));
}

/// 削除後の残存 ID が昇格済み ID のサブセットかどうかを純粋に判定する。
#[test]
fn remaining_ids_are_subset_of_promoted_ids() {
    let promoted = vec![1u64, 2, 3];
    // 昇格済み ID だけが残っていれば成功（順序・重複は問わない）。
    assert!(remaining_ids_are_subset_of(&[3u64, 1, 2, 2], &promoted));
    assert!(remaining_ids_are_subset_of(&[] as &[u64], &promoted));
    // 昇格に含まれない ID が 1 件でも残れば失敗（検知可能な残存）。
    assert!(!remaining_ids_are_subset_of(&[1u64, 99], &promoted));
    assert!(!remaining_ids_are_subset_of(&[99u64], &promoted));
    // 昇格側が空なら、1 件でも残っていれば失敗。
    assert!(!remaining_ids_are_subset_of(&[1u64], &[] as &[u64]));
    // Value と u64 の混在でも id フィールドで判定できること。
    let promoted_values = vec![json!({ "id": 1 }), json!({ "id": 2 })];
    assert!(remaining_ids_are_subset_of(&[1u64, 2], &promoted_values));
    assert!(!remaining_ids_are_subset_of(
        &[json!({ "id": 3 })],
        &promoted_values
    ));
}

/// 失敗文言は固定で、パス・URL・本文・認証情報を含まない。
#[test]
fn staging_failure_error_is_fixed_and_sanitized() {
    let err = staging_failure_error();
    assert_eq!(
        err,
        "再作成中に失敗しました。元コレクションは一部更新されている可能性があります（staging が残っている可能性があります）"
    );
    assert!(!err.contains('/'));
    assert!(!err.contains("http"));
    assert!(!err.contains("secret"));
}

/// 昇格段階名は固定列挙で、値・URL・本文・認証情報を含まない。
#[test]
fn promote_stage_names_are_fixed_and_sanitized() {
    let names = [
        PromoteStage::PromoteUpsert.name(),
        PromoteStage::PruneObsolete.name(),
        PromoteStage::VerifyRemaining.name(),
        PromoteStage::CleanupStaging.name(),
    ];
    assert_eq!(
        names,
        [
            "promote_upsert",
            "prune_obsolete",
            "verify_remaining",
            "cleanup_staging"
        ]
    );
    for name in names {
        assert!(!name.contains('/'));
        assert!(!name.contains(':'));
        assert!(!name.contains("secret"));
        assert!(!name.contains("http"));
        assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    }
}

/// 失敗時の回復案内は固定文言で、秘密情報を含まない。
#[test]
fn promote_recovery_hint_is_fixed_and_sanitized() {
    const HINT: &str = "staging が残っている可能性があるので再実行で回復できる場合があります";
    assert!(!HINT.contains('/'));
    assert!(!HINT.contains("http"));
    assert!(!HINT.contains("secret"));
    // 各段階の失敗文言は既存の固定文言と同一（段階名はログ側にのみ出る）。
    for stage in [
        PromoteStage::PromoteUpsert,
        PromoteStage::PruneObsolete,
        PromoteStage::VerifyRemaining,
        PromoteStage::CleanupStaging,
    ] {
        let err = promote_failure(stage);
        assert_eq!(err, staging_failure_error());
    }
}

/// `--recreate` でも既存チェックポイントを全キーで置き換える（空にしない）。
///
/// recreate は差分スキップこそしないが、完了時に promote がチェックポイントを
/// 全キーで書き直す。ここでキーを集めないと `keys: []` になり、次回が全量再埋め込みになる。
#[test]
fn recreate_rewrites_checkpoint_with_all_keys_against_fakes() {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    let dir = std::env::temp_dir().join(format!(
        "ragcore-ingest-recreate-checkpoint-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    std::fs::write(corpus.join("a.md"), "# 見出し\n\n本文です。\n").unwrap();

    // llama-server: 埋め込み 1 件につき 2 次元のベクトルを返す。
    let (llama_url, _llama_handle) = spawn_test_server(usize::MAX, |method, path, _body| {
        assert_eq!(method, "POST");
        assert!(path.ends_with("/v1/embeddings"));
        (
            200,
            r#"{"data":[{"index":0,"embedding":[0.1,0.2]}]}"#.to_string(),
        )
    });

    // Qdrant: upsert された point をコレクションごとに保持し、scroll で返す。
    // recreate は staging へ入れた point を読み戻して検証してから昇格するため、
    // モックも保存内容を返さないと検証で止まる。
    let stored: Arc<Mutex<HashMap<String, Vec<Value>>>> = Arc::new(Mutex::new(HashMap::new()));
    let stored_for_server = stored.clone();
    let (qdrant_url, _qdrant_handle) = spawn_test_server(usize::MAX, move |method, path, body| {
        let collection = path
            .trim_start_matches('/')
            .strip_prefix("collections/")
            .unwrap_or("")
            .split(['/', '?'])
            .next()
            .unwrap_or("")
            .to_string();
        match method {
            // 既存コレクションは無い扱い（昇格時に作り直す）。
            "GET" => (404, r#"{"status":{"error":"not found"}}"#.to_string()),
            "DELETE" => (200, r#"{"result":true}"#.to_string()),
            "PUT" if path.contains("/points") => {
                let value: Value = serde_json::from_str(body).expect("upsert body json");
                let points = value["points"].as_array().expect("points array").clone();
                stored_for_server
                    .lock()
                    .unwrap()
                    .entry(collection)
                    .or_default()
                    .extend(points);
                (200, r#"{"result":{"status":"completed"}}"#.to_string())
            }
            "PUT" => (200, r#"{"result":true}"#.to_string()),
            _ if path.contains("/points/scroll") => {
                let points = stored_for_server
                    .lock()
                    .unwrap()
                    .get(&collection)
                    .cloned()
                    .unwrap_or_default();
                (
                    200,
                    json!({"result": {"points": points, "next_page_offset": null}}).to_string(),
                )
            }
            _ => (200, r#"{"result":{}}"#.to_string()),
        }
    });

    let mut config = test_config();
    config.corpus_dir = corpus.clone();
    config.collection = format!("recreate-checkpoint-{}", std::process::id());
    config.vector_size = 2;
    config.chunk_size = 200;
    config.chunk_overlap = 20;
    config.llama_server_url = llama_url;
    config.qdrant_url = qdrant_url;
    config.ingest_checkpoint = true;
    config.ingest_prune = false;
    config.allow_external_corpus = true;

    // 前回のチェックポイントが残っている状態から recreate する。
    let checkpoint = dir.join("checkpoint.json");
    let stale = checkpoint_key("a.md", 0, "古い本文");
    write_checkpoint_atomic(&checkpoint, &[stale.clone()].into_iter().collect()).unwrap();

    let summary = dir.join("summary.json");
    run_with_summary(
        &config,
        &corpus,
        true,
        true,
        Some(&checkpoint),
        false,
        Some(&summary),
    )
    .expect("recreate ingest should succeed");

    let done = read_checkpoint(&checkpoint).expect("checkpoint must be rewritten");
    assert_eq!(done.len(), 1, "recreate must keep every key, got {done:?}");
    assert!(
        done.iter().all(|key| key.starts_with("a.md\0")),
        "keys must describe the ingested chunks: {done:?}"
    );
    assert!(!done.contains(&stale), "stale keys must be replaced");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--recreate` + クラウド埋め込みでも空チャンクは送らない。
///
/// 通常経路はクラウド埋め込み時に空テキストのチャンクを除外するが、昇格経路が
/// 送ってしまうと API の 400 か件数不一致（staging > `total`）で昇格が中止される。
/// 見出しだけのセクションを含むコーパスで、昇格が成功し件数が一致することを検証する。
#[test]
fn recreate_skips_blank_chunks_for_cloud_embedding() {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    let dir = std::env::temp_dir().join(format!(
        "ragcore-ingest-recreate-blank-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    // 2 つ目のセクションは見出しだけで本文が無い → 空チャンクが 1 件できる。
    let source = corpus.join("a.md");
    std::fs::write(&source, "# 見出し\n\n本文です。\n\n## 空\n").unwrap();

    // クラウド API と同じく空入力を 400 で拒否し、送られた入力を記録する。
    let sent: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sent_for_server = Arc::clone(&sent);
    let (llama_url, _llama_handle) = spawn_test_server(usize::MAX, move |method, path, body| {
        assert_eq!(method, "POST");
        assert!(path.ends_with("/v1/embeddings"));
        let value: Value = serde_json::from_str(body).expect("embedding body json");
        let inputs: Vec<String> = value["input"]
            .as_array()
            .expect("input array")
            .iter()
            .map(|input| input.as_str().unwrap_or_default().to_string())
            .collect();
        sent_for_server.lock().unwrap().extend(inputs.clone());
        if inputs.iter().any(|text| text.trim().is_empty()) {
            return (400, r#"{"error":"empty input"}"#.to_string());
        }
        let data: Vec<Value> = inputs
            .iter()
            .enumerate()
            .map(|(index, _)| json!({"index": index, "embedding": [0.1, 0.2]}))
            .collect();
        (200, json!({"data": data}).to_string())
    });

    // Qdrant: upsert された point をコレクションごとに保持し、scroll で返す。
    // recreate は staging を読み戻して検証してから昇格するため、保存内容を返す。
    let stored: Arc<Mutex<HashMap<String, Vec<Value>>>> = Arc::new(Mutex::new(HashMap::new()));
    let stored_for_server = Arc::clone(&stored);
    let (qdrant_url, _qdrant_handle) = spawn_test_server(usize::MAX, move |method, path, body| {
        let collection = path
            .trim_start_matches('/')
            .strip_prefix("collections/")
            .unwrap_or("")
            .split(['/', '?'])
            .next()
            .unwrap_or("")
            .to_string();
        match method {
            // 既存コレクションは無い扱い（昇格時に作り直す）。
            "GET" => (404, r#"{"status":{"error":"not found"}}"#.to_string()),
            "DELETE" => (200, r#"{"result":true}"#.to_string()),
            "PUT" if path.contains("/points") => {
                let value: Value = serde_json::from_str(body).expect("upsert body json");
                let points = value["points"].as_array().expect("points array").clone();
                stored_for_server
                    .lock()
                    .unwrap()
                    .entry(collection)
                    .or_default()
                    .extend(points);
                (200, r#"{"result":{"status":"completed"}}"#.to_string())
            }
            "PUT" => (200, r#"{"result":true}"#.to_string()),
            _ if path.contains("/points/scroll") => {
                let points = stored_for_server
                    .lock()
                    .unwrap()
                    .get(&collection)
                    .cloned()
                    .unwrap_or_default();
                (
                    200,
                    json!({"result": {"points": points, "next_page_offset": null}}).to_string(),
                )
            }
            _ => (200, r#"{"result":{}}"#.to_string()),
        }
    });

    let mut config = test_config();
    config.corpus_dir = corpus.clone();
    config.collection = format!("recreate-blank-{}", std::process::id());
    config.vector_size = 2;
    config.chunk_size = 200;
    config.chunk_overlap = 20;
    config.llama_server_url = llama_url;
    config.qdrant_url = qdrant_url;
    config.ingest_checkpoint = false;
    config.ingest_prune = false;
    config.allow_external_corpus = true;
    // 昇格経路をクラウド埋め込み相当の判定にする（埋め込み自体は fake サーバへ）。
    config.cloud.enabled = true;
    config.cloud.embed_model = "fake-embed".to_string();

    let files = vec![source.clone()];
    let chunks = iter_chunks(&source, &corpus, config.chunk_size, config.chunk_overlap).unwrap();
    assert_eq!(
        chunks.len(),
        2,
        "見出しのみのセクションが空チャンクになる前提"
    );
    // pass 1 と同じ規則（クラウドでは空チャンクを除く）で期待件数を求める。
    let cloud_embed = use_cloud_embedder(&config);
    assert!(cloud_embed);
    let total = chunks
        .iter()
        .filter(|point| !skips_blank_chunk(cloud_embed, point))
        .count();
    assert_eq!(total, 1);

    let embedder = Embedder::Local(crate::llama::LlamaClient::new(
        &config.llama_endpoint().unwrap(),
        "fake",
        5.0,
    ));
    let original = QdrantClient::new(
        &config.qdrant_endpoint().unwrap(),
        &config.collection,
        config.qdrant_timeout_secs,
    )
    .unwrap();
    let updated_keys = HashSet::new();
    promote_staging(PromoteContext {
        config: &config,
        original: &original,
        embedder: &embedder,
        corpus_dir: &corpus,
        files: &files,
        total,
        vector_size: 2,
        checkpoint_enabled: false,
        checkpoint_path: None,
        updated_keys: &updated_keys,
        summary_path: None,
        pruned_total: 0,
        started: std::time::Instant::now(),
    })
    .expect("promote must succeed when blank chunks are skipped");

    let sent = sent.lock().unwrap().clone();
    assert_eq!(sent.len(), total, "only non-blank chunks are embedded");
    assert!(
        sent.iter().all(|text| !text.trim().is_empty()),
        "blank chunks must not be embedded: {sent:?}"
    );
    let stored = stored.lock().unwrap();
    let promoted = stored.get(&config.collection).cloned().unwrap_or_default();
    assert_eq!(promoted.len(), total, "promoted count must match total");
    drop(stored);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 保存ベクトルの検証は次元・有限性・件数だけを見る（メモリ上のベクトルは使わない）。
#[test]
fn stored_vectors_valid_checks_dimension_and_count() {
    let point = |id: u64, vector: Vec<Value>| json!({"id": id, "vector": vector});
    let ok = vec![
        point(1, vec![json!(0.5), json!(-0.5)]),
        point(2, vec![json!(0.0), json!(1.0)]),
    ];
    assert!(stored_vectors_valid(&ok, 2, 2));
    // 件数不一致
    assert!(!stored_vectors_valid(&ok, 2, 3));
    // 次元不一致
    assert!(!stored_vectors_valid(&ok, 3, 2));
    // 非有限値
    let bad = vec![point(1, vec![json!(f64::NAN), json!(0.0)])];
    assert!(!stored_vectors_valid(&bad, 2, 1));
    // vector 欠落
    let missing = vec![json!({"id": 1})];
    assert!(!stored_vectors_valid(&missing, 2, 1));
    // 次元 0 は常に不正
    assert!(!stored_vectors_valid(&ok, 0, 2));
}

/// 見積りはバッチ数を切り上げ、0 件なら 0 バッチになる。
#[test]
fn embed_estimate_reports_batches() {
    assert!(embed_estimate(0).contains("embed_batches=0"));
    assert!(embed_estimate(1).contains("embed_batches=1"));
    assert!(embed_estimate(EMBED_BATCH_SIZE).contains("embed_batches=1"));
    assert!(embed_estimate(EMBED_BATCH_SIZE + 1).contains("embed_batches=2"));
}

/// 同一本文のチャンクが複数あっても、スキップ数はチャンク単位で数える
/// （キーのユニーク数で数えると件数がずれて誤検知する）。
#[test]
fn skipped_count_is_per_chunk_not_per_key() {
    let key = checkpoint_key("docs/a.md", 0, "同じ本文");
    let mut keys = HashSet::new();
    keys.insert(key.clone());
    // 同一 (source, text) のチャンクが 2 つ → キーは 1 つ。
    let chunks = [
        json!({"id": 1u64, "payload": {"source": "docs/a.md", "text": "同じ本文"}}),
        json!({"id": 2u64, "payload": {"source": "docs/a.md", "text": "同じ本文"}}),
    ];
    let is_unchanged = |point: &Value| -> bool {
        point["payload"]["text"]
            .as_str()
            .is_some_and(|text| keys.contains(&checkpoint_key("docs/a.md", 0, text)))
    };
    let skipped = chunks.iter().filter(|point| is_unchanged(point)).count();
    assert_eq!(skipped, 2, "キーは 1 つでもスキップされるチャンクは 2 つ");
}
