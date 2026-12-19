//! qrels に基づく検索品質評価（Rust のみ）。

use std::path::Path;

use serde_json::{json, Value};

use crate::config::Config;
use crate::query::{search, SearchResult, SEARCH_MODES};

const RECALL_K: [usize; 4] = [1, 3, 5, 10];
const NDCG_K: [usize; 2] = [3, 10];

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// スコア分布（min / max / mean / stdev、6 桁丸め）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Distribution {
    /// 最小値。
    pub min: f64,
    /// 最大値。
    pub max: f64,
    /// 平均値。
    pub mean: f64,
    /// 標準偏差（母集団）。
    pub stdev: f64,
}

/// レイテンシ統計（`count` はサンプル数、統計値は 6 桁丸め）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LatencyStats {
    /// サンプル数。
    pub count: usize,
    /// 平均秒数。
    pub avg: f64,
    /// 中央値秒数。
    pub median: f64,
    /// 最小秒数。
    pub min: f64,
    /// 最大秒数。
    pub max: f64,
    /// 標準偏差秒数。
    pub stdev: f64,
}

/// コーパスの fingerprint（ファイル数と本文連結の SHA-256 hex）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorpusFingerprint {
    /// 対象ファイル数。
    pub count: usize,
    /// 本文連結の SHA-256 hex。
    pub sha256: String,
}

