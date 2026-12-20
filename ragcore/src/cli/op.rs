use std::io::{self, Read};
use std::path::Path;

use serde_json::{json, Value};

use ragcore::{
    check_eval_results, chunk_text, corpus_fingerprint, cosine, distribution, latency_stats,
    ndcg_at, point_id, recall_at, rrf_fuse,
};

use crate::MAX_CLI_JSON_BYTES;

pub(crate) fn run_op_mode() {
    let mut raw = Vec::new();
    if let Err(err) = io::stdin()
        .take(MAX_CLI_JSON_BYTES.saturating_add(1))
        .read_to_end(&mut raw)
    {
        fail(&format!("stdin read failed: {err}"));
    }
    if raw.len() as u64 > MAX_CLI_JSON_BYTES {
        fail(&format!("stdin exceeds {MAX_CLI_JSON_BYTES}-byte limit"));
    }
    let input = match String::from_utf8(raw) {
        Ok(text) => text,
        Err(err) => fail(&format!("stdin is not valid UTF-8: {err}")),
    };
    let value: Value = match serde_json::from_str(&input) {
        Ok(value) => value,
        Err(err) => fail(&format!("invalid JSON: {err}")),
    };
    let op = value
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let result = match op.as_str() {
        "chunk" => run_chunk(&value),
        "cosine" => run_cosine(&value),
        "cosine_batch" => run_cosine_batch(&value),
        "distribution" => run_distribution(&value),
        "recall" => run_recall(&value),
        "ndcg" => run_ndcg(&value),
        "latency" => run_latency(&value),
        "fingerprint" => run_fingerprint(&value),
        "point_id" => run_point_id(&value),
        "check_eval_results" => run_check_eval_results(&value),
        "rrf_fuse" => run_rrf_fuse(&value),
        "" => Err("missing \"op\" field; see docs/reference.md for the available ops".to_string()),
        other => Err(format!("unknown op: {other}")),
    };
    match result {
        Ok(output) => println!("{output}"),
        Err(message) => fail(&message),
    }
}

/// 出力の共通メタ情報（追加フィールドなので既存の消費側は無視できる）。
pub(crate) fn output_meta(config: &ragcore::config::Config, extra: Value) -> Value {
    let mut meta = json!({
        "tool": "ragcore",
        "version": env!("CARGO_PKG_VERSION"),
        "collection": config.collection,
    });
    if let Some(object) = meta.as_object_mut() {
        if let Some(extra) = extra.as_object() {
            for (key, value) in extra {
                object.insert(key.clone(), value.clone());
            }
        }
    }
    meta
}

pub(crate) fn fail(message: &str) -> ! {
    // `error` は従来どおり維持し、機械判定用の追加フィールドを足す。
    let kind = ragcore::classify_error_message(message);
    eprintln!(
        "{}",
        json!({
            "error": message,
            "error_code": kind.code(),
            "retryable": kind.is_retryable(),
        })
    );
    std::process::exit(1);
}

pub(crate) fn require_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing or invalid string field: {key}"))
}

pub(crate) fn require_usize(value: &Value, key: &str) -> Result<usize, String> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|number| usize::try_from(number).ok())
        .ok_or_else(|| format!("missing or invalid non-negative integer field: {key}"))
}

pub(crate) fn require_f64_array(value: &Value, key: &str) -> Result<Vec<f64>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing or invalid array field: {key}"))?
        .iter()
        .map(|item| {
            item.as_f64()
                .ok_or_else(|| format!("{key} must contain only numbers"))
        })
        .collect()
}

pub(crate) fn require_string_array(value: &Value, key: &str) -> Result<Vec<String>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing or invalid array field: {key}"))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{key} must contain only strings"))
        })
        .collect()
}

pub(crate) fn to_json_string<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|err| err.to_string())
}

pub(crate) fn run_chunk(value: &Value) -> Result<String, String> {
    let text = require_str(value, "text")?;
    let chunk_size = require_usize(value, "chunk_size")?;
    let overlap = require_usize(value, "overlap")?;
    to_json_string(&chunk_text(text, chunk_size, overlap)?)
}

pub(crate) fn run_cosine(value: &Value) -> Result<String, String> {
    let a = require_f64_array(value, "a")?;
    let b = require_f64_array(value, "b")?;
    to_json_string(&cosine(&a, &b)?)
}

pub(crate) fn f64_array_from(value: &Value, context: &str) -> Result<Vec<f64>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("{context} must be an array"))?
        .iter()
        .map(|item| {
            item.as_f64()
                .ok_or_else(|| format!("{context} must contain only numbers"))
        })
        .collect()
}

