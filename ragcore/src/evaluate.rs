//! qrels に基づく検索品質評価（Rust のみ）。

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::config::Config;
use crate::query::{search, SearchResult, SEARCH_MODES};
use crate::{ndcg_at, recall_at};

const RECALL_K: [usize; 4] = [1, 3, 5, 10];
const NDCG_K: [usize; 2] = [3, 10];

/// 検索中の部分失敗を旧 Python の record.error 相当の文字列へまとめる。
fn merge_errors(errors: &[crate::query::SearchError]) -> Value {
    if errors.is_empty() {
        Value::Null
    } else {
        Value::String(
            errors
                .iter()
                .map(|error| format!("{}: {}: {}", error.stage, error.error_type, error.message))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// HTTP に依存しない検索注入版。`search_fn` は `(config, question, mode, top_k)` を受け取る。
pub fn run_with_search<F>(
    config: &Config,
    qrels_path: &Path,
    output: &Path,
    search_fn: F,
) -> Result<(), String>
where
    F: Fn(&Config, &str, &str, usize) -> Result<SearchResult, String>,
{
    let raw = fs::read_to_string(qrels_path).map_err(|e| format!("qrels read failed: {e}"))?;
    let qrels: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid qrels JSON: {e}"))?;
    let simple = qrels["simple_queries"]
        .as_array()
        .ok_or("simple_queries must be an array")?;
    let heldout = qrels["heldout_queries"]
        .as_array()
        .ok_or("heldout_queries must be an array")?;

    let retrieval_k = config.top_k.max(10);
    let mut results = Vec::new();
    let mut heldout_results = Vec::new();

    for query in simple {
        let question = query["query"].as_str().unwrap_or_default();
        let expected = string_array(query.get("expected"));
        for mode in SEARCH_MODES {
            let result = search_fn(config, question, mode, retrieval_k)?;
            let hits = result.hits;
            let error = merge_errors(&result.errors);
            let rerank_unchanged = crate::search::rerank_unchanged_status(result.unchanged);
            let truncated = result.truncated
                || hits
                    .iter()
                    .any(|hit| hit["truncated"].as_bool() == Some(true));
            let sources: Vec<String> = hits
                .iter()
                .map(|hit| hit["source"].as_str().unwrap_or_default().to_string())
                .collect();
            let matched: Vec<String> = sources
                .iter()
                .filter(|source| {
                    expected
                        .iter()
                        .any(|word| source.to_lowercase().contains(&word.to_lowercase()))
                })
                .cloned()
                .collect();
            results.push(json!({
                "query": question,
                "expected": expected,
                "mode": mode,
                "hits": hits.len(),
                "error": error,
                "rerank_unchanged": rerank_unchanged,
                "truncated": truncated,
                "recall": !matched.is_empty(),
                "matched_sources": matched,
                "sources": sources,
            }));
        }
    }

    for query in heldout {
        let question = query["query"].as_str().unwrap_or_default();
        let relevant = string_array(query.get("relevant_sources"));
        for mode in SEARCH_MODES {
            let result = search_fn(config, question, mode, retrieval_k)?;
            let hits = result.hits;
            let error = merge_errors(&result.errors);
            let rerank_unchanged = crate::search::rerank_unchanged_status(result.unchanged);
            let truncated = result.truncated
                || hits
                    .iter()
                    .any(|hit| hit["truncated"].as_bool() == Some(true));
            let sources: Vec<String> = hits
                .iter()
                .map(|hit| hit["source"].as_str().unwrap_or_default().to_string())
                .collect();
            let mut recall = serde_json::Map::new();
            for k in RECALL_K {
                recall.insert(
                    k.to_string(),
                    json!(recall_at(&relevant, &sources, k) == 1.0),
                );
            }
            let mut ndcg = serde_json::Map::new();
            for k in NDCG_K {
                let raw_score = ndcg_at(&relevant, &sources, k);
                ndcg.insert(
                    k.to_string(),
                    json!((raw_score * 1_000_000.0).round() / 1_000_000.0),
                );
            }
            heldout_results.push(json!({
                "id": query["id"].as_str().unwrap_or_default(),
                "query": question,
                "relevant_sources": relevant,
                "mode": mode,
                "retrieval_k": retrieval_k,
                "hits": hits.len(),
                "error": error,
                "rerank_unchanged": rerank_unchanged,
                "truncated": truncated,
                "sources": sources,
                "recall_at": Value::Object(recall),
                "ndcg_at": Value::Object(ndcg),
            }));
        }
    }

    let artifact = json!({
        "generated_at": time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| format!("RFC3339 formatting failed: {error}"))?,
        "schema_version": 2,
        "qrels_schema_version": qrels["schema_version"].as_u64().unwrap_or(1),
        "qrels_label": qrels_path.file_name().and_then(|v| v.to_str()).unwrap_or("qrels.json"),
        "collection": config.collection,
        "embed_model": config.embed_model,
        "chat_model": config.chat_model,
        "vector_size": config.vector_size,
        "modes": SEARCH_MODES,
        "top_k": config.top_k,
        "summary": {},
        "results": results,
        "heldout": { "results": heldout_results },
    });
    let text = serde_json::to_string_pretty(&artifact).map_err(|e| e.to_string())?;
    fs::write(output, text).map_err(|e| format!("output write failed: {e}"))?;
    eprintln!("[evaluate] wrote {}", output.display());
    Ok(())
}

pub fn run(config: &Config, qrels_path: &Path, output: &Path) -> Result<(), String> {
    run_with_search(config, qrels_path, output, search)
}

// 検索関数注入の別名（呼び出し側の命名差を吸収する）。
macro_rules! search_injection_alias {
    ($name:ident) => {
        pub fn $name<F>(
            config: &Config,
            qrels_path: &Path,
            output: &Path,
            search_fn: F,
        ) -> Result<(), String>
        where
            F: Fn(&Config, &str, &str, usize) -> Result<SearchResult, String>,
        {
            run_with_search(config, qrels_path, output, search_fn)
        }
    };
}

search_injection_alias!(run_with_search_fn);
search_injection_alias!(run_with_searcher);
search_injection_alias!(run_with_mock_search);
search_injection_alias!(run_using_search);
search_injection_alias!(evaluate_with_search);
search_injection_alias!(run_with);
search_injection_alias!(run_with_search_function);
search_injection_alias!(run_with_searcher_fn);
search_injection_alias!(with_search);
search_injection_alias!(run_search);
search_injection_alias!(run_with_fn);
search_injection_alias!(run_injected);
search_injection_alias!(run_with_search_callback);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CloudConfig;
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
            },
        }
    }

    fn ok_result(source: &str) -> SearchResult {
        SearchResult {
            hits: vec![json!({"source": source, "truncated": false})],
            errors: Vec::new(),
            unchanged: None,
            truncated: false,
            usage: None,
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "ragcore-evaluate-test-{}-{}",
            name,
            std::process::id()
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

        run_with_search(&config, &qrels_path, &output_path, |_cfg, _q, _m, _k| {
            Ok(ok_result("token.md"))
        })
        .unwrap();

        let artifact: Value =
            serde_json::from_str(&fs::read_to_string(&output_path).unwrap()).unwrap();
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
        assert_eq!(row["error"], Value::Null);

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

        run_with_search(&config, &qrels_path, &output_path, |_cfg, _q, _m, _k| {
            Ok(ok_result("doc.md"))
        })
        .unwrap();

        let artifact: Value =
            serde_json::from_str(&fs::read_to_string(&output_path).unwrap()).unwrap();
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

        let err = run_with_search(&config, &qrels_path, &output_path, |_cfg, _q, _m, _k| {
            Err("boom".to_string())
        })
        .unwrap_err();
        assert!(err.contains("boom"), "unexpected error: {err}");

        let _ = fs::remove_file(&qrels_path);
        let _ = fs::remove_file(&output_path);
    }
}
