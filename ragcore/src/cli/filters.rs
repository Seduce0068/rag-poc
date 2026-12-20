use serde_json::{json, Value};

use crate::cli::op::output_meta;
use crate::render::{
    csv_field, emit, ensure_known_format, first_line, write_hit_rows, write_hit_rows_with_header,
};

/// 更新日時が `threshold`（`YYYY-MM-DD`）以降か。RFC3339(UTC) の前置き比較で判定する。
///
/// 日付の書式不正または実在しない日付の場合、または hit に `modified` が無い場合は除外する（fail-close）。
pub(crate) fn modified_matches(hit: &Value, threshold: &str) -> bool {
    if !valid_iso_date(threshold) {
        return false;
    }
    hit["modified"]
        .as_str()
        .is_some_and(|modified| modified >= threshold)
}

/// 更新日時が `threshold`（`YYYY-MM-DD`）以前か（同日を含む）。
///
/// `modified_matches` と同じく、実在しない日付の閾値の場合、または hit に
/// `modified` が無い場合は除外する（fail-close）。
pub(crate) fn modified_before_matches(hit: &Value, threshold: &str) -> bool {
    if !valid_iso_date(threshold) {
        return false;
    }
    hit["modified"].as_str().is_some_and(|modified| {
        // 日付部分（先頭 10 文字）だけを比較する（同日は含める）。
        // バイト位置で切るとマルチバイト文字で panic するため、文字単位で取る。
        let date: String = modified.chars().take(10).collect();
        date.as_str() <= threshold
    })
}

/// `YYYY-MM-DD` 形式かつ実在する日付か（うるう年を含めて検証する）。
pub(crate) fn valid_iso_date(value: &str) -> bool {
    if !is_iso_date(value) {
        return false;
    }
    let year: u32 = value[0..4].parse().unwrap_or(0);
    let month: u32 = value[5..7].parse().unwrap_or(0);
    let day: u32 = value[8..10].parse().unwrap_or(0);
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days_in_month).contains(&day)
}

/// `YYYY-MM-DD` 形式かどうか。
pub(crate) fn is_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
}

/// Markdown のインラインコードとして安全に描画する。
///
/// ファイル名にバッククォートが含まれると `` `a`b.md` `` のようにコードスパンが途中で閉じ、
/// 後続のテキストが壊れる。含む場合は二重のバッククォートで囲み、前後に空白を入れる。
pub(crate) fn md_code(text: &str) -> String {
    if text.contains('`') {
        format!("`` {text} ``")
    } else {
        format!("`{text}`")
    }
}

/// 見出しに `needle` を含むか（大文字小文字を無視）。見出しが無い hit は除外する。
pub(crate) fn heading_matches(hit: &Value, needle: &str) -> bool {
    hit["heading"]
        .as_str()
        .is_some_and(|heading| heading.to_lowercase().contains(&needle.to_lowercase()))
}

/// メタデータフィルタで 0 件になったとき、そのメタデータ自体が無いコレクションなら
/// keyword 側の走査が上限で打ち切られたことを text 利用者にも伝える。
///
/// JSON には `truncated` を出しているが、text 出力だけ見ていると
/// 「結果が不完全かもしれない」ことに気づけない。
pub(crate) fn warn_truncated(mode: &str, truncated: bool) {
    if !truncated {
        return;
    }
    eprintln!(
        "[warn] {mode} の走査が上限ページで打ち切られました（結果は不完全な可能性があります）。\
RAG_QDRANT_MAX_SCROLL_PAGES を上げるか、コレクションを分割してください"
    );
}

/// 「再投入が必要」と案内する（無言の 0 件は原因が分からないため）。
pub(crate) fn warn_missing_metadata(before: &[Value], filters: &HitFilters<'_>, kept: usize) {
    if kept > 0 {
        return;
    }
    let mut missing: Vec<&str> = Vec::new();
    if filters.heading_contains.is_some() && !before.iter().any(|hit| hit["heading"].is_string()) {
        missing.push("heading");
    }
    if filters.modified_after.is_some() && !before.iter().any(|hit| hit["modified"].is_string()) {
        missing.push("modified");
    }
    if !missing.is_empty() {
        eprintln!(
            "[warn] collection has no {} metadata; re-ingest the corpus to populate it",
            missing.join(" / ")
        );
    }
}

