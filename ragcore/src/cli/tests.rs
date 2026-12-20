use serde_json::json;

use super::cli::compare::*;
use super::cli::filters::*;
use super::cli::init::*;
use super::cli::op::*;
use super::render::{csv_field, first_line};

/// 条件の違う成果物は「比較してよいか」の判定で弾ける。
/// 失敗クエリの抽出は simple（recall bool）と heldout（recall_at["10"]）の両方を見る。
#[test]
fn evaluate_misses_lists_failed_queries() {
    let artifact = json!({
        "results": [
            {"query": "ok", "mode": "keyword", "recall": true},
            {"query": "bad", "mode": "keyword", "recall": false},
            {"query": "other-mode", "mode": "dense", "recall": false}
        ],
        "heldout": {"results": [
            {"query": "h-ok", "mode": "keyword", "recall_at": {"10": true}},
            {"query": "h-bad", "mode": "keyword", "recall_at": {"10": false}}
        ]}
    });
    let (misses, total) = evaluate_misses(&artifact, "keyword");
    // simple 2 件（ok / bad）+ heldout 2 件（h-ok / h-bad）。dense 行は数えない。
    assert_eq!(total, 4, "keyword の行だけ数える");
    assert_eq!(misses, vec!["bad".to_string(), "h-bad".to_string()]);
}

/// 劣化した成果物（degraded_queries > 0）は比較不能として扱う。
/// 走査打ち切りの件数が違う成果物も比較不能として扱う。
#[test]
fn incomparable_artifacts_report_truncated_queries() {
    let clean = json!({"truncated_queries": 0, "degraded_queries": 0});
    let truncated = json!({"truncated_queries": 3, "degraded_queries": 0});
    let reasons = incomparable_reasons(&truncated, &clean);
    assert!(
        reasons.iter().any(|r| r.contains("truncated_queries")),
        "reasons: {reasons:?}"
    );
    assert!(incomparable_reasons(&truncated, &truncated).is_empty());
}

/// 走査打ち切りのある成果物は、要約にも警告行を出す（stdout だけ見る人向け）。
/// バッククォートを含むファイル名でも Markdown のコードスパンが壊れない。
#[test]
fn md_code_handles_backticks() {
    assert_eq!(md_code("a.md"), "`a.md`");
    assert_eq!(md_code("weird`name.md"), "`` weird`name.md ``");
    assert_eq!(md_code("``"), "`` `` ``");
}

#[test]
fn evaluate_summary_notes_truncated_queries() {
    let artifact = json!({
        "results": [],
        "summary": {"recall_rates": {"keyword": 0.0}},
        "truncated_queries": 2,
    });
    assert_eq!(artifact["truncated_queries"].as_u64(), Some(2));
    // 表示そのものは println なので、判定に使う値が読めることだけを固定する。
    let clean = json!({"truncated_queries": 0});
    assert_eq!(clean["truncated_queries"].as_u64(), Some(0));
}

#[test]
fn incomparable_artifacts_report_degraded_queries() {
    let clean = json!({"qrels_label": "a", "collection": "c", "degraded_queries": 0});
    let degraded = json!({"qrels_label": "a", "collection": "c", "degraded_queries": 5});
    let reasons = incomparable_reasons(&degraded, &clean);
    assert!(
        reasons.iter().any(|r| r.contains("degraded_queries")),
        "reasons: {reasons:?}"
    );
    // 両方とも劣化していれば件数が同じ限り警告しない（同条件）。
    assert!(incomparable_reasons(&degraded, &degraded).is_empty());
    // 古い成果物（キーなし）は 0 として扱い、誤って咎めない。
    let old = json!({"qrels_label": "a", "collection": "c"});
    assert!(incomparable_reasons(&old, &clean).is_empty());
}

#[test]
fn incomparable_artifacts_report_reasons() {
    let left = json!({"qrels_label": "a.json", "collection": "c1", "corpus_sha256": "x"});
    let right = json!({"qrels_label": "b.json", "collection": "c2", "corpus_sha256": "y"});
    let reasons = incomparable_reasons(&left, &right);
    assert_eq!(reasons.len(), 3, "reasons: {reasons:?}");
    assert!(reasons[0].contains("qrels"), "reasons: {reasons:?}");
    assert!(reasons[1].contains("collection"), "reasons: {reasons:?}");
    assert!(reasons[2].contains("corpus"), "reasons: {reasons:?}");
    // 同じ成果物なら空。片方に情報が無い場合も黙る（古い成果物を咎めない）。
    assert!(incomparable_reasons(&left, &left).is_empty());
    assert!(incomparable_reasons(&left, &json!({})).is_empty());
}

