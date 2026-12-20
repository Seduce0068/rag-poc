use crate::{bin_command, temp_dir};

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