/// `query` のメタデータフィルタ（検索後に適用する）。
pub(crate) struct HitFilters<'a> {
    pub(crate) source_prefix: &'a Option<String>,
    pub(crate) source_exclude: &'a Option<String>,
    pub(crate) modified_before: &'a Option<String>,
    pub(crate) heading_contains: &'a Option<String>,
    pub(crate) modified_after: &'a Option<String>,
    pub(crate) min_score: Option<f64>,
}

impl HitFilters<'_> {
    /// フィルタが 1 つでも指定されているか（候補を多めに取るかの判断に使う）。
    pub(crate) fn is_active(&self) -> bool {
        self.source_prefix.is_some()
            || self.source_exclude.is_some()
            || self.modified_before.is_some()
            || self.heading_contains.is_some()
            || self.modified_after.is_some()
            || self.min_score.is_some()
    }

    /// フィルタ適用後に top_k 件を埋められるよう、検索時の候補数を増やす。
    ///
    /// フィルタは検索後（top_k で打ち切った後）に適用するため、そのままだと
    /// 該当が上位に少ないときに件数が大きく目減りする。上限を設けて多めに取る。
    pub(crate) fn candidate_k(&self, top_k: usize) -> usize {
        if self.is_active() {
            top_k.saturating_mul(8).min(500).max(top_k)
        } else {
            top_k
        }
    }

    pub(crate) fn matches(&self, hit: &Value) -> bool {
        if let Some(excluded) = self.source_exclude {
            let source = hit["source"].as_str().unwrap_or("");
            if source.contains(excluded) {
                return false;
            }
        }
        if let Some(threshold) = self.modified_before {
            if !modified_before_matches(hit, threshold) {
                return false;
            }
        }
        let source_ok = match self.source_prefix {
            Some(prefix) => hit["source"]
                .as_str()
                .is_some_and(|source| source.starts_with(prefix.as_str())),
            None => true,
        };
        let heading_ok = match self.heading_contains {
            Some(needle) => heading_matches(hit, needle),
            None => true,
        };
        let modified_ok = match self.modified_after {
            Some(threshold) => modified_matches(hit, threshold),
            None => true,
        };
        let score_ok = match self.min_score {
            Some(threshold) => hit["score"]
                .as_f64()
                .is_some_and(|score| score >= threshold),
            None => true,
        };
        source_ok && heading_ok && modified_ok && score_ok
    }
}

/// 評価成果物のクエリ別結果を CSV へ変換する（RFC 4180 のクォート付き）。
pub fn results_csv(artifact: &Value) -> String {
    let mut out = String::from("set,mode,query,hits,recall,error\n");
    let sets = [
        ("simple", artifact["results"].as_array()),
        ("heldout", artifact["heldout"]["results"].as_array()),
    ];
    for (set, rows) in sets {
        let Some(rows) = rows else {
            continue;
        };
        for row in rows {
            let recall = match row["recall"].as_bool() {
                Some(value) => value.to_string(),
                None => {
                    // heldout は recall_at オブジェクトを持つ。
                    match row["recall_at"]["10"].as_bool() {
                        Some(value) => value.to_string(),
                        None => String::new(),
                    }
                }
            };
            out.push_str(&format!(
                "{},{},{},{},{},{}\n",
                csv_field(set),
                csv_field(row["mode"].as_str().unwrap_or("")),
                csv_field(row["query"].as_str().unwrap_or("")),
                row["hits"].as_u64().unwrap_or(0),
                recall,
                csv_field(row["error"].as_str().unwrap_or(""))
            ));
        }
    }
    out
}

/// 複数モードの比較出力。`--format` は単一モードと同じ 6 種を受け付ける。
pub(crate) struct MultiModeRequest<'a> {
    pub(crate) question: &'a str,
    pub(crate) sort: &'a str,
    pub(crate) order: &'a str,
    pub(crate) modes: &'a [String],
    pub(crate) k: usize,
    pub(crate) format: &'a str,
    pub(crate) no_answer: bool,
    pub(crate) filters: &'a HitFilters<'a>,
    pub(crate) output: &'a Option<String>,
}