/// Python の `round(x, 6)` 相当の丸め。
///
/// `value * 1_000_000.0` が overflow する巨大値では丸め自体が意味を持たない
/// ため、そのまま返す（非有限値は呼び出し側で拒否する）。
fn round6(value: f64) -> f64 {
    if !value.is_finite() || value.abs() > f64::MAX / 1_000_000.0 {
        return value;
    }
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// 入力スライスに非有限値（NaN / ±Infinity）があれば `Err` を返す。
fn reject_non_finite(values: &[f64], label: &str) -> Result<(), String> {
    if let Some(index) = values.iter().position(|value| !value.is_finite()) {
        return Err(format!("{label}[{index}] must be finite"));
    }
    Ok(())
}

/// 統計値の Scaled 計算用の幅度。直接計算が安全な範囲かを判定する。
/// `1e150 * 1e150 == 1e300` なので二乗和が overflow しない。
const DIRECT_STAT_LIMIT: f64 = 1e150;

/// 統計計算のスケールを返す（全値が 0 の場合は 0）。
fn stat_scale(values: &[f64]) -> f64 {
    values
        .iter()
        .fold(0.0_f64, |acc, value| acc.max(value.abs()))
}

/// コサイン類似度。次元不一致・非有限値・結果の非有限は `Err`、
/// いずれかのノルムが 0 なら 0.0。
///
/// 各ベクトルを最大絶対値で正規化してから計算するため、巨大有限値でも
/// 二乗和が overflow しない。
pub fn cosine(a: &[f64], b: &[f64]) -> Result<f64, String> {
    if a.len() != b.len() {
        return Err(format!("dimension mismatch: {} vs {}", a.len(), b.len()));
    }
    reject_non_finite(a, "a")?;
    reject_non_finite(b, "b")?;

    let scale_a = stat_scale(a);
    let scale_b = stat_scale(b);
    if scale_a == 0.0 || scale_b == 0.0 {
        return Ok(0.0);
    }

    let mut dot = 0.0;
    let mut norm_a_sq = 0.0;
    let mut norm_b_sq = 0.0;
    for (x, y) in a.iter().zip(b.iter()) {
        let xn = x / scale_a;
        let yn = y / scale_b;
        dot += xn * yn;
        norm_a_sq += xn * xn;
        norm_b_sq += yn * yn;
    }
    let denominator = norm_a_sq.sqrt() * norm_b_sq.sqrt();
    if denominator == 0.0 {
        return Ok(0.0);
    }
    let result = dot / denominator;
    if !result.is_finite() {
        return Err("cosine result must be finite".to_string());
    }
    Ok(result)
}

/// min / max / mean / 母集団標準偏差（ddof=0）。空入力・非有限値・
/// 結果の非有限は `Err`。巨大有限値ではスケールを切り出して計算する。
pub fn distribution(scores: &[f64]) -> Result<Distribution, String> {
    if scores.is_empty() {
        return Err("scores must not be empty".to_string());
    }
    reject_non_finite(scores, "scores")?;
    let scale = stat_scale(scores);
    let (min, max, mean, stdev) = if scale == 0.0 {
        (0.0, 0.0, 0.0, 0.0)
    } else if scale <= DIRECT_STAT_LIMIT {
        let min = scores.iter().copied().fold(f64::INFINITY, f64::min);
        let max = scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let mean = scores.iter().sum::<f64>() / scores.len() as f64;
        let variance =
            scores.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / scores.len() as f64;
        (min, max, mean, variance.sqrt())
    } else {
        let n = scores.len() as f64;
        let scaled: Vec<f64> = scores.iter().map(|x| x / scale).collect();
        let min = scaled.iter().copied().fold(f64::INFINITY, f64::min) * scale;
        let max = scaled.iter().copied().fold(f64::NEG_INFINITY, f64::max) * scale;
        let mean = scaled.iter().sum::<f64>() / n * scale;
        let variance = scaled
            .iter()
            .map(|x| {
                let diff = x - mean / scale;
                diff * diff / n
            })
            .sum::<f64>();
        (min, max, mean, variance.sqrt() * scale)
    };
    for value in [min, max, mean, stdev] {
        if !value.is_finite() {
            return Err("distribution result must be finite".to_string());
        }
    }
    Ok(Distribution {
        min: round6(min),
        max: round6(max),
        mean: round6(mean),
        stdev: round6(stdev),
    })
}

/// 照合用に `\\` → `/`、前後空白除去、小文字化を行う。
fn normalize(value: &str) -> String {
    value.replace('\\', "/").trim().to_lowercase()
}

/// Python `evaluate._source_matches` 相当の照合。
/// 完全一致と相対パス suffix のみを許容する。
/// basename だけの一致は別ディレクトリの同名ファイルを誤照合するため行わない。
fn source_matches(source: &str, expected: &str) -> bool {
    let normalized = normalize(source);
    let target = normalize(expected);
    if normalized.is_empty() || target.is_empty() {
        return false;
    }
    if normalized == target {
        return true;
    }
    // 単一 basename を suffix として扱うと `other/doc.md` が `doc.md` に
    // 一致してしまうため、ディレクトリ区切りを含む expected だけを許容する。
    if !target.contains('/') {
        return false;
    }
    let suffix = format!("/{}", target.trim_start_matches('/'));
    normalized.ends_with(&suffix)
}

/// query-level hit@k。先頭 `k` 件に正解が 1 件でもあれば 1.0、否则 0.0。
pub fn recall_at(relevant: &[String], retrieved: &[String], k: usize) -> f64 {
    let head = &retrieved[..retrieved.len().min(k)];
    let hit = head.iter().any(|source| {
        relevant
            .iter()
            .any(|expected| source_matches(source, expected))
    });
    if hit {
        1.0
    } else {
        0.0
    }
}

/// nDCG@k。gain=1 / discount=log2(rank+1)、同一正解は最初の 1 回だけ計上。
/// 丸めは行わない（呼び出し側で行う）。
pub fn ndcg_at(relevant: &[String], retrieved: &[String], k: usize) -> f64 {
    let head = &retrieved[..retrieved.len().min(k)];
    let mut dcg = 0.0;
    let mut credited: Vec<String> = Vec::new();
    for (index, source) in head.iter().enumerate() {
        let rank = index + 1;
        for expected in relevant {
            let key = normalize(expected);
            if key.is_empty() || credited.contains(&key) {
                continue;
            }
            if source_matches(source, expected) {
                credited.push(key);
                dcg += 1.0 / (rank as f64 + 1.0).log2();
                break;
            }
        }
    }

    // 重複した relevant をそのまま数えると IDCG が過大になり nDCG が 1.0 に届かない。
    // source_matches と同じ正規化キー（パス区切り・前後空白・小文字化）でユニーク化し、空要素は除外する。
    let mut unique: Vec<String> = relevant
        .iter()
        .map(|value| normalize(value))
        .filter(|key| !key.is_empty())
        .collect();
    unique.sort();
    unique.dedup();
    let ideal = unique.len().min(k);
    if ideal == 0 {
        return 0.0;
    }
    let idcg: f64 = (1..=ideal)
        .map(|rank| 1.0 / (rank as f64 + 1.0).log2())
        .sum();
    if idcg > 0.0 {
        dcg / idcg
    } else {
        0.0
    }
}

/// レイテンシ統計。空入力・非有限値・結果の非有限は `Err`。
/// median は偶数件で中央 2 件の平均。巨大有限値ではスケールを切り出して計算する。
pub fn latency_stats(samples: &[f64]) -> Result<LatencyStats, String> {
    if samples.is_empty() {
        return Err("samples must not be empty".to_string());
    }
    reject_non_finite(samples, "samples")?;
    let count = samples.len();
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let scale = stat_scale(samples);
    let (avg, median, min, max, stdev) = if scale == 0.0 {
        (0.0, 0.0, 0.0, 0.0, 0.0)
    } else if scale <= DIRECT_STAT_LIMIT {
        let avg = samples.iter().sum::<f64>() / count as f64;
        let median = if count % 2 == 1 {
            sorted[count / 2]
        } else {
            (sorted[count / 2 - 1] + sorted[count / 2]) / 2.0
        };
        let variance = samples.iter().map(|x| (x - avg) * (x - avg)).sum::<f64>() / count as f64;
        (avg, median, sorted[0], sorted[count - 1], variance.sqrt())
    } else {
        let n = count as f64;
        let scaled: Vec<f64> = sorted.iter().map(|x| x / scale).collect();
        let mean_scaled = scaled.iter().sum::<f64>() / n;
        let avg = mean_scaled * scale;
        let median_scaled = if count % 2 == 1 {
            scaled[count / 2]
        } else {
            (scaled[count / 2 - 1] + scaled[count / 2]) / 2.0
        };
        let variance = scaled
            .iter()
            .map(|x| {
                let diff = x - mean_scaled;
                diff * diff / n
            })
            .sum::<f64>();
        (
            avg,
            median_scaled * scale,
            scaled[0] * scale,
            scaled[count - 1] * scale,
            variance.sqrt() * scale,
        )
    };
    for value in [avg, median, min, max, stdev] {
        if !value.is_finite() {
            return Err("latency_stats result must be finite".to_string());
        }
    }
    Ok(LatencyStats {
        count,
        avg: round6(avg),
        median: round6(median),
        min: round6(min),
        max: round6(max),
        stdev: round6(stdev),
    })
}

/// バイト列を小文字 hex に変換する（外部 crate なし）。
fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// パス文字列でソートし、各エントリの path 長・path・本文長・本文を順に
/// hasher に更新した SHA-256 hex と件数を返す。
pub fn corpus_fingerprint(paths: &[(String, Vec<u8>)]) -> CorpusFingerprint {
    let mut ordered: Vec<&(String, Vec<u8>)> = paths.iter().collect();
    ordered.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut hasher = Sha256::new();
    let mut count = 0;
    for (path, body) in ordered {
        hasher.update((path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update((body.len() as u64).to_le_bytes());
        hasher.update(body.as_slice());
        count += 1;
    }
    let digest = hasher.finalize();
    CorpusFingerprint {
        count,
        sha256: hex_encode(digest.as_slice()),
    }
}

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

/// 配列要素がすべて文字列であることを検証する（値はエラーに出さない）。
fn strict_string_array(value: Option<&Value>, field: &str) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let array = value
        .as_array()
        .ok_or_else(|| format!("{field} must be an array"))?;
    array
        .iter()
        .enumerate()
        .map(|(index, item)| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{field}[{index}] must be a string"))
        })
        .collect()
}

/// gen-qrels のプレースホルダが残っていないか確認する（残っていると意味のない指標になる）。
fn reject_placeholder(value: &str, field: &str) -> Result<(), String> {
    if value.contains("<FILL_") {
        return Err(format!(
            "{field} still contains a placeholder ({value}); fill the qrels before evaluating (or run gen-qrels --auto-fill and review it)"
        ));
    }
    Ok(())
}

/// 検索前に qrels の必須型・非空条件・heldout ID の一意性を検証する。
fn validate_qrels(simple: &[Value], heldout: &[Value]) -> Result<(), String> {
    if simple.is_empty() && heldout.is_empty() {
        // 空の qrels は「全モード 0 点」という無意味な評価結果を生むため拒否する。
        return Err(
            "qrels has no queries: simple_queries and heldout_queries are both empty".to_string(),
        );
    }
    for (index, query) in simple.iter().enumerate() {
        let field = format!("simple_queries[{index}]");
        let question = query["query"]
            .as_str()
            .ok_or_else(|| format!("{field}.query is required"))?;
        if question.trim().is_empty() {
            return Err(format!("{field}.query is required"));
        }
        reject_placeholder(question, &format!("{field}.query"))?;
        for term in strict_string_array(query.get("expected"), &format!("{field}.expected"))? {
            if term.trim().is_empty() {
                return Err(format!("{field}.expected must not contain empty terms"));
            }
            reject_placeholder(&term, &format!("{field}.expected"))?;
        }
    }
    let mut ids = std::collections::HashSet::new();
    for (index, query) in heldout.iter().enumerate() {
        let field = format!("heldout_queries[{index}]");
        let question = query["query"]
            .as_str()
            .ok_or_else(|| format!("{field}.query is required"))?;
        if question.trim().is_empty() {
            return Err(format!("{field}.query is required"));
        }
        reject_placeholder(question, &format!("{field}.query"))?;
        for source in strict_string_array(
            query.get("relevant_sources"),
            &format!("{field}.relevant_sources"),
        )? {
            if source.trim().is_empty() {
                return Err(format!("{field}.relevant_sources must not be empty"));
            }
            reject_placeholder(&source, &format!("{field}.relevant_sources"))?;
        }
        let id = query["id"].as_str().unwrap_or(question);
        if !ids.insert(id) {
            return Err(format!("{field}.id is duplicated"));
        }
        strict_string_array(query.get("expected"), &format!("{field}.expected"))?;
    }
    Ok(())
}

/// 実効モデル名（cloud opt-in 時は cloud のモデル）。
fn effective_models(config: &Config) -> (String, String) {
    let embed = if config.cloud.enabled {
        config.cloud.embed_model.clone()
    } else {
        config.embed_model.clone()
    };
    let chat = if config.cloud.chat_enabled {
        config.cloud.model.clone()
    } else {
        config.chat_model.clone()
    };
    (embed, chat)
}

/// 同一ディレクトリの一時ファイルへ書き、flush + rename で原子的に置換する。
fn write_atomic(output: &Path, text: &str) -> Result<(), String> {
    crate::fsutil::write_file_atomic(output, text)
}

fn ensure_output_dir(output: &Path) -> Result<(), String> {
    crate::fsutil::ensure_output_dir(output)
}

/// `RAG_EVAL_REPEAT` を evaluate.rs 内で読み、1..=100 にクランプする。
pub fn eval_repeat() -> Result<usize, String> {
    // 数値系 env の共通規則に合わせる: 空文字は未設定、解釈できない値はエラー
    // （黙って既定へ落とすと打ち間違いに気付けない）。範囲外は 1〜100 にクランプ。
    match std::env::var("RAG_EVAL_REPEAT") {
        Ok(value) if value.trim().is_empty() => Ok(1),
        Ok(value) => value
            .trim()
            .parse::<usize>()
            .map(|repeat| repeat.clamp(1, 100))
            .map_err(|_| "RAG_EVAL_REPEAT must be a positive integer (1-100)".to_string()),
        Err(_) => Ok(1),
    }
}

/// HTTP に依存しない検索注入版。`search_fn` は `(config, question, mode, top_k)` を受け取る。
pub fn run_with_search<F>(
    config: &Config,
    qrels_path: &Path,
    output: &Path,
    repeat_override: Option<usize>,
    search_fn: F,
) -> Result<(), String>
where
    F: Fn(&Config, &str, &str, usize) -> Result<SearchResult, String>,
{
    ensure_output_dir(output)?;
    run_with_search_inner(config, qrels_path, output, repeat_override, None, search_fn)
}

/// モードを限定できる本体。`modes` が `None` なら `SEARCH_MODES` 全部。
pub fn run_with_search_inner<F>(
    config: &Config,
    qrels_path: &Path,
    output: &Path,
    repeat_override: Option<usize>,
    modes: Option<&[String]>,
    search_fn: F,
) -> Result<(), String>
where
    F: Fn(&Config, &str, &str, usize) -> Result<SearchResult, String>,
{
    let raw = crate::fsutil::read_to_string_limited(qrels_path, MAX_QRELS_BYTES)
        .map_err(|e| format!("qrels read failed: {e}"))?;
    let repeat = match repeat_override {
        Some(repeat) => repeat.clamp(1, 100),
        None => eval_repeat()?,
    };
    // 埋め込みが使えない環境では dense を外して keyword だけ評価したい。指定があればそれに従う。
    let selected: Vec<&str> = match modes {
        Some(list) if !list.is_empty() => list
            .iter()
            .filter(|mode| SEARCH_MODES.contains(&mode.as_str()))
            .map(String::as_str)
            .collect(),
        _ => SEARCH_MODES.to_vec(),
    };
    if selected.is_empty() {
        return Err("no search mode selected; use dense | keyword | hybrid | hybrid-rerank".into());
    }
    let selected_modes = &selected;
    let qrels: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid qrels JSON: {e}"))?;
    let simple = qrels["simple_queries"]
        .as_array()
        .ok_or("simple_queries must be an array")?;
    let heldout = qrels["heldout_queries"]
        .as_array()
        .ok_or("heldout_queries must be an array")?;
    validate_qrels(simple, heldout)?;
    let (embed_model, chat_model) = effective_models(config);

    let retrieval_k = config.top_k.max(10);
    let mut results = Vec::new();
    let mut all_latencies: Vec<f64> = Vec::new();
    let mut usage_total: Option<Value> = None;
    let mut heldout_results = Vec::new();

    for query in simple {
        let question = query["query"].as_str().unwrap_or_default();
        let expected = string_array(query.get("expected"));
        for mode in selected_modes {
            let mut latencies: Vec<f64> = Vec::with_capacity(repeat);
            let mut result = None;
            for _ in 0..repeat {
                let started = std::time::Instant::now();
                let value = search_fn(config, question, mode, retrieval_k)?;
                latencies.push(started.elapsed().as_secs_f64());
                // 反復ごとの消費を集計する（最後の 1 回だけでは過小報告になる）。
                accumulate_usage(&mut usage_total, &value.usage);
                result = Some(value);
            }
            let result = result.expect("repeat is clamped to at least 1");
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
            // simple_queries の expected は検索語（qrels.json の Semantics）なので
            // 部分一致を維持する。heldout のファイル名照合（source_matches）とは別契約。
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
                "usage": result.usage.clone(),
                "latency_stats": latency_stats(&latencies).unwrap_or(LatencyStats {
                    count: latencies.len(),
                    avg: 0.0,
                    median: 0.0,
                    min: 0.0,
                    max: 0.0,
                    stdev: 0.0,
                }),
            }));
            all_latencies.extend(latencies.iter().copied());
        }
    }

    for query in heldout {
        let question = query["query"].as_str().unwrap_or_default();
        let relevant = string_array(query.get("relevant_sources"));
        for mode in selected_modes {
            let mut latencies: Vec<f64> = Vec::with_capacity(repeat);
            let mut result = None;
            for _ in 0..repeat {
                let started = std::time::Instant::now();
                let value = search_fn(config, question, mode, retrieval_k)?;
                latencies.push(started.elapsed().as_secs_f64());
                // 反復ごとの消費を集計する（最後の 1 回だけでは過小報告になる）。
                accumulate_usage(&mut usage_total, &value.usage);
                result = Some(value);
            }
            let result = result.expect("repeat is clamped to at least 1");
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
                "usage": result.usage.clone(),
                "latency_stats": latency_stats(&latencies).unwrap_or(LatencyStats {
                    count: latencies.len(),
                    avg: 0.0,
                    median: 0.0,
                    min: 0.0,
                    max: 0.0,
                    stdev: 0.0,
                }),
            }));
            all_latencies.extend(latencies.iter().copied());
        }
    }

    let mut artifact = json!({
        "generated_at": time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| format!("RFC3339 formatting failed: {error}"))?,
        "schema_version": 2,
        "qrels_schema_version": qrels["schema_version"].as_u64().unwrap_or(1),
        "qrels_label": qrels_path.file_name().and_then(|v| v.to_str()).unwrap_or("qrels.json"),
        "collection": config.collection,
        "tool_version": env!("CARGO_PKG_VERSION"),
        "embed_model": embed_model,
        "chat_model": chat_model,
        "vector_size": config.vector_size,
        "chunk_size": config.chunk_size,
        "chunk_overlap": config.chunk_overlap,
        "rerank_max_docs": config.rerank_max_docs,
        "rerank_prompt_style": config.rerank_prompt_style,
        // 実際に評価したモードだけを書く（--mode で絞ったときに全モードと誤認させない）。
        "modes": selected_modes,
        "top_k": config.top_k,
        "repeat": repeat,
        "latency_stats": if all_latencies.is_empty() {
            json!(null)
        } else {
            json!(latency_stats(&all_latencies).unwrap_or(LatencyStats {
                count: all_latencies.len(),
                avg: 0.0,
                median: 0.0,
                min: 0.0,
                max: 0.0,
                stdev: 0.0,
            }))
        },
        "summary": {
            "usage": usage_total,
            "recall_rates": recall_rates_by_mode(&results),
            "heldout_recall_rates": heldout_rates(&heldout_results, "recall_at", 10),
            "heldout_ndcg_rates": heldout_rates(&heldout_results, "ndcg_at", 10),
            "latency_stats": if all_latencies.is_empty() {
                json!(null)
            } else {
                json!(latency_stats(&all_latencies).unwrap_or(LatencyStats {
                    count: all_latencies.len(),
                    avg: 0.0,
                    median: 0.0,
                    min: 0.0,
                    max: 0.0,
                    stdev: 0.0,
                }))
            },
        },
        "results": results,
        "heldout": { "results": heldout_results },
    });
    // 走査の打ち切りは指標の妥当性に直結するので、集計して目立たせる。
    let truncated_queries = artifact["results"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| row["truncated"].as_bool() == Some(true))
                .count()
        })
        .unwrap_or(0)
        + artifact["heldout"]["results"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter(|row| row["truncated"].as_bool() == Some(true))
                    .count()
            })
            .unwrap_or(0);
    // 一部経路だけ失敗した行（dense が落ちて keyword だけで採点した等）も集計する。
    // 平均指標だけ見ると「満点」に見えるため、件数を artifact と stderr の両方に出す。
    let degraded_queries = artifact["results"]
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
    if let Some(object) = artifact.as_object_mut() {
        object.insert("truncated_queries".to_string(), json!(truncated_queries));
        object.insert("degraded_queries".to_string(), json!(degraded_queries));
    }
    if degraded_queries > 0 {
        eprintln!(
            "[warn] {degraded_queries} 件の行で検索経路の一部が失敗しました（その行の指標は残った経路だけで計算されています）"
        );
    }
    let text = serde_json::to_string_pretty(&artifact).map_err(|e| e.to_string())?;
    write_atomic(output, &text)?;
    eprintln!("[evaluate] wrote {}", output.display());
    if truncated_queries > 0 {
        eprintln!(
            "[warn] {truncated_queries} 件のクエリで走査が打ち切られました（指標は不完全な候補集合に基づきます）。\
RAG_QDRANT_MAX_SCROLL_PAGES を上げるか、コレクションを分割してから再評価してください"
        );
    }
    // expected が空だと recall は必ず 0 になる。指標として意味が無いので知らせる。
    let empty_expected = artifact["results"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| {
                    row["expected"]
                        .as_array()
                        .is_none_or(|values| values.is_empty())
                })
                .count()
        })
        .unwrap_or(0);
    if empty_expected > 0 {
        eprintln!(
            "[warn] {empty_expected} 件の行で expected が空です（recall は必ず 0 になります）。\
qrels の expected を埋めてから再評価してください"
        );
    }
    // heldout は relevant_sources だけが採点入力なので、空だと nDCG が必ず 0 になる。
    let empty_relevant = artifact["heldout"]["results"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|row| {
                    row["relevant_sources"]
                        .as_array()
                        .is_none_or(|values| values.is_empty())
                })
                .count()
        })
        .unwrap_or(0);
    if empty_relevant > 0 {
        eprintln!(
            "[warn] {empty_relevant} 件の heldout 行で relevant_sources が空です（nDCG は必ず 0 になります）。\
qrels の relevant_sources を埋めてから再評価してください"
        );
    }
    Ok(())
}

