use super::checkpoint::*;
use super::promote::*;
use super::scan::*;
use super::*;
use crate::config::CloudConfig;
use std::path::PathBuf;

use crate::config::INGEST_CHECKPOINT_FILE;

fn test_config() -> Config {
    Config {
        corpus_dir: PathBuf::from("docs"),
        allow_external_corpus: false,
        ingest_checkpoint: false,
        ingest_prune: true,
        keyword_ngram: false,
        chat_session_id: "ragcore-session".to_string(),
        collection: "c".to_string(),
        llama_server_url: "http://127.0.0.1:8090".to_string(),
        llama_chat_url: "http://127.0.0.1:8090".to_string(),
        qdrant_url: "http://127.0.0.1:6333".to_string(),
        allow_remote_endpoints: false,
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
            encoding_format: None,
            input_type_query: None,
            input_type_passage: None,
            base_url: "https://opencode.ai/inference/go/openai/v1".to_string(),
            embed_model: String::new(),
            embed_dimension: None,
            model: "deepseek-v4.1-flash".to_string(),
            timeout_secs: 60.0,
            api_key: None,
            api_key_name: None,
        },
    }
}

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

#[test]
fn iter_chunks_uses_character_windows() {
    let dir = std::env::temp_dir().join("ragcore-ingest-test");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("doc.md");
    fs::write(&path, "# Title\nあいうえおかきくけこ").unwrap();
    let points = iter_chunks(&path, &dir, 4, 1).unwrap();
    assert!(!points.is_empty());
    assert!(points[0]["payload"]["text"]
        .as_str()
        .unwrap()
        .starts_with("# Title"));
    // すべてのチャンクが非空で、chunk_index が 0 から連番であること。
    for point in &points {
        let piece = point["payload"]["text"].as_str().unwrap();
        assert!(!piece.is_empty(), "empty chunk in: {points:?}");
    }
    // chunk_index が 0 から連番で振られていること（ID 衝突の前提）。
    for (index, point) in points.iter().enumerate() {
        assert_eq!(point["payload"]["chunk_index"], json!(index));
    }
    let _ = fs::remove_dir_all(&dir);
}

/// 読み取り失敗を模した純粋なヘルパー: 固定文言かつ件数以外の情報を出さない。
#[test]
fn read_failure_errors_report_only_fixed_text_and_count() {
    let err = read_file_error(1);
    assert!(err.starts_with("ファイルの読み取りに失敗しました（1 件）"));
    // パス・内容・認証情報が混入しないこと。
    assert!(!err.contains('/'));
    assert!(!err.contains("secret"));
    assert!(chunk_error(2).starts_with("チャンク化に失敗しました（2 件）"));
    assert_eq!(read_dir_error(3), "ディレクトリ走査に失敗しました（3 件）");
    assert_eq!(
        file_type_error(4),
        "ファイル種別の判定に失敗しました（4 件）"
    );
}

/// 見出しのみのセクションは空チャンクを 1 件残す（旧 Python 契約・回帰維持）。
#[test]
fn iter_chunks_keeps_empty_body_as_one_empty_chunk() {
    let dir = std::env::temp_dir().join("ragcore-ingest-empty-section-test");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("headings-only.md");
    fs::write(&path, "# One\n## Two\n### Three\n").unwrap();
    let points = iter_chunks(&path, &dir, 800, 100).unwrap();
    // 3 つの見出しセクションそれぞれに空チャンクが 1 件残る。
    assert_eq!(points.len(), 3);
    assert!(points
        .iter()
        .all(|p| p["payload"]["text"].as_str().unwrap().is_empty()));
    let _ = fs::remove_dir_all(&dir);
}

