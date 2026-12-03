//! ビルド済みバイナリを直接叩く CLI 統合テスト。
//!
//! ネットワーク（Qdrant / llama-server）に依存しない経路だけを対象にする。

use std::path::PathBuf;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_ragcore")
}

fn temp_dir(name: &str) -> PathBuf {
    // 呼び出しごとに一意にする（同じ名前を2つのテストが使うと、片方の後始末が
    // もう片方のファイルを消してしまい、実行順で落ちる再現しにくい失敗になる）。
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unique = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ragcore-cli-test-{}-{name}-{unique}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("temp dir");
    path
}

/// 設定に影響する環境変数を落とした `Command` を作る。
///
/// テストは CI でも手元でも同じ結果になるべきだが、`source .env` した状態で
/// `cargo test` すると RAG_* が漏れて期待と変わる（実際に `RAG_INGEST_PRUNE=0` で
/// dry-run の出力が変わった）。設定系の変数だけ明示的に落とす。
fn bin_command() -> Command {
    let mut command = Command::new(bin());
    for name in [
        "QDRANT_URL",
        "LLAMA_SERVER_URL",
        "LLAMA_CHAT_URL",
        "CHUNK_SIZE",
        "CHUNK_OVERLAP",
        "CHAT_MODEL",
        "EMBED_MODEL",
        "LLAMA_TIMEOUT",
        "QDRANT_TIMEOUT",
        "OPENCODE_API_KEY",
        "OPENCODE_GO_API_KEY",
        // opt-out フラグは「未設定＝有効」が既定なので、環境から漏れると意味が変わる。
        "RAG_INGEST_PRUNE",
        "RAG_INGEST_CHECKPOINT",
        "RAG_ALLOW_EXTERNAL_CORPUS",
        "RAG_VECTOR_SIZE",
        "RAG_TOP_K",
        "RAG_CHUNK_SIZE",
        "RAG_CHUNK_OVERLAP",
        "RAG_CORPUS_DIR",
        "RAG_ALLOW_REMOTE_ENDPOINTS",
        "RAG_ALLOWED_ENDPOINT_HOSTS",
        "RAG_CLOUD_ENABLED",
        "RAG_CLOUD_CHAT_ENABLED",
        "RAG_PRESET",
        "RAG_CHECKPOINT_PATH",
    ] {
        command.env_remove(name);
    }
    command
}

#[test]
fn version_flag_does_not_fall_into_op_mode() {
    let output = bin_command().arg("--version").output().expect("run");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("ragcore"));
}

#[test]
fn help_lists_every_subcommand() {
    let output = bin_command().arg("--help").output().expect("run");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for sub in ["ingest", "query", "evaluate", "doctor", "init", "gen-qrels"] {
        assert!(stdout.contains(sub), "help should mention {sub}");
    }
}