/// `results` 行からモード別の recall 率（`recall` が true の割合）を集計する。
/// heldout 行からモード別の平均値を計算する。
///
/// `field` は `recall_at`（bool）か `ndcg_at`（数値）。`k` のキーが無い行は無視する。
pub fn heldout_rates(
    rows: &[Value],
    field: &str,
    k: usize,
) -> std::collections::BTreeMap<String, f64> {
    let key = k.to_string();
    let mut sums: std::collections::BTreeMap<String, (f64, usize)> =
        std::collections::BTreeMap::new();
    for row in rows {
        let Some(mode) = row["mode"].as_str() else {
            continue;
        };
        let cell = &row[field][&key];
        let value = match field {
            "recall_at" => cell.as_bool().map(|flag| if flag { 1.0 } else { 0.0 }),
            _ => cell.as_f64(),
        };
        let Some(value) = value else {
            continue;
        };
        let entry = sums.entry(mode.to_string()).or_insert((0.0, 0));
        entry.0 += value;
        entry.1 += 1;
    }
    sums.into_iter()
        .map(|(mode, (sum, count))| {
            let mean = if count == 0 { 0.0 } else { sum / count as f64 };
            (mode, mean)
        })
        .collect()
}

/// usage を加算する。数値キーは合算し、`billing_source` は最後に観測した既知値を残す。
/// 未知キー・非有限値は捨てる（`CloudClient` の `safe()` と同じ方針）。
fn accumulate_usage(total: &mut Option<Value>, incoming: &Option<Value>) {
    let Some(Value::Object(from)) = incoming else {
        return;
    };
    let mut adopted = false;
    let mut merged = serde_json::Map::new();
    if let Some(Value::Object(existing)) = total.as_ref() {
        merged = existing.clone();
    }
    let target = &mut merged;
    for (key, value) in from {
        if key == "billing_source" {
            if value.is_string() {
                target.insert(key.clone(), value.clone());
                adopted = true;
            }
            continue;
        }
        let Some(number) = value.as_f64() else {
            continue;
        };
        if !number.is_finite() {
            continue;
        }
        let sum = target.get(key).and_then(Value::as_f64).unwrap_or(0.0) + number;
        if !sum.is_finite() {
            continue;
        }
        target.insert(key.clone(), json!(sum));
        adopted = true;
    }
    // 集計対象が 1 つも無ければ「usage なし」を維持する（空オブジェクトを残さない）。
    if adopted || !merged.is_empty() {
        *total = Some(Value::Object(merged));
    }
}

