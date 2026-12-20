use std::path::Path;

use serde_json::{json, Value};

use crate::render::{csv_field, emit, fmt_delta, fmt_rate};
use crate::MAX_CLI_JSON_BYTES;

/// `.env` を生成する。既存ファイルは `force` が無い限り上書きしない。
pub(crate) fn read_json_file(path: &Path) -> Result<Value, String> {
    let text =
        ragcore::fsutil::read_to_string_limited(path, MAX_CLI_JSON_BYTES).map_err(|error| {
            format!(
                "failed to read {}: {error} (check the path and its permissions)",
                path.display()
            )
        })?;
    serde_json::from_str(&text).map_err(|error| {
        format!(
            "{} is not valid JSON: {error} (pass an evaluate/query artifact written by this tool)",
            path.display()
        )
    })
}

/// モード別の率を比較し、`max_drop` を超える低下があれば Err。
/// `label` はエラー文言に出す指標名（recall / nDCG@10）。
/// `summary` 優先で recall 率を取り出す（無ければ per-query 行の平均）。
pub(crate) fn recall_rates_from(artifact: &Value) -> std::collections::BTreeMap<String, f64> {
    artifact_rates(artifact)
        .into_iter()
        .filter_map(|(mode, (recall, _))| recall.map(|value| (mode, value)))
        .collect()
}

/// `summary` 優先で heldout nDCG@10 を取り出す（無ければ per-query 行の平均）。
pub(crate) fn ndcg_rates_from(artifact: &Value) -> std::collections::BTreeMap<String, f64> {
    artifact_rates(artifact)
        .into_iter()
        .filter_map(|(mode, (_, ndcg))| ndcg.map(|value| (mode, value)))
        .collect()
}

pub(crate) fn rate_rows(
    before: &std::collections::BTreeMap<String, f64>,
    after: &std::collections::BTreeMap<String, f64>,
    max_drop: f64,
    label: &str,
) -> Result<Vec<(String, f64, f64)>, String> {
    let mut rows = Vec::new();
    let mut regressed = Vec::new();
    for (mode, previous) in before {
        let Some(value) = after.get(mode) else {
            continue;
        };
        rows.push((mode.clone(), *previous, *value));
        if previous - value > max_drop {
            regressed.push(mode.clone());
        }
    }
    if !regressed.is_empty() {
        return Err(format!(
            "{label} regression beyond {max_drop:.3} in modes: {}",
            regressed.join(", ")
        ));
    }
    Ok(rows)
}

/// 現行結果と baseline を heldout の nDCG@10 で比較し、`max_drop` を超える低下があれば Err。
pub fn compare_ndcg(
    current: &Value,
    baseline: &Value,
    max_drop: f64,
) -> Result<Vec<(String, f64, f64)>, String> {
    if !(0.0..=1.0).contains(&max_drop) {
        return Err("--max-ndcg-drop must be between 0.0 and 1.0".to_string());
    }
    // `compare` と同じ集計源（summary 優先、無ければ行の平均）を使う。
    // 片方が summary・他方が行平均だと、同じ 2 つの成果物で判定が食い違う。
    let before = ndcg_rates_from(baseline);
    let after = ndcg_rates_from(current);
    rate_rows(&before, &after, max_drop, "nDCG@10")
}

/// 現行結果と baseline を比較し、`max_drop` を超える recall 低下があれば Err。
pub fn compare_recall(
    current: &Value,
    baseline: &Value,
    max_drop: f64,
) -> Result<Vec<(String, f64, f64)>, String> {
    if !(0.0..=1.0).contains(&max_drop) {
        return Err("--max-recall-drop must be between 0.0 and 1.0".to_string());
    }
    let before = recall_rates_from(baseline);
    let after = recall_rates_from(current);
    rate_rows(&before, &after, max_drop, "recall")
}