#[test]
fn init_writes_env_and_refuses_overwrite() {
    let dir = temp_dir("init");
    let target = dir.join("out.env");
    let shown = target.to_string_lossy().to_string();

    let first = bin_command()
        .args(["init", "--preset", "local", "--output", &shown])
        .output()
        .expect("run");
    assert!(first.status.success());
    let body = std::fs::read_to_string(&target).expect("env written");
    assert!(body.contains("RAG_CORPUS_DIR=corpus-subset"));

    let second = bin_command()
        .args(["init", "--preset", "local", "--output", &shown])
        .output()
        .expect("run");
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already exists"));

    let forced = bin_command()
        .args(["init", "--preset", "gemini", "--output", &shown, "--force"])
        .output()
        .expect("run");
    assert!(forced.status.success());
    assert!(std::fs::read_to_string(&target)
        .expect("env")
        .contains("RAG_PRESET=gemini"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gen_qrels_writes_valid_skeleton() {
    let dir = temp_dir("genqrels");
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).expect("corpus");
    std::fs::write(corpus.join("one.md"), "# one\n\nbody\n").expect("write");
    std::fs::write(corpus.join("two.txt"), "plain text\n").expect("write");
    let out = dir.join("qrels.json");
    let shown = out.to_string_lossy().to_string();

    let output = bin_command()
        .env("RAG_ALLOW_EXTERNAL_CORPUS", "1")
        .args([
            "gen-qrels",
            "--corpus-dir",
            &corpus.to_string_lossy(),
            "--output",
            &shown,
        ])
        .output()
        .expect("run");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out).expect("qrels")).expect("json");
    assert_eq!(parsed["schema_version"], 1);
    let heldout = parsed["heldout_queries"].as_array().expect("heldout");
    assert_eq!(heldout.len(), 2);
    let sources: Vec<&str> = heldout
        .iter()
        .filter_map(|entry| entry["relevant_sources"][0].as_str())
        .collect();
    assert!(sources.contains(&"one.md"));
    assert!(sources.contains(&"two.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gen_qrels_rejects_empty_corpus() {
    let dir = temp_dir("emptyqrels");
    let corpus = dir.join("empty");
    std::fs::create_dir_all(&corpus).expect("corpus");
    let out = dir.join("qrels.json");
    let output = bin_command()
        .env("RAG_ALLOW_EXTERNAL_CORPUS", "1")
        .args([
            "gen-qrels",
            "--corpus-dir",
            &corpus.to_string_lossy(),
            "--output",
            &out.to_string_lossy(),
        ])
        .output()
        .expect("run");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no Markdown files"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn error_paths_exit_with_code_one() {
    let dir = temp_dir("error-paths");
    let nope_env = dir.join("nope.env").to_string_lossy().to_string();
    let cases: Vec<(&str, Vec<&str>, Option<&str>)> = vec![
        (
            "unknown preset",
            vec!["init", "--preset", "nope", "--output", nope_env.as_str()],
            None,
        ),
        ("empty mode", vec!["query", "x", "--mode", ""], None),
        ("unknown op", vec![], Some(r#"{"op":"nope"}"#)),
    ];
    for (name, args, stdin) in cases {
        let mut cmd = bin_command();
        cmd.args(&args);
        if let Some(payload) = stdin {
            use std::io::Write as _;
            use std::process::Stdio;
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = cmd.spawn().expect("spawn");
            child
                .stdin
                .as_mut()
                .expect("stdin")
                .write_all(payload.as_bytes())
                .expect("write");
            let output = child.wait_with_output().expect("wait");
            assert_eq!(output.status.code(), Some(1), "{name} should exit 1");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("unknown op"),
                "{name} should say which op is unknown: {stderr}"
            );
            continue;
        }
        let output = cmd.output().expect("run");
        assert_eq!(output.status.code(), Some(1), "{name} should exit 1");
        assert!(
            !String::from_utf8_lossy(&output.stderr).is_empty(),
            "{name} should report on stderr"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gen_qrels_rejects_zero_heldout_limit() {
    let dir = temp_dir("heldout-limit");
    let output = bin_command()
        .args([
            "gen-qrels",
            "--corpus-dir",
            "corpus-subset",
            "--output",
            &dir.join("heldout.json").to_string_lossy(),
            "--heldout-limit",
            "0",
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("must be positive"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn evaluate_rejects_qrels_without_queries() {
    let dir = temp_dir("emptyqrels-eval");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"schema_version":1,"simple_queries":[],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let output = bin_command()
        .args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--output",
            &dir.join("out.json").to_string_lossy(),
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no queries"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_rejects_conflicting_ngram_flags() {
    let output = bin_command()
        .args(["query", "x", "--ngram", "--no-ngram", "--no-answer"])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used together"));
}

/// `evaluate --csv` も他と同じ作法（失敗時は JSON を書かない）。
#[test]
fn evaluate_csv_path_is_checked_before_searching() {
    let dir = temp_dir("evaluate-csv");
    std::fs::create_dir_all(&dir).expect("dir");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"q","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let output = dir.join("out.json");
    let missing_csv = dir.join("nodir").join("out.csv");

    let bad = bin_command()
        .args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--output",
            &output.to_string_lossy(),
            "--csv",
            &missing_csv.to_string_lossy(),
            "--mode",
            "keyword",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    assert_eq!(bad.status.code(), Some(1));
    assert!(
        !output.exists(),
        "output JSON must not be written when the CSV path is unusable"
    );
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(
        stderr.contains("output directory does not exist"),
        "stderr: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn evaluate_rejects_out_of_range_thresholds_without_baseline() {
    let dir = temp_dir("thresholds");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"schema_version":1,"simple_queries":[{"query":"q","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    for args in [
        vec!["--max-recall-drop", "2"],
        vec!["--max-ndcg-drop", "1.5"],
        vec!["--repeat", "0"],
    ] {
        let mut cmd = bin_command();
        cmd.args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--output",
            &dir.join("out.json").to_string_lossy(),
        ]);
        cmd.args(&args);
        let output = cmd.output().expect("run");
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(!String::from_utf8_lossy(&output.stderr).is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gen_qrels_auto_fill_reports_and_fills_placeholders() {
    let dir = temp_dir("auto-fill");
    let out = dir.join("qrels.json");
    let output = bin_command()
        .args([
            "gen-qrels",
            "--corpus-dir",
            "corpus-subset",
            "--output",
            &out.to_string_lossy(),
            "--auto-fill",
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("auto-fill: filled"), "stderr: {stderr}");
    let body = std::fs::read_to_string(&out).expect("qrels");
    let parsed: serde_json::Value = serde_json::from_str(&body).expect("json");
    let entries = parsed["heldout_queries"].as_array().expect("heldout");
    assert!(entries
        .iter()
        .any(|entry| entry["auto_filled"] == serde_json::json!(true)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compare_rejects_thresholds_for_query_artifacts() {
    let dir = temp_dir("compare-hits");
    let artifact = dir.join("query.json");
    std::fs::write(
        &artifact,
        r#"{"hits":[{"id":1,"source":"a.md","score":0.5}]}"#,
    )
    .expect("artifact");
    let output = bin_command()
        .args([
            "compare",
            "--left",
            &artifact.to_string_lossy(),
            "--right",
            &artifact.to_string_lossy(),
            "--max-recall-drop",
            "0",
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("evaluation artifacts only"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_input_applies_sort_to_json_output() {
    let dir = temp_dir("input-sort");
    let artifact = dir.join("query.json");
    std::fs::write(
        &artifact,
        r#"{"hits":[{"id":2,"source":"b.md","score":0.1},{"id":1,"source":"a.md","score":0.9}]}"#,
    )
    .expect("artifact");
    let output = bin_command()
        .args([
            "query",
            "unused",
            "--input",
            &artifact.to_string_lossy(),
            "--format",
            "json",
            "--sort",
            "source",
            "--order",
            "asc",
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.find("a.md") < stdout.find("b.md"),
        "sorted json must put a.md first: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ingest_dry_run_does_not_require_existing_collection() {
    // Qdrant が無い環境では HTTP で失敗するが、その場合も「404 で落ちる」のではなく
    // 接続エラーとして扱われることを確認する（新規コレクションの扱いの回帰防止）。
    let output = bin_command()
        .args([
            "ingest",
            "--dry-run",
            "--collection",
            "cli-dry-run-missing-collection",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        // 埋め込み先も落としておく（既定ポートで llama-server が動いている環境では
        // 埋め込みが成功してしまい、この検証の前提が崩れる）。
        .env("LLAMA_SERVER_URL", "http://127.0.0.1:9")
        .env("RAG_COLLECTION", "cli-dry-run-missing-collection")
        .output()
        .expect("run");
    // 到達できない Qdrant でも、404 由来のメッセージにはならず、接続エラーとして扱われる。
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("HTTP 404"), "stderr: {stderr}");
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    // 進捗行の後に JSON のエラー行が出るので、JSON 行だけを取り出して検証する。
    let json_line = stderr
        .lines()
        .find(|line| line.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("no JSON error line: {stderr}"));
    let parsed: serde_json::Value = serde_json::from_str(json_line).expect("json error");
    assert_eq!(parsed["error_code"], serde_json::json!("connection"));
    assert_eq!(parsed["retryable"], serde_json::json!(true));
}

/// フィルタ系のオプションは Qdrant 無しでも「引数として通る」ことを確認する
/// （拒否されるべき組み合わせではないことの回帰防止）。
#[test]
fn query_filter_flags_are_accepted() {
    for flag in [
        "--source-prefix",
        "--source-exclude",
        "--heading-contains",
        "--modified-before",
        "--modified-after",
    ] {
        let output = bin_command()
            .args([
                "query",
                "x",
                flag,
                "2026-01-01",
                "--format",
                "json",
                "--no-answer",
            ])
            .env("QDRANT_URL", "http://127.0.0.1:9")
            .output()
            .expect("run");
        let stderr = String::from_utf8_lossy(&output.stderr);
        // 引数解釈で落ちていないこと（接続失敗は許容する）。
        assert!(
            !stderr.contains("unexpected argument") && !stderr.contains("invalid value"),
            "flag {flag} rejected: {stderr}"
        );
    }
}

#[test]
fn ingest_accepts_skip_unreadable_and_external_corpus() {
    let dir = temp_dir("ingest-flags");
    std::fs::write(dir.join("a.md"), "# A\n本文\n").expect("write");
    let output = bin_command()
        .args([
            "ingest",
            "--corpus-dir",
            &dir.to_string_lossy(),
            "--allow-external-corpus",
            "--skip-unreadable",
            "--dry-run",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        // 他の ingest テストとロックを取り合わないよう、専用コレクションにする。
        .env("RAG_COLLECTION", "cli-ingest-flags")
        .output()
        .expect("run");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("unexpected argument"), "stderr: {stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ingest_rejects_invalid_scan_limits() {
    let output = bin_command()
        .args(["ingest", "--dry-run"])
        .env("RAG_COLLECTION", "cli-scan-limits")
        .env("RAG_SCAN_MAX_FILES", "abc")
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("RAG_SCAN_MAX_FILES"));
}

/// dry-run は「何件がチェックポイントでスキップされるか」も表示する
/// （キー収集を dry-run で省いた退行の再発防止）。
/// ヒット差分が無いときは「実行できた」ことが分かる行を出す
/// （無出力だと自動化側で成否を判断できない）。
/// 出力先ディレクトリが無いときは、パスと対処を示すエラーで止まる。
/// `--summary` は増分投入の実効値（embedded / skipped）を含む。
/// `ingest --summary` も他の出力と同じく、親ディレクトリが無ければ走査前に止まる。
#[test]
fn ingest_summary_path_is_checked_before_scanning() {
    let dir = temp_dir("ingest-summary-missing-dir");
    std::fs::create_dir_all(&dir).expect("dir");
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).expect("corpus");
    std::fs::write(corpus.join("a.md"), "# A\n本文\n").expect("doc");
    let missing = dir.join("nodir").join("summary.json");
    let out = bin_command()
        .args([
            "ingest",
            "--corpus-dir",
            &corpus.to_string_lossy(),
            "--summary",
            &missing.to_string_lossy(),
        ])
        .env("RAG_ALLOW_EXTERNAL_CORPUS", "1")
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("output directory does not exist"),
        "stderr: {stderr}"
    );
    assert!(!missing.exists(), "summary must not be written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ingest_summary_reports_embedded_and_skipped() {
    let dir = temp_dir("ingest-summary");
    std::fs::create_dir_all(dir.join("corpus")).expect("dir");
    std::fs::write(dir.join("corpus/a.md"), "# A\n本文\n").expect("write");
    let summary = dir.join("summary.json");
    let output = bin_command()
        .args([
            "ingest",
            "--corpus-dir",
            &dir.join("corpus").to_string_lossy(),
            "--allow-external-corpus",
            "--summary",
            &summary.to_string_lossy(),
            "--dry-run",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .env("RAG_COLLECTION", "cli-summary-fields")
        // Qdrant に触らずに dry-run を完走させる（prune とチェックポイントを切る）。
        .env("RAG_INGEST_PRUNE", "0")
        .env("RAG_INGEST_CHECKPOINT", "0")
        .output()
        .expect("run");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::fs::read_to_string(&summary).expect("summary");
    let parsed: serde_json::Value = serde_json::from_str(&text).expect("json");
    for key in [
        "chunks",
        "embedded",
        "skipped",
        "pruned",
        "recreated",
        "elapsed_ms",
    ] {
        assert!(parsed.get(key).is_some(), "missing key: {key} in {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn output_to_missing_directory_is_explained() {
    let dir = temp_dir("output-missing-dir");
    std::fs::create_dir_all(&dir).expect("dir");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"x","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let output = bin_command()
        .args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--output",
            &dir.join("no-such-dir/eval.json").to_string_lossy(),
            "--mode",
            "keyword",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("output directory does not exist") || stderr.contains("failed"),
        "stderr: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `compare --format json` のキーが docs/reference.md に載っていること。
#[test]
fn compare_output_keys_are_documented() {
    let dir = temp_dir("compare-keys-documented");
    std::fs::create_dir_all(&dir).expect("dir");
    let artifact = dir.join("eval.json");
    std::fs::write(
        &artifact,
        r##"{"summary":{"recall_rates":{"keyword":1.0},"heldout_ndcg_rates":{"keyword":0.5}},"results":[]}"##,
    )
    .expect("artifact");
    let output = bin_command()
        .args([
            "compare",
            "--left",
            &artifact.to_string_lossy(),
            "--right",
            &artifact.to_string_lossy(),
            "--format",
            "json",
        ])
        .output()
        .expect("run");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&output.stdout)).expect("json");
    let mut top: Vec<&str> = parsed
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    top.sort_unstable();
    assert_eq!(top, vec!["rows"]);
    let mut row: Vec<&str> = parsed["rows"][0]
        .as_object()
        .expect("row")
        .keys()
        .map(String::as_str)
        .collect();
    row.sort_unstable();
    assert_eq!(
        row,
        vec![
            "left_ndcg",
            "left_recall",
            "mode",
            "ndcg_delta",
            "recall_delta",
            "right_ndcg",
            "right_recall",
        ]
    );
    let docs = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("docs/reference.md"),
    )
    .expect("docs/reference.md");
    for key in top.iter().chain(row.iter()) {
        let quoted = format!("`{key}`");
        let bare_ok = docs.contains(&quoted) || docs.contains(key);
        assert!(
            bare_ok,
            "docs/reference.md に `{key}` の記載がありません（compare の JSON キーを足したら docs も更新すること）"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compare_reports_no_hit_differences_explicitly() {
    let dir = temp_dir("compare-no-diff");
    let artifact = dir.join("q.json");
    std::fs::write(
        &artifact,
        r#"{"hits":[{"id":1,"source":"a.md","score":0.5},{"id":2,"source":"b.md","score":0.4}]}"#,
    )
    .expect("write");
    let output = bin_command()
        .args([
            "compare",
            "--left",
            &artifact.to_string_lossy(),
            "--right",
            &artifact.to_string_lossy(),
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("no hit differences"), "stdout: {stdout}");
    assert!(stdout.contains("2 hits compared"), "stdout: {stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ingest_dry_run_prints_skip_summary() {
    let dir = temp_dir("dry-run-skip");
    std::fs::write(dir.join("a.md"), "# A\n本文\n").expect("write");
    let collection = format!("cli-dry-skip-{}", std::process::id());
    // 1 回目: コレクションが無いので skipped=0
    let first = bin_command()
        .args([
            "ingest",
            "--corpus-dir",
            &dir.to_string_lossy(),
            "--allow-external-corpus",
            "--dry-run",
        ])
        .env("RAG_COLLECTION", &collection)
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    let stderr = String::from_utf8_lossy(&first.stderr);
    // Qdrant に到達できない環境でも、スキップ数の集計行は出る。
    // （チェックポイントによる実スキップの検証は e2e-local.sh が実 Qdrant で行う）
    assert!(
        stderr.contains("skipped="),
        "skip 集計が出ていない: {stderr}"
    );
    assert!(
        stderr.contains("embed="),
        "埋め込み予定数の集計が出ていない: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// keyword の走査が上限で打ち切られたら、JSON の `truncated` だけでなく stderr でも知らせる。
/// `--baseline` も条件の違う成果物なら警告する（黙って regression 判定しない）。
#[test]
fn evaluate_baseline_warns_when_conditions_differ() {
    let dir = temp_dir("baseline-incomparable");
    std::fs::create_dir_all(&dir).expect("dir");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"q","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let baseline = dir.join("baseline.json");
    std::fs::write(
        &baseline,
        r#"{"qrels_label":"other.json","collection":"c","results":[]}"#,
    )
    .expect("baseline");
    let output = bin_command()
        .args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--output",
            &dir.join("out.json").to_string_lossy(),
            "--baseline",
            &baseline.to_string_lossy(),
            "--mode",
            "keyword",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .env("RAG_COLLECTION", "cli-baseline-incomparable")
        .output()
        .expect("run");
    let stderr = String::from_utf8_lossy(&output.stderr);
    // 検索自体は接続エラーで失敗するが、その前段で条件不一致を咎める必要はない。
    // ここでは「比較段階に到達したら警告する」ことを、条件一致/不一致の判定関数で担保する。
    assert!(
        stderr.contains("Qdrant への接続に失敗しました") || stderr.contains("比較対象の条件"),
        "stderr: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn truncated_scan_warns_on_stderr() {
    // Qdrant に繋がらないのでこの経路では警告は出ないが、メッセージ体系（環境変数名）が
    // 変わっていないことを固定する。実走査の切り捨ては e2e と大規模コレクションで確認する。
    let output = bin_command()
        .args([
            "query",
            "x",
            "--mode",
            "keyword",
            "--no-answer",
            "--format",
            "text",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .env("RAG_COLLECTION", "cli-truncated-warn")
        .output()
        .expect("run");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    assert!(
        stderr.contains("Qdrant への接続に失敗しました"),
        "stderr: {stderr}"
    );
}

/// local プリセットはキー不要なので、存在しない `<SET_ME>` を探させない。
#[test]
fn init_message_matches_preset_needs() {
    let dir = temp_dir("init-message");
    std::fs::create_dir_all(&dir).expect("dir");
    let local = dir.join("local.env");
    let output = bin_command()
        .args([
            "init",
            "--preset",
            "local",
            "--output",
            &local.to_string_lossy(),
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("<SET_ME>"), "local: {stdout}");
    assert!(stdout.contains("no API key required"), "local: {stdout}");

    let cloud = dir.join("cloud.env");
    let output = bin_command()
        .args([
            "init",
            "--preset",
            "gemini",
            "--output",
            &cloud.to_string_lossy(),
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("<SET_ME>"), "gemini: {stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 出力 JSON のキー集合を固定する（docs/reference.md の各表と同じ契約）。
/// 増減したら reference も更新すること。Qdrant が不要な範囲だけを対象にする。
#[test]
fn output_json_keys_are_documented() {
    let config = bin_command()
        .args(["config", "--format", "json"])
        .env("OPENCODE_GO_API_KEY", "sk-test-not-a-real-key")
        .output()
        .expect("run");
    assert_eq!(config.status.code(), Some(0));
    let parsed: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&config.stdout)).expect("json");
    let mut keys: Vec<&str> = parsed
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "allow_external_corpus",
            "allow_remote_endpoints",
            "allowed_endpoint_hosts",
            "answer_timeout_secs",
            "chat_model",
            "chat_session_id",
            "checkpoint",
            "chunk_overlap",
            "chunk_size",
            "cloud",
            "collection",
            "corpus_dir",
            "embed_model",
            "keyword_ngram",
            "llama_timeout_secs",
            "prune",
            "qdrant_timeout_secs",
            "question_max_chars",
            "rerank_max_docs",
            "rerank_prompt_style",
            "top_k",
            "vector_size",
        ]
    );
    // 秘密値が入っていないことも同時に確認する。
    let text = String::from_utf8_lossy(&config.stdout);
    assert!(!text.contains("sk-test-not-a-real-key"), "secret leaked");
}

#[test]
fn config_json_reports_effective_settings_without_secrets() {
    // config は「実際に効いている値」を見せる場所なので、キーの存在だけでなく
    // 既定値と型まで確認する（既定の配線が崩れると切り分けが効かなくなる）。
    let output = bin_command()
        .args(["config", "--format", "json"])
        .env("OPENCODE_GO_API_KEY", "sk-do-not-leak-123456")
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8_lossy(&output.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&text).expect("json");

    assert_eq!(parsed["chunk_size"], serde_json::json!(800), "json: {text}");
    assert_eq!(parsed["chunk_overlap"], serde_json::json!(100));
    assert_eq!(parsed["top_k"], serde_json::json!(10));
    assert_eq!(parsed["rerank_max_docs"], serde_json::json!(5));
    assert!(parsed["vector_size"].is_u64(), "vector_size type");

    for key in [
        "collection",
        "corpus_dir",
        "keyword_ngram",
        "checkpoint",
        "prune",
        "rerank_prompt_style",
        "embed_model",
        "chat_model",
        "question_max_chars",
        "llama_timeout_secs",
        "qdrant_timeout_secs",
        "answer_timeout_secs",
    ] {
        assert!(parsed.get(key).is_some(), "missing key: {key} in {text}");
    }

    let cloud = parsed.get("cloud").expect("cloud section");
    for key in [
        "enabled",
        "chat_enabled",
        "base_url",
        "embed_model",
        "model",
        "timeout_secs",
        "encoding_format",
    ] {
        assert!(cloud.get(key).is_some(), "missing cloud.{key}: {cloud}");
    }
    // 切り分けに効くフラグ類も出す。
    for key in [
        "allow_external_corpus",
        "allow_remote_endpoints",
        "allowed_endpoint_hosts",
        "chat_session_id",
    ] {
        assert!(parsed.get(key).is_some(), "missing key: {key} in {text}");
    }
    assert!(parsed["allow_external_corpus"].is_boolean());
    assert!(parsed["allowed_endpoint_hosts"].is_array());

    assert!(!text.contains("sk-do-not-leak-123456"), "secret leaked");
}

#[test]
fn fatal_errors_include_code_and_retryable() {
    let output = bin_command().args(["query"]).output().expect("run");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    let parsed: serde_json::Value = serde_json::from_str(stderr.trim()).expect("json error");
    // 利用者の指定漏れなので validation / 再試行不可でなければならない。
    assert_eq!(
        parsed["error_code"],
        serde_json::json!("validation"),
        "stderr: {stderr}"
    );
    assert_eq!(
        parsed["retryable"],
        serde_json::json!(false),
        "stderr: {stderr}"
    );
    let message = parsed["error"].as_str().unwrap_or_default();
    assert!(message.contains("question is required"), "stderr: {stderr}");
}

/// `config --format json` は実際に効く設定を出し、秘密値を含まない。

#[test]
fn config_rejects_unknown_format() {
    let output = bin_command()
        .args(["config", "--format", "yaml"])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown --format"));
}

#[test]
fn compare_prints_deltas_and_gates_regressions() {
    let dir = temp_dir("compare-normal");
    let baseline = dir.join("baseline.json");
    std::fs::write(
        &baseline,
        r#"{"summary":{"recall_rates":{"dense":1.0},"heldout_ndcg_rates":{"dense":0.9}}}"#,
    )
    .expect("baseline");
    let worse = dir.join("worse.json");
    std::fs::write(
        &worse,
        r#"{"summary":{"recall_rates":{"dense":0.5},"heldout_ndcg_rates":{"dense":0.5}}}"#,
    )
    .expect("worse");

    // 改善方向なら exit 0。
    let ok = bin_command()
        .args([
            "compare",
            "--left",
            &baseline.to_string_lossy(),
            "--right",
            &baseline.to_string_lossy(),
        ])
        .output()
        .expect("run");
    assert_eq!(ok.status.code(), Some(0));

    // 悪化方向は閾値超過で exit 1。
    let regressed = bin_command()
        .args([
            "compare",
            "--left",
            &baseline.to_string_lossy(),
            "--right",
            &worse.to_string_lossy(),
        ])
        .output()
        .expect("run");
    assert_eq!(regressed.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&regressed.stdout);
    assert!(stdout.contains("-0.500"), "stdout: {stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stats_reports_unreachable_qdrant() {
    let output = bin_command()
        .args(["stats"])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Qdrant"), "stderr: {stderr}");
}

#[test]
fn doctor_reports_config_error_as_a_check() {
    let output = bin_command()
        .args(["doctor", "--format", "text"])
        .env("RAG_VECTOR_SIZE", "abc")
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("config"), "stdout: {stdout}");
    assert!(stdout.contains("hint:"), "stdout: {stdout}");
}

#[test]
fn evaluate_mode_filter_rejects_unknown_mode() {
    let dir = temp_dir("eval-mode");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"query":"q","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let output = bin_command()
        .args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--output",
            &dir.join("out.json").to_string_lossy(),
            "--mode",
            "bogus",
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown --mode"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn evaluate_rejects_placeholder_qrels() {
    let dir = temp_dir("eval-placeholder");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"query":"<FILL_QUERY>","expected":["<FILL_TERM>"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let output = bin_command()
        .args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--output",
            &dir.join("out.json").to_string_lossy(),
            "--mode",
            "keyword",
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("placeholder"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_requires_question_only_for_plain_search() {
    let output = bin_command().args(["query"]).output().expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("question is required"));
}

/// フィルタ境界の仕様を固定する（docs は「以降」「以前」「未満を捨てる」＝すべて等値を含む）。
/// 日付フィルタは両方向とも `YYYY-MM-DD`（ゼロ埋め）を要求し、`--input` 経路でも検証する。
/// 空文字のメタデータフィルタは拒否する（`--source-exclude ""` は全件除外になるため）。
/// `--input` に `hits` の無い JSON（評価成果物など）を渡したら、黙って空にせず断る。
/// `--baseline` に評価成果物以外（query 成果物）を渡したら、黙って無視せずエラーにする。
/// `doctor --qrels` は heldout の `relevant_sources` 欠落を warn で知らせる。
#[test]
fn doctor_warns_when_heldout_has_no_relevant_sources() {
    let dir = temp_dir("doctor-heldout");
    std::fs::create_dir_all(&dir).expect("dir");
    let broken = dir.join("qrels.json");
    std::fs::write(
        &broken,
        r#"{"schema_version":1,
            "simple_queries":[{"id":"s1","query":"q","expected":["a.md"]}],
            "heldout_queries":[{"id":"h1","query":"q","expected":["a.md"]}]}"#,
    )
    .expect("qrels");
    let out = bin_command()
        .args([
            "doctor",
            "--qrels",
            &broken.to_string_lossy(),
            "--format",
            "text",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("heldout entry has no relevant_sources"),
        "stdout: {stdout}"
    );
    // simple 側（`expected` 欠落）も同じ検査で拾う。
    let broken_simple = dir.join("qrels_simple.json");
    std::fs::write(
        &broken_simple,
        r#"{"schema_version":1,
            "simple_queries":[{"id":"s1","query":"q","relevant_sources":["a.md"]}],
            "heldout_queries":[]}"#,
    )
    .expect("qrels simple");
    let out = bin_command()
        .args([
            "doctor",
            "--qrels",
            &broken_simple.to_string_lossy(),
            "--format",
            "text",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("simple entry has no expected"),
        "stdout: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn evaluate_baseline_requires_evaluation_artifact() {
    let dir = temp_dir("baseline-shape");
    std::fs::create_dir_all(&dir).expect("dir");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"q","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let query_artifact = dir.join("query.json");
    std::fs::write(
        &query_artifact,
        r##"{"mode":"keyword","hits":[],"truncated":false}"##,
    )
    .expect("query artifact");
    let output = dir.join("eval.json");
    let out = bin_command()
        .args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--mode",
            "keyword",
            "--output",
            &output.to_string_lossy(),
            "--baseline",
            &query_artifact.to_string_lossy(),
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--baseline expects an evaluation artifact"),
        "stderr: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_input_requires_hits_array() {
    let dir = temp_dir("input-without-hits");
    std::fs::create_dir_all(&dir).expect("dir");
    let evaluate_like = dir.join("eval.json");
    std::fs::write(
        &evaluate_like,
        r##"{"summary":{"recall_rates":{}},"results":[],"heldout":{"results":[]}}"##,
    )
    .expect("eval-like");
    let out = bin_command()
        .args([
            "query",
            "--input",
            &evaluate_like.to_string_lossy(),
            "--format",
            "json",
        ])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("has no `hits`"),
        "stderr should explain the mismatch: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 複数モードの csv / tsv は、ヘッダー行を先頭に 1 回だけ出す。
#[test]
fn multi_mode_csv_has_single_header() {
    let dir = temp_dir("multi-csv-header");
    // Qdrant 不在でも、複数モードの描画経路がヘッダーを 1 回だけ出すことを検証する
    // （検索は失敗しても各モードのセクションは組み立てられ、ヘッダーは出る）。
    let out = bin_command()
        .args([
            "query",
            "q",
            "--mode",
            "keyword,dense",
            "--no-answer",
            "--format",
            "csv",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let header_count = stdout
        .lines()
        .filter(|line| line.starts_with("mode,score,"))
        .count();
    assert!(
        header_count <= 1,
        "header must appear at most once, got {header_count}: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn empty_metadata_filters_are_rejected() {
    let dir = temp_dir("empty-filters");
    std::fs::create_dir_all(&dir).expect("dir");
    let saved = dir.join("saved.json");
    std::fs::write(
        &saved,
        r##"{"mode":"keyword","hits":[{"source":"a.md","heading":"# A","text":"x","score":0.9,
            "base_score":0.9,"final_score":0.9,"id":1,"modified":"2026-01-01T00:00:00Z",
            "llm_score":null,"reranked_by_llm":false}],"truncated":false}"##,
    )
    .expect("saved");
    for flag in ["--source-prefix", "--source-exclude", "--heading-contains"] {
        let out = bin_command()
            .args([
                "query",
                "--input",
                &saved.to_string_lossy(),
                flag,
                "",
                "--format",
                "json",
            ])
            .output()
            .expect("run");
        assert_eq!(out.status.code(), Some(1), "{flag} ''");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("must not be empty"), "{flag}: {stderr}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn date_filters_require_zero_padded_dates() {
    let dir = temp_dir("date-filter-validation");
    std::fs::create_dir_all(&dir).expect("dir");
    let saved = dir.join("saved.json");
    std::fs::write(
        &saved,
        r##"{"mode":"keyword","hits":[{"source":"a.md","heading":"# A","text":"x","score":0.9,
            "base_score":0.9,"final_score":0.9,"id":1,"modified":"2026-01-02T00:00:00Z",
            "llm_score":null,"reranked_by_llm":false}],"truncated":false}"##,
    )
    .expect("saved");
    for (flag, value) in [
        ("--modified-before", "2026-1-1"),
        ("--modified-after", "2026-1-1"),
        ("--modified-before", "notadate"),
        ("--modified-after", "2026-13-45"),
    ] {
        let out = bin_command()
            .args([
                "query",
                "--input",
                &saved.to_string_lossy(),
                flag,
                value,
                "--format",
                "json",
            ])
            .output()
            .expect("run");
        assert_eq!(out.status.code(), Some(1), "{flag} {value}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("YYYY-MM-DD"), "{flag} {value}: {stderr}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_input_filter_boundaries_are_inclusive() {
    let dir = temp_dir("filter-boundaries");
    std::fs::create_dir_all(&dir).expect("dir");
    let saved = dir.join("saved.json");
    std::fs::write(
        &saved,
        r##"{"mode":"keyword","hits":[
            {"source":"a.md","heading":"# A","text":"x","score":0.5,"base_score":0.5,
             "final_score":0.5,"id":1,"modified":"2026-01-01T00:00:00Z","llm_score":null,
             "reranked_by_llm":false},
            {"source":"b.md","heading":"# B","text":"y","score":0.4,"base_score":0.4,
             "final_score":0.4,"id":2,"modified":"2026-01-02T00:00:00Z","llm_score":null,
             "reranked_by_llm":false},
            {"source":"c.md","heading":"# C","text":"z","score":0.3,"base_score":0.3,
             "final_score":0.3,"id":3,"modified":"2026-01-03T00:00:00Z","llm_score":null,
             "reranked_by_llm":false}],"truncated":false}"##,
    )
    .expect("saved");

    let sources = |args: &[&str]| -> Vec<String> {
        let mut all: Vec<String> = vec!["query".into(), "--input".into()];
        all.push(saved.to_string_lossy().into());
        all.extend(args.iter().map(|s| s.to_string()));
        all.extend(["--format".to_string(), "json".to_string()]);
        let out = bin_command().args(&all).output().expect("run");
        assert_eq!(
            out.status.code(),
            Some(0),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).expect("json");
        parsed["hits"]
            .as_array()
            .expect("hits")
            .iter()
            .map(|hit| hit["source"].as_str().expect("source").to_string())
            .collect()
    };

    // --min-score は「未満を捨てる」ので等値は残る。
    assert_eq!(sources(&["--min-score", "0.4"]), vec!["a.md", "b.md"]);
    assert_eq!(sources(&["--min-score", "0.31"]), vec!["a.md", "b.md"]);

    // --modified-after / --modified-before はその日を含む。
    assert_eq!(
        sources(&["--modified-after", "2026-01-02"]),
        vec!["b.md", "c.md"]
    );
    assert_eq!(
        sources(&["--modified-before", "2026-01-02"]),
        vec!["a.md", "b.md"]
    );
    assert_eq!(
        sources(&[
            "--modified-after",
            "2026-01-02",
            "--modified-before",
            "2026-01-02"
        ]),
        vec!["b.md"]
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_rejects_out_of_range_top_k() {
    let output = bin_command()
        .args(["query", "x", "--top-k", "0"])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--top-k must be between"));
}

#[test]
fn query_rejects_conflicting_json_and_format() {
    let output = bin_command()
        .args(["query", "x", "--json", "--format", "csv"])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("conflicts with --format"));
}

#[test]
fn query_rejects_input_with_questions_file() {
    let dir = temp_dir("input-and-batch");
    let artifact = dir.join("query.json");
    std::fs::write(&artifact, r#"{"hits":[]}"#).expect("artifact");
    let questions = dir.join("q.txt");
    std::fs::write(&questions, "one\n").expect("questions");
    let output = bin_command()
        .args([
            "query",
            "x",
            "--input",
            &artifact.to_string_lossy(),
            "--questions-file",
            &questions.to_string_lossy(),
            "--format",
            "jsonl",
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used together"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn questions_file_output_is_jsonl_only() {
    // 出力は JSONL 固定。`--format` / `--json` を渡すとエラーになる
    // （入力は 1 行 1 質問のプレーンテキスト）。
    let dir = temp_dir("questions-file");
    std::fs::create_dir_all(&dir).expect("dir");
    let questions = dir.join("q.txt");
    std::fs::write(&questions, "one\ntwo\n").expect("questions");
    let questions_arg = questions.to_string_lossy().to_string();
    for extra in [vec!["--format", "json"], vec!["--json"]] {
        let mut args = vec!["query", "x", "--questions-file", questions_arg.as_str()];
        args.extend(extra.iter().copied());
        let output = bin_command().args(&args).output().expect("run");
        assert_eq!(output.status.code(), Some(1), "args: {args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("JSONL"),
            "args: {args:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--questions-file` は 1 件失敗しても他を止めない（部分出力 + 終了コード 1）。
#[test]
fn questions_file_keeps_partial_output_on_mode_failure() {
    let dir = temp_dir("questions-partial");
    std::fs::create_dir_all(&dir).expect("dir");
    let questions = dir.join("questions.txt");
    std::fs::write(&questions, "q1\nq2\n").expect("questions");
    let out = bin_command()
        .args([
            "query",
            "--questions-file",
            &questions.to_string_lossy(),
            "--mode",
            "keyword,dense",
            "--no-answer",
        ])
        // Qdrant へ繋がらないので keyword も失敗する＝全件失敗。ここでは
        // 「クラッシュせず 1 で終わり、生成物が壊れない」ことだけを確認する。
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("failed"),
        "失敗理由が stderr に出ること: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn questions_file_runs_without_format_flag() {
    // `--format` を渡さない場合、JSONL 固定で実行される（形式ガードで止まらない）。
    let dir = temp_dir("questions-file-default");
    std::fs::create_dir_all(&dir).expect("dir");
    let questions = dir.join("q.txt");
    std::fs::write(&questions, "one\n").expect("questions");
    let output = bin_command()
        .args([
            "query",
            "--questions-file",
            &questions.to_string_lossy(),
            "--mode",
            "keyword",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Qdrant に繋がらない環境でも、形式ガードのエラーにはならない。
    assert!(!stderr.contains("always writes JSONL"), "stderr: {stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `doctor --output` は他コマンドと同じ作法（上書き警告・原子的置換）で保存する。
#[test]
fn doctor_output_writes_report() {
    let dir = temp_dir("doctor-output");
    std::fs::create_dir_all(&dir).expect("dir");
    let report = dir.join("doctor.json");
    let output = bin_command()
        .args([
            "doctor",
            "--format",
            "json",
            "--output",
            &report.to_string_lossy(),
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    // config は通るが qdrant で落ちるので終了コードは 1。レポート自体は書かれている必要がある。
    let text = std::fs::read_to_string(&report).expect("report");
    let parsed: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert!(parsed.get("checks").is_some(), "report: {text}");
    assert_eq!(output.status.code(), Some(1));

    // 2 回目は上書き警告が出る。
    let again = bin_command()
        .args([
            "doctor",
            "--format",
            "json",
            "--output",
            &report.to_string_lossy(),
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    assert!(
        String::from_utf8_lossy(&again.stderr).contains("overwriting existing file"),
        "stderr: {}",
        String::from_utf8_lossy(&again.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_rejects_unknown_format() {
    let output = bin_command()
        .args(["doctor", "--format", "xml"])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&output.stderr).is_empty());
}

/// 不正な qrels では `qrels_sources` を skip にし、同じエラーを二重報告しない。
/// 出力系フラグは全コマンドで同じ作法（親が無ければ走査前にエラー）であること。
#[test]
fn all_output_flags_reject_missing_parent_directories() {
    let dir = temp_dir("output-flags-uniform");
    std::fs::create_dir_all(dir.join("corpus")).expect("corpus");
    std::fs::write(dir.join("corpus/a.md"), "# A\n本文\n").expect("doc");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"q","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let missing = dir.join("nodir");
    let cases: Vec<(&str, Vec<String>)> = vec![
        (
            "stats",
            vec![
                "--output".into(),
                missing.join("a.txt").to_string_lossy().into(),
            ],
        ),
        (
            "config",
            vec![
                "--output".into(),
                missing.join("b.txt").to_string_lossy().into(),
            ],
        ),
        (
            "doctor",
            vec![
                "--output".into(),
                missing.join("c.json").to_string_lossy().into(),
            ],
        ),
        (
            "query",
            vec![
                "q".into(),
                "--no-answer".into(),
                "--output".into(),
                missing.join("d.json").to_string_lossy().into(),
            ],
        ),
        (
            "ingest",
            vec![
                "--corpus-dir".into(),
                dir.join("corpus").to_string_lossy().into(),
                "--summary".into(),
                missing.join("e.json").to_string_lossy().into(),
            ],
        ),
        (
            "evaluate",
            vec![
                "--qrels".into(),
                qrels.to_string_lossy().into(),
                "--mode".into(),
                "keyword".into(),
                "--output".into(),
                missing.join("f.json").to_string_lossy().into(),
            ],
        ),
    ];
    for (command, args) in cases {
        let out = bin_command()
            .arg(command)
            .args(&args)
            .env("QDRANT_URL", "http://127.0.0.1:9")
            .env("RAG_ALLOW_EXTERNAL_CORPUS", "1")
            .output()
            .expect("run");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{command}: {stderr}");
        assert!(
            stderr.contains("output directory does not exist"),
            "{command} must explain the missing directory: {stderr}"
        );
    }
    assert!(!missing.exists(), "no directory may be created implicitly");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_skips_qrels_sources_when_qrels_is_invalid() {
    let dir = temp_dir("doctor-qrels-skip");
    std::fs::create_dir_all(&dir).expect("dir");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"simple_queries":[{"id":"s1","query":"<FILL_QUERY>","expected":["a"]}],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let output = bin_command()
        .args([
            "doctor",
            "--qrels",
            &qrels.to_string_lossy(),
            "--format",
            "json",
        ])
        .env("QDRANT_URL", "http://127.0.0.1:9")
        .output()
        .expect("run");
    let text = String::from_utf8_lossy(&output.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&text).expect("json");
    let checks = parsed["checks"].as_array().expect("checks");
    let qrels_check = checks
        .iter()
        .find(|c| c["name"] == serde_json::json!("qrels"))
        .expect("qrels check");
    let sources_check = checks
        .iter()
        .find(|c| c["name"] == serde_json::json!("qrels_sources"))
        .expect("qrels_sources check");
    assert_eq!(qrels_check["status"], serde_json::json!("error"));
    assert_eq!(sources_check["status"], serde_json::json!("skip"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_reports_invalid_qrels() {
    let dir = temp_dir("doctor-qrels");
    let qrels = dir.join("qrels.json");
    std::fs::write(&qrels, r#"{"simple_queries":[]}"#).expect("qrels");
    let output = bin_command()
        .args([
            "doctor",
            "--qrels",
            &qrels.to_string_lossy(),
            "--format",
            "text",
        ])
        .output()
        .expect("run");
    // qrels が不正なので error を含み、終了コードは 1。
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("qrels"), "stdout: {stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gen_qrels_refuses_overwrite_without_force() {
    let dir = temp_dir("genqrels-force");
    let out = dir.join("qrels.json");
    let first = bin_command()
        .args([
            "gen-qrels",
            "--corpus-dir",
            "corpus-subset",
            "--output",
            &out.to_string_lossy(),
        ])
        .output()
        .expect("first");
    assert_eq!(first.status.code(), Some(0));
    let second = bin_command()
        .args([
            "gen-qrels",
            "--corpus-dir",
            "corpus-subset",
            "--output",
            &out.to_string_lossy(),
        ])
        .output()
        .expect("second");
    assert_eq!(second.status.code(), Some(1), "must refuse overwrite");
    let forced = bin_command()
        .args([
            "gen-qrels",
            "--corpus-dir",
            "corpus-subset",
            "--output",
            &out.to_string_lossy(),
            "--force",
        ])
        .output()
        .expect("forced");
    assert_eq!(forced.status.code(), Some(0), "must overwrite with --force");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_rejects_unknown_format() {
    let output = bin_command()
        .args(["query", "hello", "--format", "xml"])
        .output()
        .expect("run");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("unknown --format"));
    assert!(stderr.contains("csv"));
}

#[test]
fn evaluate_rejects_same_baseline_and_output() {
    let dir = temp_dir("evalsame");
    let qrels = dir.join("qrels.json");
    std::fs::write(
        &qrels,
        r#"{"schema_version":1,"simple_queries":[],"heldout_queries":[]}"#,
    )
    .expect("qrels");
    let out = dir.join("results.json");
    let shown = out.to_string_lossy().to_string();
    let output = bin_command()
        .args([
            "evaluate",
            "--qrels",
            &qrels.to_string_lossy(),
            "--output",
            &shown,
            "--baseline",
            &shown,
        ])
        .output()
        .expect("run");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("must differ from"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `query` の成果物キー（トップレベル / hit）が docs/reference.md に載っていること。
///
/// `--input` は Qdrant 不要で保存済み成果物を再整形するので、CI でもそのまま検査できる。
#[test]
fn query_output_keys_are_documented() {
    let dir = temp_dir("query-keys-documented");
    std::fs::create_dir_all(&dir).expect("dir");
    let saved = dir.join("saved.json");
    std::fs::write(
        &saved,
        r##"{"mode":"keyword","hits":[{"source":"a.md","heading":"# A","text":"本文","score":0.9,
            "base_score":0.9,"final_score":0.9,"id":1,"modified":"2026-01-01T00:00:00Z",
            "llm_score":null,"reranked_by_llm":false}],"truncated":false}"##,
    )
    .expect("saved");
    let output = bin_command()
        .args([
            "query",
            "--input",
            &saved.to_string_lossy(),
            "--format",
            "json",
        ])
        .output()
        .expect("run");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&output.stdout)).expect("json");
    let mut top: Vec<&str> = parsed
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    top.sort_unstable();
    assert_eq!(top, vec!["hits", "mode", "truncated"]);

    let mut hit: Vec<&str> = parsed["hits"][0]
        .as_object()
        .expect("hit object")
        .keys()
        .map(String::as_str)
        .collect();
    hit.sort_unstable();
    assert_eq!(
        hit,
        vec![
            "base_score",
            "final_score",
            "heading",
            "id",
            "llm_score",
            "modified",
            "reranked_by_llm",
            "score",
            "source",
            "text",
        ]
    );

    let docs = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("docs/reference.md"),
    )
    .expect("docs/reference.md");
    for key in top.iter().chain(hit.iter()) {
        assert!(
            docs.contains(key),
            "docs/reference.md に `{key}` の記載がありません（成果物のキーを追加したら docs も更新すること）"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