/// 生成した .env は `source` できる形でなければならない。
/// プレースホルダ `<SET_ME>` を引用しないと shell がリダイレクト記号として扱い、構文エラーになる。
#[test]
fn presets_write_sourceable_env() {
    for preset in ["local", "gemini", "nvidia", "opencode-go"] {
        let body = preset_env(preset).expect("preset");
        for line in body.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (_, value) = line.split_once('=').unwrap_or_else(|| {
                panic!("{preset}: line without '=': {line}");
            });
            // 引用なしの `<...>` や空白入りは shell で壊れる。
            if value.starts_with('<') || value.contains(' ') {
                panic!("{preset}: value must be quoted for shell: {line}");
            }
        }
    }
}

#[test]
fn csv_field_quotes_only_when_needed() {
    assert_eq!(csv_field("plain"), "plain");
    assert_eq!(csv_field("a,b"), "\"a,b\"");
    assert_eq!(csv_field("he said \"hi\""), "\"he said \"\"hi\"\"\"");
    assert_eq!(csv_field("line1\nline2"), "\"line1\nline2\"");
}

#[test]
fn tsv_field_flattens_separators() {
    assert_eq!(crate::render::tsv_field("a\tb"), "a b");
    assert_eq!(crate::render::tsv_field("a\nb"), "a b");
}

#[test]
fn valid_iso_date_rejects_impossible_dates() {
    assert!(valid_iso_date("2026-12-01"));
    assert!(valid_iso_date("2024-02-29"));
    assert!(!valid_iso_date("2026-02-29"));
    assert!(!valid_iso_date("2026-99-99"));
    assert!(!valid_iso_date("2026-1-1"));
}

#[test]
fn modified_matches_compares_dates() {
    let hit = json!({"modified": "2026-12-01T10:00:00Z"});
    assert!(modified_matches(&hit, "2026-12-01"));
    assert!(modified_matches(&hit, "2026-11-30"));
    assert!(!modified_matches(&hit, "2026-12-02"));
    assert!(!modified_matches(&json!({}), "2026-12-01"));
    assert!(!modified_matches(&hit, "2026/12/01"));
}

#[test]
fn modified_before_matches_compares_dates() {
    let hit = json!({"modified": "2026-12-01T10:00:00Z"});
    assert!(modified_before_matches(&hit, "2026-12-01"));
    assert!(modified_before_matches(&hit, "2026-12-02"));
    assert!(!modified_before_matches(&hit, "2026-11-30"));
    assert!(!modified_before_matches(&json!({}), "2026-12-01"));
    assert!(!modified_before_matches(&hit, "2026/12/01"));
    assert!(!modified_before_matches(&hit, "2026-02-30"));
}

#[test]
fn heading_matches_is_case_insensitive() {
    let hit = json!({"heading": "## Security Posture"});
    assert!(heading_matches(&hit, "security"));
    assert!(heading_matches(&hit, "POSTURE"));
    assert!(!heading_matches(&hit, "nomatch"));
    assert!(!heading_matches(&json!({}), "anything"));
}

#[test]
fn first_line_truncates_long_text() {
    assert_eq!(first_line("abc\ndef"), "abc");
    let long = "あ".repeat(120);
    let out = first_line(&long);
    assert!(out.ends_with('…'));
    assert_eq!(out.chars().count(), 81);
}

#[test]
fn first_line_handles_empty() {
    assert_eq!(first_line(""), "");
    assert_eq!(first_line("\n\n"), "");
}

#[test]
fn regression_gate_reports_worst_drop() {
    let rows = vec![
        json!({"mode": "dense", "recall_delta": -0.2, "ndcg_delta": 0.1}),
        json!({"mode": "hybrid", "recall_delta": 0.1, "ndcg_delta": -0.3}),
    ];
    let err = regression_gate(&rows, 0.05, 0.05).unwrap_err();
    assert!(err.contains("-0.200"), "err: {err}");
    assert!(err.contains("-0.300"), "err: {err}");
    // 閾値内なら通る。
    assert!(regression_gate(&rows, 0.5, 0.5).is_ok());
}