pub(crate) fn run_multi_mode(
    config: &ragcore::config::Config,
    request: MultiModeRequest<'_>,
) -> Result<(), String> {
    let MultiModeRequest {
        question,
        modes,
        k,
        format,
        no_answer,
        filters,
        output,
        sort,
        order,
    } = request;
    ensure_known_format(format)?;
    let mut sections = Vec::new();
    let mut first_hits: Option<Vec<Value>> = None;
    let mut any_degraded = false;
    // モード単位の失敗は握りつぶさず per-mode の errors / degraded に載せる
    // （1 つのモードが使えなくても、他のモードの結果は返す）。
    let mut failures: Vec<String> = Vec::new();
    let mut succeeded = 0usize;
    for mode in modes {
        // フィルタがあるときは候補を多めに取り、フィルタ後に top_k へ絞る。
        let result = match ragcore::query::search(config, question, mode, filters.candidate_k(k)) {
            Ok(result) => result,
            Err(error) => {
                let masked = ragcore::cloud::mask_error_message(&error);
                failures.push(masked.clone());
                any_degraded = true;
                sections.push(serde_json::json!({
                    "mode": mode,
                    "hits": Vec::<Value>::new(),
                    "errors": [ragcore::query::SearchError::new(mode, mode, &masked)],
                    "degraded": true,
                    "truncated": false,
                    "usage": Value::Null,
                }));
                continue;
            }
        };
        succeeded += 1;
        warn_truncated(mode, result.truncated);
        any_degraded |= result.degraded;
        let before = result.hits.clone();
        let hits: Vec<Value> = result
            .hits
            .into_iter()
            .filter(|hit| filters.matches(hit))
            .take(k)
            .collect();
        warn_missing_metadata(&before, filters, hits.len());
        let hits = sort_hits(hits, sort, order);
        if first_hits.is_none() {
            first_hits = Some(hits.clone());
        }
        sections.push(json!({
            "mode": mode,
            "hits": hits,
            "errors": result.errors,
            "degraded": result.degraded,
            "truncated": result.truncated,
            "usage": result.usage,
        }));
    }
    let (answer, answer_error) = if no_answer {
        (None, None)
    } else {
        let hits = first_hits.unwrap_or_default();
        let (text, error) = ragcore::query::generate_answer(config, question, &hits);
        (Some(text), error)
    };

    let mut out = String::new();
    match format {
        "json" => outln!(
            out,
            "{}",
            serde_json::to_string_pretty(&json!({
                "meta": output_meta(config, json!({ "modes": modes.len() })),
                "question": question,
                // セクションごとの値に加え、全体の状態も 1 箇所で分かるようにする。
                "degraded": any_degraded,
                "any_truncated": sections.iter().any(|section| section["truncated"] == json!(true)),
                "modes": sections,
                "answer": answer,
                "answer_error": answer_error,
            }))
            .map_err(|error| error.to_string())?
        ),
        "markdown" => {
            outln!(out, "# {question}\n");
            for section in &sections {
                outln!(out, "## {}\n", section["mode"].as_str().unwrap_or("-"));
                if let Some(hits) = section["hits"].as_array() {
                    for hit in hits {
                        outln!(
                            out,
                            "- {} (score {})",
                            md_code(hit["source"].as_str().unwrap_or("-")),
                            hit["score"]
                        );
                    }
                }
                outln!(out,);
            }
            if let Some(text) = &answer {
                outln!(out, "## 回答\n\n{text}");
            }
            if let Some(error) = &answer_error {
                outln!(out, "\n> answer_error: {error}");
            }
        }
        "jsonl" | "csv" | "tsv" => {
            // ヘッダーは最初のセクションだけに出す（モードごとに出すとデータ行として読まれる）。
            let mut header_pending = true;
            for section in &sections {
                let mode = section["mode"].as_str();
                if let Some(hits) = section["hits"].as_array() {
                    write_hit_rows_with_header(&mut out, format, hits, mode, header_pending)?;
                    header_pending = false;
                }
            }
        }
        _ => {
            for section in &sections {
                outln!(out, "== {} ==", section["mode"].as_str().unwrap_or("-"));
                if let Some(hits) = section["hits"].as_array() {
                    for hit in hits {
                        outln!(out, "{}\t{}\t{}", hit["score"], hit["source"], hit["text"]);
                    }
                }
                outln!(out,);
            }
            if let Some(text) = &answer {
                outln!(out, "{text}");
            }
            if let Some(error) = &answer_error {
                outln!(out, "\n> answer_error: {error}");
            }
            if any_degraded {
                outln!(
                    out,
                    "\n> degraded: some search paths failed (see errors in --format json)"
                );
            }
        }
    }
    emit(&out, output)?;
    // どのモードも検索できなかった＝コマンドとしては失敗（出力形式によらず統一）。
    if succeeded == 0 {
        return Err(failures
            .into_iter()
            .next()
            .unwrap_or_else(|| "all modes failed".to_string()));
    }
    Ok(())
}