pub(crate) fn run_cosine_batch(value: &Value) -> Result<String, String> {
    let pairs = value
        .get("pairs")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field: pairs".to_string())?;
    let mut scores = Vec::with_capacity(pairs.len());
    for (index, pair) in pairs.iter().enumerate() {
        let elements = pair
            .as_array()
            .ok_or_else(|| format!("pairs[{index}] must be an array"))?;
        if elements.len() != 2 {
            return Err(format!("pairs[{index}] must contain exactly two vectors"));
        }
        let a = f64_array_from(&elements[0], &format!("pairs[{index}][0]"))?;
        let b = f64_array_from(&elements[1], &format!("pairs[{index}][1]"))?;
        scores.push(cosine(&a, &b).map_err(|err| format!("pairs[{index}]: {err}"))?);
    }
    to_json_string(&scores)
}

pub(crate) fn run_distribution(value: &Value) -> Result<String, String> {
    to_json_string(&distribution(&require_f64_array(value, "scores")?)?)
}

pub(crate) fn run_recall(value: &Value) -> Result<String, String> {
    let relevant = require_string_array(value, "relevant")?;
    let retrieved = require_string_array(value, "retrieved")?;
    let k = require_usize(value, "k")?;
    to_json_string(&recall_at(&relevant, &retrieved, k))
}

pub(crate) fn run_ndcg(value: &Value) -> Result<String, String> {
    let relevant = require_string_array(value, "relevant")?;
    let retrieved = require_string_array(value, "retrieved")?;
    let k = require_usize(value, "k")?;
    let raw = ndcg_at(&relevant, &retrieved, k);
    to_json_string(&((raw * 1_000_000.0).round() / 1_000_000.0))
}

pub(crate) fn run_latency(value: &Value) -> Result<String, String> {
    to_json_string(&latency_stats(&require_f64_array(value, "samples")?)?)
}

pub(crate) fn run_fingerprint(value: &Value) -> Result<String, String> {
    let paths = value
        .get("paths")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field: paths".to_string())?;
    let mut parsed = Vec::with_capacity(paths.len());
    for item in paths {
        // 形が違う入力を黙って空文字にすると、意味の無い fingerprint を返してしまう。
        let path = item
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                "paths の各要素は {\"path\": \"...\", \"content\": \"...\"} 形式で指定してください"
                    .to_string()
            })?
            .to_string();
        let content = item
            .get("content")
            .and_then(Value::as_str)
            .or_else(|| item.get("text").and_then(Value::as_str))
            .ok_or_else(|| "paths の各要素には content（または text）が必要です".to_string())?
            .as_bytes()
            .to_vec();
        parsed.push((path, content));
    }
    to_json_string(&corpus_fingerprint(&parsed))
}

pub(crate) fn run_point_id(value: &Value) -> Result<String, String> {
    let source = require_str(value, "source")?;
    let index = require_usize(value, "chunk_index")?;
    to_json_string(&point_id(source, u64::try_from(index).unwrap_or(u64::MAX)))
}

pub(crate) fn run_check_eval_results(value: &Value) -> Result<String, String> {
    let paths = value
        .get("paths")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field: paths".to_string())?;
    const MAX_EVAL_RESULT_BYTES: u64 = 16 * 1024 * 1024;
    let mut files = Vec::with_capacity(paths.len());
    for item in paths {
        let path = item
            .as_str()
            .ok_or_else(|| "paths must contain strings".to_string())?;
        // 値（パス全体・内容）は出さず、ファイル名と原因分類だけを返す。
        let name = Path::new(path)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("unknown");
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_EVAL_RESULT_BYTES => {}
            Ok(_) => return Err(format!("eval results file {name}: too large or not a file")),
            Err(error) => {
                let reason = match error.kind() {
                    std::io::ErrorKind::NotFound => "not found",
                    std::io::ErrorKind::PermissionDenied => "permission denied",
                    _ => "I/O error",
                };
                return Err(format!("eval results file {name}: {reason}"));
            }
        }
        let content = ragcore::fsutil::read_to_string_limited(Path::new(path), MAX_CLI_JSON_BYTES)
            .map_err(|_| format!("eval results file {name}: invalid data"))?;
        let name = Path::new(path)
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or(path)
            .to_string();
        files.push((name, content));
    }
    to_json_string(&check_eval_results(&files))
}

pub(crate) fn run_rrf_fuse(value: &Value) -> Result<String, String> {
    let rankings_value = value
        .get("rankings")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field: rankings".to_string())?;
    let rankings: Vec<Vec<Value>> = rankings_value
        .iter()
        .map(|item| {
            item.as_array()
                .cloned()
                .ok_or_else(|| "rankings must contain arrays".to_string())
        })
        .collect::<Result<_, _>>()?;
    let top_k = require_usize(value, "top_k")?;
    to_json_string(&rrf_fuse(&rankings, top_k))
}