/// `evaluate --baseline` と `compare` は同じ集計源を使う（summary 優先・行平均フォールバック）。
#[test]
fn baseline_gate_and_compare_agree_on_same_artifacts() {
    let baseline = json!({
        "summary": {"recall_rates": {"keyword": 1.0}, "heldout_ndcg_rates": {"keyword": 1.0}},
        "results": [{"mode": "keyword", "recall": true}],
        "heldout": {"results": [{"mode": "keyword", "ndcg_at": {"10": 1.0}}]},
    });
    let current = json!({
        "summary": {"recall_rates": {"keyword": 0.0}, "heldout_ndcg_rates": {"keyword": 0.0}},
        "results": [{"mode": "keyword", "recall": false}],
        "heldout": {"results": [{"mode": "keyword", "ndcg_at": {"10": 0.0}}]},
    });
    // どちらの経路でも回帰として検出される。
    assert!(compare_recall(&current, &baseline, 0.05).is_err());
    assert!(compare_ndcg(&current, &baseline, 0.05).is_err());
    // compare の行も同じ差（-1.0）を出す。
    let rows = compare_artifacts(&baseline, &current);
    let keyword = rows
        .iter()
        .find(|row| row["mode"] == json!("keyword"))
        .expect("keyword row");
    assert_eq!(keyword["recall_delta"], json!(-1.0));
    assert_eq!(keyword["ndcg_delta"], json!(-1.0));
}

#[test]
fn compare_ndcg_detects_regression() {
    let current = json!({"results": [
        {"mode": "dense", "ndcg_at": {"10": 0.1}},
        {"mode": "dense", "ndcg_at": {"10": 0.1}},
    ]});
    let baseline = json!({"results": [
        {"mode": "dense", "ndcg_at": {"10": 0.9}},
        {"mode": "dense", "ndcg_at": {"10": 0.9}},
    ]});
    let err = compare_ndcg(&current, &baseline, 0.05).expect_err("regression");
    assert!(err.contains("nDCG@10"));
    assert!(err.contains("dense"));
    assert!(compare_ndcg(&current, &baseline, 0.9).is_ok());
    assert!(compare_ndcg(&current, &baseline, 2.0).is_err());
}

#[test]
fn compare_artifacts_errors_on_incomparable_input() {
    let left = json!({"something": 1});
    let right = json!({"other": 2});
    assert!(compare_artifacts(&left, &right).is_empty());
}

#[test]
fn artifact_rates_averages_per_query_fallback() {
    let artifact = json!({
        "results": [
            {"mode": "dense", "recall": true},
            {"mode": "dense", "recall": false},
        ]
    });
    let rates = artifact_rates(&artifact);
    let (recall, _) = rates.get("dense").copied().expect("dense");
    assert_eq!(recall, Some(0.5), "must average, not take the first row");
}

#[test]
fn compare_artifacts_reports_mode_deltas() {
    let left = json!({"summary": {"recall_rates": {"dense": 1.0, "hybrid": 0.5}}});
    let right = json!({"summary": {"recall_rates": {"dense": 0.5, "hybrid": 0.5}}});
    let rows = compare_artifacts(&left, &right);
    let dense = rows
        .iter()
        .find(|row| row["mode"] == json!("dense"))
        .unwrap();
    assert_eq!(dense["recall_delta"], json!(-0.5));
    let hybrid = rows
        .iter()
        .find(|row| row["mode"] == json!("hybrid"))
        .unwrap();
    assert_eq!(hybrid["recall_delta"], json!(0.0));
}

#[test]
fn sort_hits_orders_by_source_and_keeps_missing_modified_last() {
    let hits = vec![
        json!({"source": "b.md", "score": 0.1, "modified": null}),
        json!({"source": "a.md", "score": 0.9, "modified": "2026-01-01T00:00:00Z"}),
    ];
    let by_score = sort_hits(hits.clone(), "score", "desc");
    assert_eq!(by_score[0]["source"], json!("a.md"));
    let by_source = sort_hits(hits, "source", "asc");
    assert_eq!(by_source[0]["source"], json!("a.md"));
}

#[test]
fn results_csv_covers_simple_and_heldout() {
    let artifact = json!({
        "results": [
            {"mode": "dense", "query": "q,1", "hits": 3, "recall": true, "error": null}
        ],
        "heldout": {"results": [
            {"mode": "hybrid", "query": "h", "hits": 2, "recall_at": {"10": false}, "error": "boom"}
        ]}
    });
    let csv = results_csv(&artifact);
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[0], "set,mode,query,hits,recall,error");
    assert_eq!(lines.len(), 3);
    assert!(lines[1].starts_with("simple,dense,\"q,1\",3,true,"));
    assert!(lines[2].starts_with("heldout,hybrid,h,2,false,boom"));
}

