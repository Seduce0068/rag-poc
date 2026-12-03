//! CLI 出力の共通整形（emit / CSV / ヒット行）。

use serde_json::{json, Value};

/// RFC 4180 に沿って CSV のフィールドをクォートする。
pub(crate) fn csv_field(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') || value.contains('\r') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// TSV 用にタブ・改行を空白へ潰す（タブ区切りを壊さない）。
pub(crate) fn tsv_field(value: &str) -> String {
    value.replace(['\t', '\n', '\r'], " ")
}

/// 出力形式の妥当性を 1 箇所で検証する（単一・複数モードで同じ文言）。
pub(crate) fn ensure_known_format(format: &str) -> Result<(), String> {
    if matches!(
        format,
        "json" | "text" | "markdown" | "jsonl" | "csv" | "tsv"
    ) {
        Ok(())
    } else {
        Err(format!(
            "unknown --format '{format}'; use text | json | jsonl | markdown | csv | tsv"
        ))
    }
}

/// 組み立てた出力を stdout と（指定があれば）ファイルへ同じ内容で書く。
/// 出力先を原子的に置き換える（実装はライブラリ側に一本化）。
pub fn write_file_atomic(path: &str, content: &str) -> Result<(), String> {
    ragcore::fsutil::write_file_atomic(std::path::Path::new(path), content)
}

/// コンソール出力済みの内容をファイルへ書く（上書き警告つき）。
///
/// `doctor` のように「描画しながら出力する」コマンドから使う。stdout への書き込みは
/// 呼び出し側の責任にし、ファイル出力の作法だけをここへ集約する。
pub(crate) fn emit_file_only(content: &str, output: &str) -> Result<(), String> {
    if std::path::Path::new(output).exists() {
        eprintln!("[warn] overwriting existing file: {output}");
    }
    write_file_atomic(output, content)
}

pub(crate) fn emit(content: &str, output: &Option<String>) -> Result<(), String> {
    use std::io::Write as _;
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(content.as_bytes())
        .map_err(|_| "failed to write to stdout".to_string())?;
    if let Some(path) = output {
        if std::path::Path::new(path).exists() {
            // 黙って上書きすると作業結果を失うため、少なくとも気付けるようにする。
            eprintln!("[warn] overwriting existing file: {path}");
        }
        write_file_atomic(path, content)?;
    }
    Ok(())
}

/// ヒット行だけを出す形式（jsonl / csv / tsv）を 1 箇所で描画する。
///
/// 単一モードと複数モードで同じ列・同じエスケープを使うための共通化。
/// 該当しない形式なら `false` を返し、呼び出し側が独自の整形を続ける。
pub(crate) fn write_hit_rows(
    out: &mut String,
    format: &str,
    hits: &[Value],
    mode: Option<&str>,
) -> Result<bool, String> {
    write_hit_rows_with_header(out, format, hits, mode, true)
}

/// `write_hit_rows` のヘッダー有無を選べる版。
///
/// 複数モードでは 1 回だけヘッダーを出したい（モードごとに出すとヘッダー行が
/// データ行として読まれ、CSV として壊れる）。
pub(crate) fn write_hit_rows_with_header(
    out: &mut String,
    format: &str,
    hits: &[Value],
    mode: Option<&str>,
    header: bool,
) -> Result<bool, String> {
    match format {
        "jsonl" => {
            for hit in hits {
                let mut row = hit.clone();
                if let (Some(mode), Some(object)) = (mode, row.as_object_mut()) {
                    object.insert("mode".to_string(), json!(mode));
                }
                outln!(
                    out,
                    "{}",
                    serde_json::to_string(&row).map_err(|e| e.to_string())?
                );
            }
        }
        "csv" | "tsv" => {
            let sep = if format == "csv" { "," } else { "\t" };
            let field = |value: &str| -> String {
                if format == "csv" {
                    csv_field(value)
                } else {
                    tsv_field(value)
                }
            };
            let mut header_row = String::new();
            if mode.is_some() {
                header_row.push_str("mode");
                header_row.push_str(sep);
            }
            header_row.push_str(
                "score,base_score,llm_score,final_score,reranked_by_llm,source,text"
                    .replace(',', sep)
                    .as_str(),
            );
            if header {
                outln!(out, "{header_row}");
            }
            for hit in hits {
                let mut row = String::new();
                if let Some(mode) = mode {
                    row.push_str(&field(mode));
                    row.push_str(sep);
                }
                for key in [
                    "score",
                    "base_score",
                    "llm_score",
                    "final_score",
                    "reranked_by_llm",
                ] {
                    row.push_str(&field(&hit[key].to_string()));
                    row.push_str(sep);
                }
                row.push_str(&field(hit["source"].as_str().unwrap_or("")));
                row.push_str(sep);
                row.push_str(&field(hit["text"].as_str().unwrap_or("")));
                outln!(out, "{row}");
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub(crate) fn fmt_delta(value: Option<f64>) -> String {
    match value {
        Some(delta) => format!("{delta:+.3}"),
        None => "n/a".to_string(),
    }
}

pub(crate) fn fmt_rate(value: Option<f64>) -> String {
    match value {
        Some(rate) => format!("{rate:.3}"),
        None => "-".to_string(),
    }
}

/// `--json` 別名を解決した出力形式を返す。
pub(crate) fn effective_format_of(as_json: bool, format: &str) -> &str {
    if as_json {
        "json"
    } else {
        format
    }
}

/// 引用表示用に本文の 1 行目だけを返す（長すぎる場合は切り詰める）。
pub(crate) fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    let truncated: String = line.chars().take(80).collect();
    if truncated.chars().count() < line.chars().count() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::{write_file_atomic, write_hit_rows_with_header};
    use serde_json::json;
    /// 原子的書き込みは既存内容を置き換え、一時ファイルを残さない。
    #[test]
    fn write_file_atomic_replaces_without_leftovers() {
        let dir = std::env::temp_dir().join(format!("ragcore-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.json");
        let path_str = path.to_string_lossy().to_string();
        std::fs::write(&path, "old").unwrap();
        write_file_atomic(&path_str, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp file left behind");
        // 親が無ければパスと対処を示して失敗する。
        let missing = dir.join("no-such-dir/x.json");
        let err = write_file_atomic(&missing.to_string_lossy(), "x").unwrap_err();
        assert!(
            err.contains("output directory does not exist"),
            "err: {err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// 複数モードではヘッダーを最初のセクションだけに出す（2 回目以降はデータ行のみ）。
    #[test]
    fn hit_rows_header_is_written_once() {
        let hits = vec![json!({
            "score": 1.0, "base_score": 1.0, "llm_score": null, "final_score": 1.0,
            "reranked_by_llm": false, "source": "a.md", "text": "t",
        })];
        let mut out = String::new();
        write_hit_rows_with_header(&mut out, "csv", &hits, Some("keyword"), true).expect("first");
        write_hit_rows_with_header(&mut out, "csv", &hits, Some("dense"), false).expect("second");
        let header_lines = out
            .lines()
            .filter(|line| line.starts_with("mode,score,"))
            .count();
        assert_eq!(header_lines, 1, "out: {out}");
        assert_eq!(out.lines().filter(|l| l.starts_with("dense,")).count(), 1);
        assert_eq!(out.lines().filter(|l| l.starts_with("keyword,")).count(), 1);

        // tsv も同じ規則。
        let mut tsv = String::new();
        write_hit_rows_with_header(&mut tsv, "tsv", &hits, Some("keyword"), true).expect("tsv");
        write_hit_rows_with_header(&mut tsv, "tsv", &hits, Some("dense"), false).expect("tsv2");
        assert_eq!(
            tsv.lines()
                .filter(|line| line.starts_with("mode\t"))
                .count(),
            1,
            "tsv: {tsv}"
        );
    }
}