/// 2 つの評価成果物をモード別に比較する（純粋関数 + 表示）。
/// 比較行から最悪の低下を取り出し、閾値を超えていれば Err。
/// `evaluate --baseline` と `compare` の両方が同じ規則で判定するための共通部分。
pub(crate) fn regression_gate(
    rows: &[Value],
    max_recall_drop: f64,
    max_ndcg_drop: f64,
) -> Result<(), String> {
    let recall_drop = rows
        .iter()
        .filter_map(|row| row["recall_delta"].as_f64())
        .fold(0.0_f64, f64::min);
    let ndcg_drop = rows
        .iter()
        .filter_map(|row| row["ndcg_delta"].as_f64())
        .fold(0.0_f64, f64::min);
    if recall_drop < -max_recall_drop.abs() || ndcg_drop < -max_ndcg_drop.abs() {
        return Err(format!(
            "regression detected: worst recall {:+.3} (limit {:.3}), worst nDCG@10 {:+.3} (limit {:.3})",
            recall_drop,
            -max_recall_drop.abs(),
            ndcg_drop,
            -max_ndcg_drop.abs()
        ));
    }
    Ok(())
}

/// 比較してよい成果物かを確かめ、違えば stderr で知らせる。
///
/// 別の qrels や別コーパスで測った指標を比べると、意味の無い差分（誤った regression）になる。
pub(crate) fn incomparable_reasons(left: &Value, right: &Value) -> Vec<String> {
    let mut reasons: Vec<String> = Vec::new();
    for (field, label) in [
        ("qrels_label", "qrels"),
        ("collection", "collection"),
        ("corpus_sha256", "corpus"),
    ] {
        let l = left[field].as_str().unwrap_or_default();
        let r = right[field].as_str().unwrap_or_default();
        // 片方に情報が無い場合は判定できないので黙る（古い成果物を誤って咎めない）。
        if !l.is_empty() && !r.is_empty() && l != r {
            reasons.push(format!("{label} ({l} vs {r})"));
        }
    }
    // 検索経路の一部が失敗した成果物は指標が「残った経路だけ」で計算され、
    // 走査が打ち切られた成果物は候補集合が不完全なまま採点されている。
    // どちらも正常な成果物との差分が能力差に見えるため、比較不能として扱う。
    for field in ["degraded_queries", "truncated_queries"] {
        let count = |artifact: &Value| -> u64 { artifact[field].as_u64().unwrap_or(0) };
        let (l, r) = (count(left), count(right));
        if l != r {
            reasons.push(format!("{field} ({l} vs {r})"));
        }
    }
    reasons
}

/// 条件が揃っていない成果物を比較しようとしたら stderr で知らせる。
pub(crate) fn warn_incomparable_artifacts(left: &Value, right: &Value) {
    let reasons = incomparable_reasons(left, right);
    if !reasons.is_empty() {
        eprintln!(
            "[warn] 比較対象の条件が揃っていません: {}。指標の差分は意味を持ちません",
            reasons.join(", ")
        );
    }
}

pub(crate) fn run_compare(
    left_path: &str,
    right_path: &str,
    format: &str,
    output: &Option<String>,
    max_recall_drop: f64,
    max_ndcg_drop: f64,
) -> Result<(), String> {
    if !matches!(format, "text" | "json" | "csv") {
        return Err(format!(
            "unknown --format '{format}'; use text | json | csv"
        ));
    }
    let left = read_json_file(Path::new(left_path))?;
    let right = read_json_file(Path::new(right_path))?;
    // query 成果物（hits を持つ）なら、指標ではなくヒットの差分を出す。
    if left.get("hits").is_some() || right.get("hits").is_some() {
        // しきい値は評価成果物向け。hit 差分に黙って適用しない。
        if (max_recall_drop - 0.05).abs() > f64::EPSILON
            || (max_ndcg_drop - 0.05).abs() > f64::EPSILON
        {
            return Err(
                "--max-recall-drop / --max-ndcg-drop apply to evaluation artifacts only; remove them for query hit diffs"
                    .to_string(),
            );
        }
        return compare_hits(&left, &right, format, output);
    }
    warn_incomparable_artifacts(&left, &right);
    let rows = compare_artifacts(&left, &right);
    // 片側にしか無いモードは delta が n/a になる。指標比較としては不成立なので止める。
    if let Some(missing) = rows
        .iter()
        .find(|row| row["recall_delta"].is_null() && row["ndcg_delta"].is_null())
    {
        return Err(format!(
            "mode '{}' exists on only one side; both artifacts must cover the same modes",
            missing["mode"].as_str().unwrap_or("-")
        ));
    }
    let out = match format {
        "json" => {
            serde_json::to_string_pretty(&json!({ "rows": rows })).map_err(|e| e.to_string())?
        }
        "csv" => {
            let mut body = String::from(
                "mode,left_recall,right_recall,recall_delta,left_ndcg,right_ndcg,ndcg_delta\n",
            );
            for row in &rows {
                body.push_str(&format!(
                    "{},{},{},{},{},{},{}\n",
                    csv_field(row["mode"].as_str().unwrap_or("")),
                    csv_field(&row["left_recall"].to_string()),
                    csv_field(&row["right_recall"].to_string()),
                    csv_field(&row["recall_delta"].to_string()),
                    csv_field(&row["left_ndcg"].to_string()),
                    csv_field(&row["right_ndcg"].to_string()),
                    csv_field(&row["ndcg_delta"].to_string()),
                ));
            }
            body
        }
        _ => {
            let mut text = String::new();
            for row in &rows {
                let mode = row["mode"].as_str().unwrap_or("-");
                text.push_str(&format!(
                    "{mode}: recall {} ({} -> {}), nDCG@10 {} ({} -> {})\n",
                    fmt_delta(row["recall_delta"].as_f64()),
                    fmt_rate(row["left_recall"].as_f64()),
                    fmt_rate(row["right_recall"].as_f64()),
                    fmt_delta(row["ndcg_delta"].as_f64()),
                    fmt_rate(row["left_ndcg"].as_f64()),
                    fmt_rate(row["right_ndcg"].as_f64()),
                ));
            }
            text
        }
    };
    emit(&out, output)?;
    // 閾値超過（右が左より悪化）なら非 0 で終わる。`evaluate --baseline` と同じ判定を使う。
    regression_gate(&rows, max_recall_drop, max_ndcg_drop)
}