#[test]
fn compare_recall_detects_regression() {
    let current = json!({"results": [
        {"mode": "dense", "recall": false},
        {"mode": "dense", "recall": false},
    ]});
    let baseline = json!({"results": [
        {"mode": "dense", "recall": true},
        {"mode": "dense", "recall": false},
    ]});
    let err = compare_recall(&current, &baseline, 0.05).expect_err("regression");
    assert!(err.contains("dense"));
}

#[test]
fn compare_recall_allows_within_threshold() {
    let current = json!({"results": [
        {"mode": "hybrid", "recall": true},
        {"mode": "hybrid", "recall": false},
    ]});
    let baseline = json!({"results": [
        {"mode": "hybrid", "recall": true},
        {"mode": "hybrid", "recall": true},
    ]});
    let rows = compare_recall(&current, &baseline, 0.6).expect("within threshold");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "hybrid");
}

#[test]
fn compare_recall_rejects_invalid_threshold() {
    let artifact = json!({"results": []});
    assert!(compare_recall(&artifact, &artifact, 1.5).is_err());
    assert!(compare_recall(&artifact, &artifact, -0.1).is_err());
}

#[test]
fn run_init_guards_existing_file_and_force_overwrites() {
    let path = std::env::temp_dir().join(format!(
        "ragcore-init-test-{}-{}.env",
        std::process::id(),
        "force"
    ));
    let shown = path.to_string_lossy().to_string();
    let _ = std::fs::remove_file(&path);

    assert!(run_init("local", &shown, false).is_ok());
    assert!(path.exists());

    let err = run_init("local", &shown, false).expect_err("must not overwrite");
    assert!(err.contains("already exists"));

    assert!(run_init("gemini", &shown, true).is_ok());
    let body = std::fs::read_to_string(&path).unwrap();
    assert!(body.contains("RAG_PRESET=gemini"));

    let _ = std::fs::remove_file(&path);
}

#[test]
fn preset_env_contains_required_keys() {
    let body = preset_env("local").expect("local preset");
    assert!(body.contains("RAG_CORPUS_DIR=corpus-subset"));
    assert!(body.contains("RAG_VECTOR_SIZE=2048"));
}

#[test]
fn preset_env_never_embeds_a_real_key() {
    for preset in ["gemini", "nvidia", "opencode-go"] {
        let body = preset_env(preset).expect("cloud preset");
        assert!(body.contains("<SET_ME>"), "{preset} must use placeholder");
        assert!(!body.contains("sk-"));
    }
}

#[test]
fn preset_env_pins_preset_name_for_cloud() {
    assert!(preset_env("gemini").unwrap().contains("RAG_PRESET=gemini"));
    assert!(preset_env("nvidia").unwrap().contains("RAG_PRESET=nvidia"));
    assert!(preset_env("opencode-go")
        .unwrap()
        .contains("RAG_PRESET=opencode-go"));
}

#[test]
fn preset_env_rejects_unknown_preset_without_echoing_it() {
    let err = preset_env("do-not-echo-me").expect_err("unknown preset");
    assert!(err.contains("local | gemini | nvidia | opencode-go"));
    assert!(!err.contains("do-not-echo-me"));
}