/// モード別の recall（simple_queries の query 単位 hit@k の平均）。
pub fn recall_rates_by_mode(results: &[Value]) -> std::collections::BTreeMap<String, f64> {
    let mut counts: std::collections::BTreeMap<String, (usize, usize)> =
        std::collections::BTreeMap::new();
    for row in results {
        let Some(mode) = row["mode"].as_str() else {
            continue;
        };
        let entry = counts.entry(mode.to_string()).or_insert((0, 0));
        entry.1 += 1;
        if row["recall"].as_bool() == Some(true) {
            entry.0 += 1;
        }
    }
    counts
        .into_iter()
        .map(|(mode, (hit, total))| {
            let rate = if total == 0 {
                0.0
            } else {
                hit as f64 / total as f64
            };
            (mode, rate)
        })
        .collect()
}

/// qrels のスケルトンを組み立てる（純粋関数）。
///
/// `names` はコーパス内の Markdown の相対パス。heldout は 1 ファイル 1 クエリで作り、
/// qrels の雛形を作る。`simple_queries` は語（`expected`）で照合し、
/// `heldout_queries` は `relevant_sources` で照合する（用途が違う）。
/// `--auto-fill` は heldout の query と simple の expected を埋める（heldout に `expected` は出さない）。
pub fn qrels_skeleton(names: &[String], heldout_limit: usize) -> Value {
    let simple = json!({
        "query": "<FILL_QUERY>",
        "expected": ["<FILL_TERM>"],
    });
    let mut seen = std::collections::HashSet::new();
    // id は相対パスから作る。ベース名だけだと別ディレクトリの同名ファイルで衝突し、
    // evaluate が `id is duplicated` で拒否してしまう。
    let mut used_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let heldout: Vec<Value> = names
        .iter()
        .filter(|name| seen.insert((*name).clone()))
        .take(heldout_limit)
        .map(|name| {
            let base = name
                .trim_end_matches(".md")
                .trim_end_matches(".txt")
                .replace('/', "-");
            let mut id = base.clone();
            let mut suffix = 2;
            while !used_ids.insert(id.clone()) {
                id = format!("{base}-{suffix}");
                suffix += 1;
            }
            // heldout は `relevant_sources` だけで採点する。`expected` を併記すると
            // 「こちらも効く」と誤解させるので書かない（docs のスキーマと一致させる）。
            json!({
                "id": id,
                "query": "<FILL_QUERY>",
                "relevant_sources": [name],
            })
        })
        .collect();
    json!({
        "schema_version": 1,
        "simple_queries": [simple],
        "heldout_queries": heldout,
    })
}