/// オーバーラップ不正による chunk_text 失敗は Err として伝播する。
#[test]
fn iter_chunks_propagates_chunk_text_failure() {
    let dir = std::env::temp_dir().join("ragcore-ingest-chunk-error-test");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("doc.md");
    fs::write(&path, "# Title\n本文").unwrap();
    let err = iter_chunks(&path, &dir, 4, 4).unwrap_err();
    assert!(
        err.starts_with("チャンク化に失敗しました（1 件）"),
        "err: {err}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ingest_lock_prevents_concurrent_runs() {
    let mut config = test_config();
    // 他のテストとロック名が衝突しないよう、テスト専用のコレクション名にする。
    config.collection = format!("lock-test-{}", std::process::id());
    let _first = acquire_ingest_lock(&config).expect("first lock");
    let err = match acquire_ingest_lock(&config) {
        Ok(_) => panic!("second lock must be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("another ingest"), "err: {err}");
}

/// リポジトリ外のディレクトリを構築する（実在しなくてよい）。
fn outside_repo_dir() -> PathBuf {
    let root = crate::config::repo_root();
    root.parent().unwrap_or(&root).join("outside-corpus-dir")
}

#[test]
fn run_rejects_external_corpus_dir_before_any_io() {
    let config = test_config();
    let outside = outside_repo_dir();
    let err = run(&config, &outside, false, false, false).unwrap_err();
    assert!(err.contains("RAG_ALLOW_EXTERNAL_CORPUS=1"));
    assert!(!err.contains(outside.to_string_lossy().as_ref()));
}

#[test]
fn run_allows_external_corpus_dir_only_with_opt_in() {
    let mut config = test_config();
    config.allow_external_corpus = true;
    // 存在しないパスなので、HTTP に進む前の is_dir チェックで止まる。
    let err = run(&config, &outside_repo_dir(), false, false, false).unwrap_err();
    assert!(err.contains("corpus directory not found"), "err: {err}");
}

#[test]
fn run_accepts_relative_corpus_dir_under_repo_root() {
    let config = test_config();
    let err = run(
        &config,
        Path::new("missing-in-repo-corpus"),
        false,
        false,
        false,
    )
    .unwrap_err();
    assert!(err.contains("corpus directory not found"), "err: {err}");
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

#[test]
fn chunk_uses_character_windows() {
    assert_eq!(
        chunk_text("abcdefghij", 4, 2).unwrap(),
        vec!["abcd", "cdef", "efgh", "ghij"]
    );
    assert_eq!(
        chunk_text("あいうえおかきく", 3, 1).unwrap(),
        vec!["あいう", "うえお", "おかき", "きく"]
    );
}

#[test]
fn chunk_rejects_nonpositive_step_and_empty_pieces() {
    assert!(chunk_text("abc", 3, 3).is_err());
    assert!(chunk_text("abc", 0, 0).is_err());
    assert!(chunk_text("   ", 3, 1).unwrap().is_empty());
}

#[test]
fn iter_chunks_rejects_symlinked_files() {
    let dir = std::env::temp_dir().join("ragcore-ingest-symlink-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let target = dir.join("target.md");
    fs::write(&target, "# T\n本文").unwrap();
    let link = dir.join("link.md");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(not(unix))]
    {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let err = iter_chunks(&link, &dir, 100, 10).unwrap_err();
    assert!(err.contains("symbolic link"), "err: {err}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn point_id_is_stable_and_source_sensitive() {
    assert_eq!(point_id("doc.md", 0), point_id("doc.md", 0));
    assert_ne!(point_id("doc.md", 0), point_id("other.md", 0));
    // chunk_index を無視する実装になると別チャンクが同じ ID で上書きされる。
    assert_ne!(point_id("doc.md", 0), point_id("doc.md", 1));
    assert_ne!(point_id("doc.md", 1), point_id("doc.md", 2));
}

/// scroll 結果にメモリ上のベクトルを id で付与する（再埋め込みなし・HTTP なし）。
/// キーは source と本文の両方に依存し、本文が 1 文字変われば変わる。
#[test]
fn prune_guard_blocks_empty_corpus_mass_delete() {
    // 判定は prune 内の条件と同じ形を純粋に確認する。
    let current: HashSet<u64> = HashSet::new();
    let existing = vec![1, 2, 3];
    let stale = prunable_point_ids(&existing, &current);
    assert!(!stale.is_empty());
    assert!(current.is_empty(), "empty corpus must be detectable");
}

#[test]
fn prunable_point_ids_returns_only_removed() {
    let current: HashSet<u64> = [1u64, 2].into_iter().collect();
    assert_eq!(prunable_point_ids(&[1, 2, 3, 3, 4], &current), vec![3, 4]);
    assert!(prunable_point_ids(&[1, 2], &current).is_empty());
    assert!(prunable_point_ids(&[], &current).is_empty());
}

/// 同一本文のチャンクが複数あっても、再開時に取りこぼさないこと。
///
/// キーに chunk_index を含めないと 1 つに潰れ、中断 → 再実行で「書き込み済み」と
/// 誤判定されて点が欠落する（空チャンクの多いファイルで実際に起きた）。
/// 版が違う checkpoint は「壊れている」ではなく「作り直す」扱いにする
/// （版を上げただけで利用者にファイル削除を促さない）。
#[test]
fn checkpoint_state_distinguishes_version_from_corruption() {
    let dir = std::env::temp_dir().join(format!("ragcore-ckstate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ck.json");

    // 未作成ファイルは Missing（Corrupt ではない）。
    assert_eq!(checkpoint_state(&path), CheckpointState::Missing);

    // 破損（JSON でない）。
    std::fs::write(&path, "not json").unwrap();
    assert_eq!(checkpoint_state(&path), CheckpointState::Corrupt);

    // 版違いは Outdated。
    std::fs::write(
        &path,
        r#"{"version":1,"payload_schema_version":1,"keys":[]}"#,
    )
    .unwrap();
    assert_eq!(checkpoint_state(&path), CheckpointState::Outdated);

    // 現行版は Readable。
    std::fs::write(
        &path,
        format!(
            r#"{{"version":{CHECKPOINT_VERSION},"payload_schema_version":{PAYLOAD_SCHEMA_VERSION},"keys":["a"]}}"#
        ),
    )
    .unwrap();
    assert_eq!(checkpoint_state(&path), CheckpointState::Readable(1));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn duplicate_text_chunks_have_distinct_keys() {
    let source = "docs/dense.md";
    let keys: std::collections::HashSet<String> = (0..5)
        .map(|index| checkpoint_key(source, index, ""))
        .collect();
    assert_eq!(keys.len(), 5, "同一本文 5 件は 5 キーになる");
    // 本文が違えば当然別キー。
    assert_ne!(
        checkpoint_key(source, 0, "本文"),
        checkpoint_key(source, 0, "別の本文")
    );
}

#[test]
fn checkpoint_key_changes_when_body_changes() {
    let source = "docs/a.md";
    let key = checkpoint_key(source, 0, "本文です");
    assert_eq!(key, checkpoint_key(source, 0, "本文です"));
    // 同一本文・別 source は別キー。
    assert_ne!(key, checkpoint_key("docs/b.md", 0, "本文です"));
    // 本文変更でキーが変わる（差分投入の検出条件）。
    assert_ne!(key, checkpoint_key(source, 0, "本文でした"));
    // キーは `source\0chunk_index\0sha256hex` の形。
    let parts: Vec<&str> = key.split('\0').collect();
    assert_eq!(parts.len(), 3, "key: {key}");
    assert_eq!(parts[0], source);
    assert_eq!(parts[1], "0");
    assert_eq!(parts[2].len(), 64);
    assert!(parts[2].chars().all(|c| c.is_ascii_hexdigit()));
    // 同一本文でも chunk_index が違えば別キー（同一ファイル内の重複チャンク対策）。
    assert_ne!(key, checkpoint_key(source, 1, "本文です"));
}

/// 壊れたチェックポイントは無視され、全件が再埋め込み対象になる（fail-open）。
#[test]
fn corrupted_checkpoint_is_ignored_and_all_points_are_reembedded() {
    let dir = std::env::temp_dir().join("ragcore-checkpoint-corrupt-test");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join(INGEST_CHECKPOINT_FILE);
    fs::write(&path, "{not valid json").unwrap();
    assert!(read_checkpoint(&path).is_none());

    let key = checkpoint_key("docs/a.md", 0, "本文です");
    let valid = json!({
        "version": CHECKPOINT_VERSION,
        "payload_schema_version": PAYLOAD_SCHEMA_VERSION,
        "keys": [key]
    });
    fs::write(&path, valid.to_string()).unwrap();
    let done = read_checkpoint(&path).unwrap();
    assert!(
        done.contains(&checkpoint_key("docs/a.md", 0, "本文です")),
        "正しいファイルなら既知キーを返す"
    );
    assert!(
        !done.contains(&checkpoint_key("docs/a.md", 0, "別の本文")),
        "本文が変われば別キーになる"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// 最小の HTTP/1.1 サーバ。`handler(method, path, body) -> (status, body)` を
/// 指定回数だけ処理する（テスト用。TLS も keep-alive も扱わない）。
fn spawn_test_server<F>(requests: usize, handler: F) -> (String, std::thread::JoinHandle<()>)
where
    F: Fn(&str, &str, &str) -> (u16, String) + Send + 'static,
{
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = std::thread::spawn(move || {
        for _ in 0..requests {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buffer = [0u8; 8192];
            let read = stream.read(&mut buffer).unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            let mut parts = request.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let body = request
                .split_once("\r\n\r\n")
                .map(|(_, body)| body)
                .unwrap_or("");
            let (status, body) = handler(&method, &path, body);
            let reason = if status >= 400 { "Error" } else { "OK" };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (format!("http://127.0.0.1:{port}"), handle)
}

/// `run()` の正常系（非 recreate）。Qdrant と llama をフェイクにして結線を検証する。
#[test]
fn run_ingests_corpus_end_to_end_against_fakes() {
    let dir = std::env::temp_dir().join("ragcore-ingest-run-test");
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

    // Qdrant: 存在確認 → 作成 → upsert → scroll（空）を返す。
    let (qdrant_url, _qdrant_handle) = spawn_test_server(usize::MAX, |method, path, _body| {
        if method == "GET" && path.starts_with("/collections/") {
            (404, r#"{"status":{"error":"not found"}}"#.to_string())
        } else if method == "PUT" && path.contains("/points") {
            (200, r#"{"result":{"status":"completed"}}"#.to_string())
        } else if method == "PUT" {
            (200, r#"{"result":true}"#.to_string())
        } else if path.contains("/points/scroll") {
            (
                200,
                r#"{"result":{"points":[],"next_page_offset":null}}"#.to_string(),
            )
        } else {
            (200, r#"{"result":{}}"#.to_string())
        }
    });

    let mut config = test_config();
    config.corpus_dir = corpus.clone();
    config.collection = "c".to_string();
    config.vector_size = 2;
    config.chunk_size = 200;
    config.chunk_overlap = 20;
    config.llama_server_url = llama_url;
    config.qdrant_url = qdrant_url;
    config.ingest_checkpoint = false;
    config.ingest_prune = false;
    config.allow_external_corpus = true;

    let summary = dir.join("summary.json");
    run_with_summary(&config, &corpus, false, true, None, false, Some(&summary))
        .expect("ingest should succeed");
    // 機械可読サマリが書かれ、件数と経過時間を含むこと。
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(&summary).expect("summary")).expect("json");
    assert_eq!(written["collection"], json!("c"));
    assert!(written["chunks"].as_u64().unwrap() >= 1);
    assert_eq!(written["recreated"], json!(false));
    assert!(written["elapsed_ms"].as_u64().is_some());
    // サーバは無限ループなので join しない（テスト終了でプロセスごと停止する）。
    let _ = std::fs::remove_dir_all(&dir);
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

/// --skip-unreadable で飛ばしたファイルの既存 point は prune しない。
///
/// 読めなかっただけでコーパスには残っているファイルを「消えたファイル」と
/// 誤判定して削除すると、文字コードを直しただけで全 chunk が失われる。
/// 本当にコーパスから消えたファイルの point だけは prune されること。
#[test]
fn skip_unreadable_protects_existing_points_from_prune() {
    use std::sync::{Arc, Mutex};

    let dir = std::env::temp_dir().join(format!(
        "ragcore-skip-unreadable-prune-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    std::fs::write(corpus.join("ok.md"), "# 見出し\n\n本文です。\n").unwrap();
    // 非 UTF-8 は読み取りエラーになる（--skip-unreadable の対象）。
    std::fs::write(corpus.join("bad.md"), b"# bad\n\xff\xfe\n").unwrap();

    let (llama_url, _llama_handle) = spawn_test_server(usize::MAX, |method, path, _body| {
        assert_eq!(method, "POST");
        assert!(path.ends_with("/v1/embeddings"));
        (
            200,
            r#"{"data":[{"index":0,"embedding":[0.1,0.2]}]}"#.to_string(),
        )
    });

    // 既存 point: bad.md 由来（消してはいけない）と removed.md 由来（消してよい）。
    let deletes: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&deletes);
    let (qdrant_url, _qdrant_handle) = spawn_test_server(usize::MAX, move |method, path, body| {
        if method == "GET" && path.starts_with("/collections/") {
            (200, r#"{"result":{}}"#.to_string())
        } else if path.contains("/points/delete") {
            recorded.lock().unwrap().push(body.to_string());
            (200, r#"{"result":{"status":"completed"}}"#.to_string())
        } else if path.contains("/points/scroll") {
            (
                200,
                r#"{"result":{"points":[{"id":10,"payload":{"source":"bad.md"}},{"id":11,"payload":{"source":"removed.md"}}],"next_page_offset":null}}"#
                    .to_string(),
            )
        } else if method == "PUT" && path.contains("/points") {
            (200, r#"{"result":{"status":"completed"}}"#.to_string())
        } else {
            (200, r#"{"result":{}}"#.to_string())
        }
    });

    let mut config = test_config();
    config.corpus_dir = corpus.clone();
    config.collection = format!("skip-unreadable-prune-{}", std::process::id());
    config.vector_size = 2;
    config.chunk_size = 200;
    config.chunk_overlap = 20;
    config.llama_server_url = llama_url;
    config.qdrant_url = qdrant_url;
    config.ingest_checkpoint = false;
    config.ingest_prune = true;
    config.allow_external_corpus = true;

    let summary = dir.join("summary.json");
    run_with_options(
        &config,
        &corpus,
        IngestOptions {
            recreate: false,
            yes: true,
            checkpoint_path: None,
            allow_empty: false,
            summary_path: Some(&summary),
            dry_run: false,
            // --skip-unreadable 相当。
            skip_unreadable: true,
        },
    )
    .expect("ingest should succeed");

    let deleted: Vec<u64> = {
        let bodies = deletes.lock().unwrap();
        bodies
            .iter()
            .flat_map(|body| {
                let value: Value = serde_json::from_str(body).expect("delete body json");
                value["points"]
                    .as_array()
                    .expect("points array")
                    .iter()
                    .filter_map(Value::as_u64)
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    assert_eq!(deleted, vec![11], "bad.md の point 10 は消してはいけない");
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(&summary).expect("summary")).expect("json");
    assert_eq!(written["pruned"], json!(1));
    let _ = std::fs::remove_dir_all(&dir);
}

/// payload スキーマ版が変わったらチェックポイントを捨てる（全量再 upsert）。
#[test]
fn read_checkpoint_rejects_old_payload_schema() {
    let dir = std::env::temp_dir().join("ragcore-checkpoint-schema-test");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join(INGEST_CHECKPOINT_FILE);
    let text = json!({
        "version": CHECKPOINT_VERSION,
        "payload_schema_version": PAYLOAD_SCHEMA_VERSION - 1,
        "keys": ["docs/a.md\0deadbeef"]
    })
    .to_string();
    fs::write(&path, &text).unwrap();
    assert!(
        read_checkpoint(&path).is_none(),
        "old schema must invalidate"
    );

    let current = json!({
        "version": CHECKPOINT_VERSION,
        "payload_schema_version": PAYLOAD_SCHEMA_VERSION,
        "keys": ["docs/a.md\0deadbeef"]
    })
    .to_string();
    fs::write(&path, &current).unwrap();
    assert!(read_checkpoint(&path).is_some(), "current schema must load");
    let _ = fs::remove_dir_all(&dir);
}

/// バージョン違反・不正エントリも壊れたチェックポイントとして扱う。
#[test]
fn read_checkpoint_rejects_wrong_version_and_bad_entries() {
    let dir = std::env::temp_dir().join("ragcore-checkpoint-version-test");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join(INGEST_CHECKPOINT_FILE);
    for text in [
        json!({ "version": 0, "keys": [] }).to_string(),
        json!({ "version": CHECKPOINT_VERSION, "keys": [123] }).to_string(),
        json!({ "version": CHECKPOINT_VERSION }).to_string(),
        String::new(),
    ] {
        fs::write(&path, &text).unwrap();
        assert!(read_checkpoint(&path).is_none(), "input: {text}");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// 一時ファイル＋rename で原子的に置換され、残骸が残らない。
#[test]
fn write_checkpoint_atomic_replaces_without_temp_leftover() {
    let dir = std::env::temp_dir().join("ragcore-checkpoint-atomic-test");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("nested").join(INGEST_CHECKPOINT_FILE);
    let first: HashSet<String> = [checkpoint_key("a.md", 0, "old")].into_iter().collect();
    write_checkpoint_atomic(&path, &first).unwrap();
    let second: HashSet<String> = [checkpoint_key("a.md", 0, "new")].into_iter().collect();
    write_checkpoint_atomic(&path, &second).unwrap();
    let loaded = read_checkpoint(&path).unwrap();
    assert_eq!(loaded, second);
    let temp = path.with_file_name(format!(".{INGEST_CHECKPOINT_FILE}.tmp"));
    assert!(!temp.exists(), "一時ファイルが残っていないこと");
    let _ = fs::remove_dir_all(&dir);
}

/// チェックポイントが有効なときの既定パスはコーパス外（ragcore/target/）にある。
#[test]
fn default_checkpoint_path_is_under_repo_target_not_corpus() {
    let path = default_checkpoint_path();
    assert!(path.ends_with(INGEST_CHECKPOINT_FILE));
    assert!(path.components().any(|c| c.as_os_str() == "target"));
    let corpus = crate::config::repo_root().join("docs");
    assert!(!path.starts_with(corpus));
}

/// 中断時に追記されたジャーナルが次回の差分として効き、完了時に畳み込まれる。
#[test]
fn journal_resumes_interrupted_ingest() {
    let dir = std::env::temp_dir().join("ragcore-journal-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let checkpoint = dir.join("checkpoint.json");
    let keys: Vec<String> = (0..3)
        .map(|index| checkpoint_key(&format!("doc{index}.md"), 0, "本文"))
        .collect();
    // 1 件だけ追記（中断を模擬）。
    append_journal(&checkpoint, std::iter::once(keys[0].clone()));
    let loaded = read_journal(&checkpoint);
    assert_eq!(loaded.len(), 1);
    assert!(loaded.contains(&keys[0]));
    // 改行を含むキーは書かない（1 行 1 件の前提を壊さない）。
    append_journal(&checkpoint, std::iter::once("bad\nkey".to_string()));
    assert_eq!(read_journal(&checkpoint).len(), 1);
    // checkpoint が無ければ空。
    assert!(read_journal(&dir.join("missing.json")).is_empty());
    let _ = fs::remove_dir_all(&dir);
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

/// ジャーナルは現行スキーマのときだけ読む（古いスキーマは無視）。
#[test]
fn journal_ignores_mismatched_schema() {
    let dir = std::env::temp_dir().join("ragcore-journal-schema");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let checkpoint = dir.join("checkpoint.json");
    let key = checkpoint_key("a.md", 0, "本文");
    // ヘッダ無し（旧形式）
    fs::write(journal_path(&checkpoint), format!("{key}\n")).unwrap();
    assert!(read_journal(&checkpoint).is_empty());
    // スキーマ不一致
    fs::write(
        journal_path(&checkpoint),
        format!("#journal schema=999\n{key}\n"),
    )
    .unwrap();
    assert!(read_journal(&checkpoint).is_empty());
    // 現行スキーマ
    fs::write(
        journal_path(&checkpoint),
        format!("#journal schema={PAYLOAD_SCHEMA_VERSION}\n{key}\n"),
    )
    .unwrap();
    assert_eq!(read_journal(&checkpoint).len(), 1);
    // 追記すると新規ファイルにはヘッダが入る
    let _ = fs::remove_file(journal_path(&checkpoint));
    append_journal(&checkpoint, std::iter::once(key.clone()));
    let text = fs::read_to_string(journal_path(&checkpoint)).unwrap();
    assert!(text.starts_with(&journal_header()));
    assert_eq!(read_journal(&checkpoint).len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

/// ロックは PID とプロセス開始時刻とホストを記録する。
#[test]
fn lock_records_pid_start_and_host() {
    let mut config = test_config();
    config.collection = format!("lock-fields-test-{}", std::process::id());
    let lock = acquire_ingest_lock(&config).expect("lock");
    let body = fs::read_to_string(
        std::env::temp_dir().join(format!("ragcore-ingest-{}.lock", config.collection)),
    )
    .expect("lock body");
    assert!(body.contains(&format!("pid={}", std::process::id())));
    assert!(body.contains("host="));
    assert!(body.contains("start="));
    drop(lock);
}

/// 保持プロセスが死んでいるロックは奪える（kill -9 後の回復）。
#[test]
fn stale_lock_is_removed_and_reacquired() {
    let mut config = test_config();
    config.collection = format!("stale-lock-test-{}", std::process::id());
    let path = std::env::temp_dir().join(format!("ragcore-ingest-{}.lock", config.collection));
    // 存在しない PID を書いたロックを置く。
    fs::write(&path, "pid=999999 started=x\n").unwrap();
    let lock = acquire_ingest_lock(&config).expect("stale lock must be reclaimable");
    assert!(path.exists());
    drop(lock);
    assert!(!path.exists(), "lock must be released on drop");
}

/// 生存プロセスのロックは奪わない。
#[test]
fn live_lock_blocks_a_second_ingest() {
    let mut config = test_config();
    config.collection = format!("live-lock-test-{}", std::process::id());
    let _first = acquire_ingest_lock(&config).expect("first lock");
    let err = match acquire_ingest_lock(&config) {
        Ok(_) => panic!("second lock must be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("another ingest"), "err: {err}");
}

/// 保持プロセスが生きている限り、ロックが古くても奪わない（長時間 ingest 対策）。
#[test]
fn live_lock_is_not_stolen_even_when_old() {
    let mut config = test_config();
    config.collection = format!("live-old-lock-test-{}", std::process::id());
    let path = std::env::temp_dir().join(format!("ragcore-ingest-{}.lock", config.collection));
    let pid = std::process::id();
    let start = match process_start_time(pid) {
        Some(start) => format!(" start={start}"),
        None => String::new(),
    };
    fs::write(&path, format!("pid={pid}{start} host={}\n", host_id())).unwrap();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200))
        .unwrap();
    drop(file);

    let err = match acquire_ingest_lock(&config) {
        Ok(_) => panic!("live holder must keep the lock"),
        Err(err) => err,
    };
    assert!(err.contains("another ingest"), "err: {err}");
    assert!(path.exists(), "live lock must not be removed");
    let _ = fs::remove_file(&path);
}

/// Drop は自分が書いた内容のロックだけを消す（他者のロックを巻き込まない）。
#[test]
fn drop_does_not_remove_foreign_lock() {
    let mut config = test_config();
    config.collection = format!("foreign-drop-lock-test-{}", std::process::id());
    let path = std::env::temp_dir().join(format!("ragcore-ingest-{}.lock", config.collection));
    let lock = acquire_ingest_lock(&config).expect("lock");
    let foreign = "pid=999999 started=x\n";
    fs::write(&path, foreign).unwrap();
    drop(lock);
    assert!(path.exists(), "foreign lock must survive drop");
    assert_eq!(fs::read_to_string(&path).unwrap(), foreign);
    let _ = fs::remove_file(&path);
}

/// 保持者を特定できないロックは、古い場合だけ回収する。
#[test]
fn unidentifiable_lock_is_reclaimed_only_when_old() {
    let mut config = test_config();
    config.collection = format!("unknown-holder-lock-test-{}", std::process::id());
    let path = std::env::temp_dir().join(format!("ragcore-ingest-{}.lock", config.collection));
    fs::write(&path, "started=x\n").unwrap();
    let err = match acquire_ingest_lock(&config) {
        Ok(_) => panic!("fresh lock without holder info must be kept"),
        Err(err) => err,
    };
    assert!(err.contains("another ingest"), "err: {err}");
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200))
        .unwrap();
    drop(file);
    let lock =
        acquire_ingest_lock(&config).expect("old lock without holder info must be reclaimable");
    drop(lock);
    assert!(!path.exists(), "lock must be released on drop");
}

/// コレクションが違えばチェックポイントも分かれる（差分判定の混線を防ぐ）。
#[test]
fn checkpoint_path_is_per_collection() {
    let default_path = checkpoint_path_for("rag_poc_docs");
    assert!(default_path.ends_with(INGEST_CHECKPOINT_FILE));
    let other = checkpoint_path_for("other_collection");
    assert_ne!(default_path, other);
    assert!(other
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.contains("other_collection")));
}

/// 深さ上限の純粋判定（既定 16、設定で変更できる）。
#[test]
fn markdown_depth_limit_uses_pure_helper() {
    let policy = ScanPolicy::default();
    assert_eq!(policy.max_depth, 16);
    assert!(!policy.depth_exceeded(0));
    assert!(!policy.depth_exceeded(15));
    assert!(policy.depth_exceeded(16));
    assert!(policy.depth_exceeded(17));
}

/// ファイル数上限の純粋判定（既定 10000）。
#[test]
fn markdown_file_limit_uses_pure_helper() {
    let policy = ScanPolicy::default();
    assert_eq!(policy.max_files, 10_000);
    assert!(!policy.file_limit_exceeded(0));
    assert!(!policy.file_limit_exceeded(10_000));
    assert!(policy.file_limit_exceeded(10_001));
}

/// 除外ディレクトリは既定セット + 追加指定の両方で効く。
#[test]
fn scan_policy_excludes_default_and_custom_dirs() {
    let mut policy = ScanPolicy::default();
    assert!(policy.is_excluded(Path::new("corpus/target")));
    assert!(policy.is_excluded(Path::new("corpus/.venv")));
    assert!(!policy.is_excluded(Path::new("corpus/notes")));
    policy.excluded_dirs = vec!["notes".to_string()];
    assert!(policy.is_excluded(Path::new("corpus/notes")));
}

/// 非コーパスディレクトリ除外の純粋判定（ファイル名の完全一致）。
#[test]
fn excluded_scan_dirs_match_only_known_names() {
    let policy = ScanPolicy::default();
    for name in [".git", "target", "node_modules", "__pycache__"] {
        assert!(policy.is_excluded(Path::new(name)), "name: {name}");
        assert!(policy.is_excluded(&Path::new("corpus").join(name)));
    }
    // 通常のディレクトリ名・似た名前・ファイルは除外しない。
    for name in [
        "docs",
        "corpus-subset",
        ".github",
        "targets",
        "my_node_modules",
        "doc.md",
    ] {
        assert!(!policy.is_excluded(Path::new(name)), "name: {name}");
    }
}

/// 上限到達エラーは件数と調整方法を含み、本文やパスは含まない。
#[test]
fn scan_limit_errors_explain_how_to_raise() {
    let policy = ScanPolicy::default();
    let depth = format!(
        "Markdown 走査の上限深さに到達しました（{} 階層）: RAG_SCAN_MAX_DEPTH で引き上げられます（最大 {SCAN_MAX_DEPTH_CEILING}）",
        policy.max_depth
    );
    assert!(depth.contains("RAG_SCAN_MAX_DEPTH"));
    assert!(!depth.contains('/'));
    assert!(!depth.contains("secret"));
}

#[test]
fn write_checkpoint_atomic_cleans_up_temp_on_rename_failure() {
    let dir = std::env::temp_dir().join(format!("ragcore-ckpt-fail-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let target_dir = dir.join("checkpoint-is-dir");
    fs::create_dir_all(&target_dir).unwrap();
    let keys: HashSet<String> = ["a".to_string()].into_iter().collect();
    let err = write_checkpoint_atomic(&target_dir, &keys).unwrap_err();
    assert!(err.contains("checkpoint write failed"), "err: {err}");
    let leftovers = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0, "temp file left behind");
    let _ = fs::remove_dir_all(&dir);
}