/// 2 つの query 成果物のヒット差分（追加・削除・順位変化・スコア変化）を出す。
pub(crate) fn compare_hits(
    left: &Value,
    right: &Value,
    format: &str,
    output: &Option<String>,
) -> Result<(), String> {
    // 壊れた入力を空として扱うと「差分なし」に見えるため、形は必ず検証する。
    let left_hits = left["hits"]
        .as_array()
        .cloned()
        .ok_or_else(|| "--left has no hits array; not a query artifact".to_string())?;
    let right_hits = right["hits"]
        .as_array()
        .cloned()
        .ok_or_else(|| "--right has no hits array; not a query artifact".to_string())?;
    // point id があればそれで同一性を判定し、無ければ source で代用する。
    let key = |hit: &Value| -> String {
        match &hit["id"] {
            Value::Null => hit["source"].as_str().unwrap_or("").to_string(),
            other => other.to_string().trim_matches('"').to_string(),
        }
    };
    let mut left_pos: std::collections::HashMap<String, (usize, f64)> =
        std::collections::HashMap::new();
    for (index, hit) in left_hits.iter().enumerate() {
        // 同一キーが複数あると差分が誤分類されるため、黙って上書きせず止める。
        if left_pos
            .insert(key(hit), (index, hit["score"].as_f64().unwrap_or(0.0)))
            .is_some()
        {
            return Err(format!(
                "duplicate hit key in --left (id or source): {}; the artifacts are not comparable",
                key(hit)
            ));
        }
    }
    let mut rows: Vec<Value> = Vec::new();
    // `left_pos` は下のループで消費されるため、件数はここで控える。
    let left_count = left_pos.len();
    let mut seen_right: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (index, hit) in right_hits.iter().enumerate() {
        let id = key(hit);
        // 右側の重複も、存在しない追加として報告されてしまうため止める。
        if !seen_right.insert(id.clone()) {
            return Err(format!(
                "duplicate hit key in --right (id or source): {id}; the artifacts are not comparable"
            ));
        }
        let score = hit["score"].as_f64().unwrap_or(0.0);
        match left_pos.remove(&id) {
            Some((old_index, old_score)) => {
                if old_index != index || (score - old_score).abs() > 1e-9 {
                    rows.push(json!({
                        "change": if old_index != index { "moved" } else { "scored" },
                        "id": id,
                        "source": hit["source"],
                        "left_rank": old_index + 1,
                        "right_rank": index + 1,
                        "left_score": old_score,
                        "right_score": score,
                    }));
                }
            }
            None => rows.push(json!({
                "change": "added",
                "id": id,
                "source": hit["source"],
                "right_rank": index + 1,
                "right_score": score,
            })),
        }
    }
    for (id, (old_index, old_score)) in left_pos {
        rows.push(json!({
            "change": "removed",
            "id": id,
            "left_rank": old_index + 1,
            "left_score": old_score,
        }));
    }
    let out = match format {
        "json" => serde_json::to_string_pretty(&json!({ "rows": rows }))
            .map_err(|error| error.to_string())?,
        "csv" => {
            let mut body =
                String::from("change,id,source,left_rank,right_rank,left_score,right_score\n");
            if rows.is_empty() {
                // CSV は空だと意味が伝わらないので、注記行を 1 行だけ入れる。
                body.push_str("# no hit differences\n");
            }
            for row in &rows {
                body.push_str(&format!(
                    "{},{},{},{},{},{},{}\n",
                    csv_field(row["change"].as_str().unwrap_or("")),
                    csv_field(row["id"].as_str().unwrap_or("")),
                    csv_field(row["source"].as_str().unwrap_or("")),
                    row["left_rank"]
                        .as_u64()
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    row["right_rank"]
                        .as_u64()
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    row["left_score"]
                        .as_f64()
                        .map(|v| format!("{v:.6}"))
                        .unwrap_or_default(),
                    row["right_score"]
                        .as_f64()
                        .map(|v| format!("{v:.6}"))
                        .unwrap_or_default(),
                ));
            }
            body
        }
        _ => {
            let mut text = if rows.is_empty() {
                // 無出力だと自動化側で「実行できたのか」が分からないため明示する。
                format!("no hit differences ({left_count} hits compared)\n")
            } else {
                String::new()
            };
            for row in &rows {
                text.push_str(&format!(
                    "{}: {} (rank {} -> {}, score {} -> {})\n",
                    row["change"].as_str().unwrap_or("-"),
                    row["source"].as_str().unwrap_or("-"),
                    row["left_rank"]
                        .as_u64()
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    row["right_rank"]
                        .as_u64()
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    row["left_score"]
                        .as_f64()
                        .map(|v| format!("{v:.4}"))
                        .unwrap_or_else(|| "-".to_string()),
                    row["right_score"]
                        .as_f64()
                        .map(|v| format!("{v:.4}"))
                        .unwrap_or_else(|| "-".to_string()),
                ));
            }
            text
        }
    };
    emit(&out, output)?;
    Ok(())
}