/// Maximum bytes accepted when reading a qrels JSON file (16 MiB).
const MAX_QRELS_BYTES: u64 = 16 * 1024 * 1024;

/// qrels の heldout が参照する `relevant_sources` を集める（検証込み）。
pub fn qrels_relevant_sources(path: &Path) -> Result<Vec<String>, String> {
    let raw = crate::fsutil::read_to_string_limited(path, MAX_QRELS_BYTES)
        .map_err(|_| "qrels file could not be read".to_string())?;
    let qrels: Value =
        serde_json::from_str(&raw).map_err(|_| "qrels is not valid JSON".to_string())?;
    let simple = qrels["simple_queries"]
        .as_array()
        .ok_or("simple_queries must be an array")?;
    let heldout = qrels["heldout_queries"]
        .as_array()
        .ok_or("heldout_queries must be an array")?;
    validate_qrels(simple, heldout)?;
    let mut sources: Vec<String> = Vec::new();
    for query in heldout {
        for source in string_array(query.get("relevant_sources")) {
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
    }
    Ok(sources)
}

/// qrels ファイルを単独で検証する（doctor から使う）。
pub fn validate_qrels_file(path: &Path) -> Result<(), String> {
    let raw = crate::fsutil::read_to_string_limited(path, MAX_QRELS_BYTES)
        .map_err(|_| "qrels file could not be read".to_string())?;
    let qrels: Value =
        serde_json::from_str(&raw).map_err(|_| "qrels is not valid JSON".to_string())?;
    let simple = qrels["simple_queries"]
        .as_array()
        .ok_or("simple_queries must be an array")?;
    let heldout = qrels["heldout_queries"]
        .as_array()
        .ok_or("heldout_queries must be an array")?;
    validate_qrels(simple, heldout)
}

/// 正解が空/欠落しているエントリの数を `(simple, heldout)` で返す。
///
/// simple は `expected`、heldout は `relevant_sources` を見る。取り違えると該当クエリの指標は
/// 必ず 0 になるため、`evaluate` は警告し、`doctor --qrels` でも warn として知らせる。
pub fn qrels_missing_targets(path: &Path) -> Result<(usize, usize), String> {
    let raw = crate::fsutil::read_to_string_limited(path, MAX_QRELS_BYTES)
        .map_err(|_| "qrels file could not be read".to_string())?;
    let qrels: Value =
        serde_json::from_str(&raw).map_err(|_| "qrels is not valid JSON".to_string())?;
    let empty = |entry: &Value, key: &str| -> bool {
        entry[key].as_array().is_none_or(|values| values.is_empty())
    };
    let simple = qrels["simple_queries"]
        .as_array()
        .ok_or("simple_queries must be an array")?
        .iter()
        .filter(|entry| empty(entry, "expected"))
        .count();
    let heldout = qrels["heldout_queries"]
        .as_array()
        .ok_or("heldout_queries must be an array")?
        .iter()
        .filter(|entry| empty(entry, "relevant_sources"))
        .count();
    Ok((simple, heldout))
}

/// qrels を読み、モードごとに評価して成果物を書き出す。
pub fn run(
    config: &Config,
    qrels_path: &Path,
    output: &Path,
    repeat: Option<usize>,
) -> Result<(), String> {
    run_with_modes(config, qrels_path, output, repeat, None)
}

/// 評価するモードを限定して実行する。`None` なら全モード。
pub fn run_with_modes(
    config: &Config,
    qrels_path: &Path,
    output: &Path,
    repeat: Option<usize>,
    modes: Option<&[String]>,
) -> Result<(), String> {
    ensure_output_dir(output)?;
    run_with_search_inner(config, qrels_path, output, repeat, modes, search)
}

#[cfg(test)]
mod tests {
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
        let parsed: Value =
            serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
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
        let parsed: Value =
            serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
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
        let parsed: Value =
            serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();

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
}