/// 検索結果を指定基準で並べ替える。`modified` は欠損を末尾へ回す。
pub(crate) fn sort_hits(hits: Vec<Value>, key: &str, order: &str) -> Vec<Value> {
    let mut hits = hits;
    let descending = order == "desc";
    match key {
        "modified" => hits.sort_by(|a, b| {
            let left = a["modified"].as_str();
            let right = b["modified"].as_str();
            // 欠損は常に末尾（降順でも昇順でも同じ扱いにする）。
            match (left, right) {
                (Some(a), Some(b)) => {
                    if descending {
                        b.cmp(a)
                    } else {
                        a.cmp(b)
                    }
                }
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
        }),
        "source" => hits.sort_by(|a, b| {
            let left = a["source"].as_str().unwrap_or("");
            let right = b["source"].as_str().unwrap_or("");
            if descending {
                right.cmp(left)
            } else {
                left.cmp(right)
            }
        }),
        _ => hits.sort_by(|a, b| {
            let left = a["score"].as_f64().unwrap_or(0.0);
            let right = b["score"].as_f64().unwrap_or(0.0);
            if descending {
                right
                    .partial_cmp(&left)
                    .unwrap_or(std::cmp::Ordering::Equal)
            } else {
                left.partial_cmp(&right)
                    .unwrap_or(std::cmp::Ordering::Equal)
            }
        }),
    }
    hits
}

/// 保存済みの query JSON を別形式で描き直す（検索は行わない）。
pub(crate) fn rerender_saved(
    artifact: &Value,
    format: &str,
    output: &Option<String>,
    hits: Vec<Value>,
) -> Result<(), String> {
    ensure_known_format(format)?;
    let answer = artifact["answer"].as_str();
    let mut out = String::new();
    match format {
        "json" => {
            // 並べ替えを反映するため、hits だけ差し替えた複製を出す。
            let mut rendered = artifact.clone();
            if let Some(object) = rendered.as_object_mut() {
                object.insert("hits".to_string(), Value::Array(hits.clone()));
            }
            out.push_str(&serde_json::to_string_pretty(&rendered).map_err(|e| e.to_string())?);
        }
        "jsonl" | "csv" | "tsv" => {
            write_hit_rows(&mut out, format, &hits, None)?;
        }
        "markdown" => {
            if let Some(text) = answer {
                outln!(out, "{text}\n");
            }
            outln!(out, "## 引用");
            for (index, hit) in hits.iter().enumerate() {
                outln!(
                    out,
                    "{}. {} (score {}) — {}",
                    index + 1,
                    md_code(hit["source"].as_str().unwrap_or("-")),
                    hit["score"],
                    first_line(hit["text"].as_str().unwrap_or(""))
                );
            }
        }
        _ => {
            for hit in &hits {
                outln!(out, "{}\t{}\t{}", hit["score"], hit["source"], hit["text"]);
            }
            if let Some(text) = answer {
                outln!(out, "\n{text}");
            }
        }
    }
    emit(&out, output)?;
    Ok(())
}