/// 2 つの成果物からモード別の recall / nDCG@10 を取り出し差分を返す。
pub fn compare_artifacts(left: &Value, right: &Value) -> Vec<Value> {
    let left_rates = artifact_rates(left);
    let right_rates = artifact_rates(right);
    let mut modes: Vec<&String> = left_rates.keys().chain(right_rates.keys()).collect();
    modes.sort();
    modes.dedup();
    modes
        .into_iter()
        .map(|mode| {
            let (lr, ln) = left_rates.get(mode).copied().unwrap_or((None, None));
            let (rr, rn) = right_rates.get(mode).copied().unwrap_or((None, None));
            json!({
                "mode": mode,
                "left_recall": lr,
                "right_recall": rr,
                "recall_delta": match (lr, rr) { (Some(a), Some(b)) => Some(b - a), _ => None },
                "left_ndcg": ln,
                "right_ndcg": rn,
                "ndcg_delta": match (ln, rn) { (Some(a), Some(b)) => Some(b - a), _ => None },
            })
        })
        .collect()
}

/// 成果物から `mode -> (recall, ndcg@10)` を取り出す。
pub(crate) fn artifact_rates(
    artifact: &Value,
) -> std::collections::BTreeMap<String, (Option<f64>, Option<f64>)> {
    use std::collections::BTreeMap;
    let mut rates: BTreeMap<String, (Option<f64>, Option<f64>)> = BTreeMap::new();
    let recall_rates = &artifact["summary"]["recall_rates"];
    let ndcg_rates = &artifact["summary"]["heldout_ndcg_rates"];
    if let Some(object) = recall_rates.as_object() {
        for (mode, value) in object {
            rates.entry(mode.clone()).or_insert((None, None)).0 = value.as_f64();
        }
    }
    if let Some(object) = ndcg_rates.as_object() {
        for (mode, value) in object {
            rates.entry(mode.clone()).or_insert((None, None)).1 = value.as_f64();
        }
    }
    // summary が無い（または欠損）成果物でも per-query 行から平均で補う。
    // 先頭 1 件を採用するとモード全体の率とずれるため、必ず平均を取る。
    use std::collections::BTreeMap as Map;
    let mut recall_sums: Map<String, (f64, usize)> = Map::new();
    let mut ndcg_sums: Map<String, (f64, usize)> = Map::new();
    if let Some(rows) = artifact["results"].as_array() {
        for row in rows {
            let Some(mode) = row["mode"].as_str() else {
                continue;
            };
            if let Some(value) = row["recall"].as_bool() {
                let entry = recall_sums.entry(mode.to_string()).or_insert((0.0, 0));
                entry.0 += if value { 1.0 } else { 0.0 };
                entry.1 += 1;
            }
        }
    }
    // nDCG は通常 `heldout.results` にあるが、古い成果物では `results` 側に入っていることもある。
    for key in ["heldout", "results"] {
        let rows = if key == "heldout" {
            artifact["heldout"]["results"].as_array()
        } else {
            artifact["results"].as_array()
        };
        let Some(rows) = rows else { continue };
        for row in rows {
            let Some(mode) = row["mode"].as_str() else {
                continue;
            };
            if let Some(value) = row["ndcg_at"]["10"].as_f64() {
                let entry = ndcg_sums.entry(mode.to_string()).or_insert((0.0, 0));
                entry.0 += value;
                entry.1 += 1;
            }
        }
    }
    for (mode, (sum, count)) in recall_sums {
        let entry = rates.entry(mode).or_insert((None, None));
        if entry.0.is_none() && count > 0 {
            entry.0 = Some(sum / count as f64);
        }
    }
    for (mode, (sum, count)) in ndcg_sums {
        let entry = rates.entry(mode).or_insert((None, None));
        if entry.1.is_none() && count > 0 {
            entry.1 = Some(sum / count as f64);
        }
    }
    rates
}