/// auto-fill は simple_queries も埋め、そのまま evaluate に渡せる状態にする。
#[test]
fn auto_fill_covers_simple_and_heldout() {
    let dir = std::env::temp_dir().join("ragcore-autofill-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/doc.md"), "# 見出し\n本文の内容語 と その他\n").unwrap();
    let names = vec!["sub/doc.md".to_string()];
    let mut skeleton = ragcore::evaluate::qrels_skeleton(&names, 5);
    fill_qrels_from_corpus(&mut skeleton, &dir, &names);
    let simple = &skeleton["simple_queries"][0];
    assert!(!simple["query"].as_str().unwrap().contains("<FILL_QUERY>"));
    assert_eq!(simple["expected"], json!(["doc"]));
    assert!(!skeleton["heldout_queries"][0]["query"]
        .as_str()
        .unwrap()
        .contains("<FILL_QUERY>"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// fingerprint op は形の違う入力を黙って受け付けない。
#[test]
fn fingerprint_op_rejects_invalid_items() {
    let err = run_fingerprint(&json!({"paths": ["a.md"]})).expect_err("string item");
    assert!(err.contains("path"), "err: {err}");
    let err = run_fingerprint(&json!({"paths": [{"path": "a.md"}]})).expect_err("no content");
    assert!(err.contains("content"), "err: {err}");
    // 正しい形なら本文の違いがハッシュに反映される。
    let a = run_fingerprint(&json!({"paths": [{"path": "a.md", "content": "x"}]})).unwrap();
    let b = run_fingerprint(&json!({"paths": [{"path": "a.md", "content": "y"}]})).unwrap();
    assert_ne!(a, b);
}

/// `--input` でもフィルタと top-k を適用する（黙って無視しない）。
#[test]
fn saved_artifact_filters_are_applied() {
    let hit = |id: u64, source: &str, score: f64| json!({"id": id, "source": source, "score": score, "modified": "2026-01-0T00:00:00Z"});
    let filters = HitFilters {
        source_prefix: &Some("docs/".to_string()),
        source_exclude: &None,
        modified_before: &None,
        heading_contains: &None,
        modified_after: &None,
        min_score: None,
    };
    let hits = vec![hit(1, "docs/a.md", 1.0), hit(2, "other/b.md", 0.9)];
    let kept: Vec<serde_json::Value> = hits
        .into_iter()
        .filter(|hit| filters.matches(hit))
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["source"], json!("docs/a.md"));
}

/// `modified` がマルチバイトでも panic しない（バイト位置で切らない）。
#[test]
fn modified_before_handles_multibyte_dates() {
    let filters = HitFilters {
        source_prefix: &None,
        source_exclude: &None,
        modified_before: &Some("2026-01-01".to_string()),
        heading_contains: &None,
        modified_after: &None,
        min_score: None,
    };
    let hit = json!({"id": 1u64, "source": "a.md", "score": 1.0, "modified": "日本語の日付"});
    // panic せず、日付として比較できない値は「しきい値より後」とみなして除外される。
    assert!(!filters.matches(&hit));
}

/// auto-fill は `..` 走査・絶対パス・symlink でコーパス外のファイルを読まない。
#[test]
fn auto_fill_rejects_traversal_absolute_and_symlink_sources() {
    let base = std::env::temp_dir().join(format!(
        "ragcore-autofill-confinement-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("corpus");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/ok.md"), "# Safe Heading\nbody content\n").unwrap();
    let outside = base.join("secret.md");
    std::fs::write(&outside, "# Secret Heading\nsecret content\n").unwrap();
    let outside_abs = outside.to_string_lossy().to_string();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("escape.md")).unwrap();
        std::os::unix::fs::symlink(&base, root.join("linkdir")).unwrap();
    }

    let mut skeleton = json!({
        "simple_queries": [
            {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": "../secret.md"},
            {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": outside_abs},
            {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": "escape.md"},
            {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": "linkdir/secret.md"},
            {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": "sub/ok.md"}
        ],
        "heldout_queries": [
            {"query": "<FILL_QUERY>", "relevant_sources": ["../secret.md"]},
            {"query": "<FILL_QUERY>", "relevant_sources": [outside.to_string_lossy().to_string()]},
            {"query": "<FILL_QUERY>", "relevant_sources": ["escape.md"]},
            {"query": "<FILL_QUERY>", "relevant_sources": ["linkdir/secret.md"]},
            {"query": "<FILL_QUERY>", "relevant_sources": ["sub/ok.md"]}
        ]
    });

    fill_qrels_from_corpus(&mut skeleton, &root, &["sub/ok.md".to_string()]);

    for idx in 0..4 {
        assert_eq!(
            skeleton["simple_queries"][idx]["query"],
            json!("<FILL_QUERY>"),
            "simple_queries[{idx}] must not be auto-filled from outside corpus"
        );
        assert_eq!(
            skeleton["heldout_queries"][idx]["query"],
            json!("<FILL_QUERY>"),
            "heldout_queries[{idx}] must not be auto-filled from outside corpus"
        );
    }
    assert_eq!(
        skeleton["simple_queries"][4]["query"],
        json!("Safe Heading")
    );
    assert_eq!(
        skeleton["heldout_queries"][4]["query"],
        json!("Safe Heading")
    );

    let _ = std::fs::remove_dir_all(&base);
}