/// 評価結果の要点（モード別 recall と heldout nDCG@10）を 1 行ずつ出す。
pub(crate) fn print_evaluate_summary(artifact: &Value) {
    let rates = compare_artifacts(artifact, artifact);
    // 走査打ち切りがあると、指標は不完全な候補集合に基づく（stdout だけ見る人にも分かるように）。
    let truncated = artifact["truncated_queries"].as_u64().unwrap_or(0);
    for row in rates {
        let mode = row["mode"].as_str().unwrap_or("-");
        // 平均だけ出すと「どのクエリが外れたか」が分からないので、失敗例を数件添える。
        let (misses, total) = evaluate_misses(artifact, mode);
        let suffix = if misses.is_empty() {
            String::new()
        } else {
            let names: Vec<&str> = misses.iter().take(3).map(String::as_str).collect();
            format!("  (miss {}/{total}: {})", misses.len(), names.join(", "))
        };
        println!(
            "{mode}: recall {}, nDCG@10 {}{suffix}",
            fmt_rate(row["left_recall"].as_f64()),
            fmt_rate(row["left_ndcg"].as_f64()),
        );
        if truncated > 0 {
            println!(
                "  [warn] 走査打ち切りの行が {truncated} 件あります。この指標は不完全な候補集合に基づきます"
            );
        }
    }
}

/// 指定モードで「正解を取れなかった」クエリ名を返す（simple は recall、heldout は recall@10）。
///
/// 平均値だけでは改善対象が分からないため、要約行に失敗例を添えるのに使う。
pub(crate) fn evaluate_misses(artifact: &Value, mode: &str) -> (Vec<String>, usize) {
    let mut misses = Vec::new();
    let mut total = 0usize;
    for row in artifact["results"].as_array().into_iter().flatten() {
        if row["mode"].as_str() != Some(mode) {
            continue;
        }
        total += 1;
        if row["recall"].as_bool() == Some(false) {
            if let Some(query) = row["query"].as_str() {
                misses.push(query.to_string());
            }
        }
    }
    for row in artifact["heldout"]["results"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if row["mode"].as_str() != Some(mode) {
            continue;
        }
        total += 1;
        let hit = row["recall_at"]["10"].as_bool().unwrap_or(false);
        if !hit {
            if let Some(query) = row["query"].as_str() {
                misses.push(query.to_string());
            }
        }
    }
    (misses, total)
}
