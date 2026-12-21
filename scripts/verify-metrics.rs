//! evaluate の recall / nDCG@10 を独立実装で再計算して突き合わせる。
//!
//! 使い方: `verify-metrics <qrels.json>`（環境変数 BIN / RAG_COLLECTION / MODE / WORK）。

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

const K: usize = 10;

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(map) => map.get(key),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(value) => Some(value),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Number(raw) => raw.parse().ok(),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn parse(mut self) -> Result<Json, String> {
        let value = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("JSON の末尾に余分なデータがあります (位置 {})", self.pos));
        }
        Ok(value)
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        let Some(&byte) = self.bytes.get(self.pos) else {
            return Err("JSON が途中で終わっています".to_string());
        };
        match byte {
            b'n' => self.parse_literal("null", Json::Null),
            b't' => self.parse_literal("true", Json::Bool(true)),
            b'f' => self.parse_literal("false", Json::Bool(false)),
            b'"' => self.parse_string().map(Json::String),
            b'[' => self.parse_array(),
            b'{' => self.parse_object(),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(format!("JSON の不正な文字 (位置 {})", self.pos)),
        }
    }

    fn parse_literal(&mut self, literal: &str, value: Json) -> Result<Json, String> {
        if self.text[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            Ok(value)
        } else {
            Err(format!("JSON リテラルが不正です (位置 {})", self.pos))
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(format!("JSON 文字列の開始が不正です (位置 {})", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let Some(&byte) = self.bytes.get(self.pos) else {
                return Err("JSON 文字列が閉じていません".to_string());
            };
            match byte {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let Some(&escaped) = self.bytes.get(self.pos) else {
                        return Err("JSON エスケープが途中で終わっています".to_string());
                    };
                    self.pos += 1;
                    match escaped {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let high = self.parse_hex4()?;
                            let code = if (0xD800..=0xDBFF).contains(&high) {
                                if !self.text[self.pos..].starts_with("\\u") {
                                    return Err("JSON のサロゲートペアが不正です".to_string());
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("JSON のサロゲートペアが不正です".to_string());
                                }
                                0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                            } else {
                                high
                            };
                            let Some(ch) = char::from_u32(code) else {
                                return Err("JSON の Unicode エスケープが不正です".to_string());
                            };
                            out.push(ch);
                        }
                        _ => return Err(format!("JSON の不正なエスケープ (位置 {})", self.pos)),
                    }
                }
                0x00..=0x1f => return Err("JSON 文字列に制御文字があります".to_string()),
                _ => {
                    let ch = self.text[self.pos..].chars().next().ok_or("JSON 文字列が不正です")?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("JSON の \\u エスケープが短いです".to_string());
        }
        let mut value = 0u32;
        for &byte in &self.bytes[self.pos..self.pos + 4] {
            let digit = match byte {
                b'0'..=b'9' => u32::from(byte - b'0'),
                b'a'..=b'f' => u32::from(byte - b'a' + 10),
                b'A'..=b'F' => u32::from(byte - b'A' + 10),
                _ => return Err("JSON の \\u エスケープが不正です".to_string()),
            };
            value = value * 16 + digit;
        }
        self.pos += 4;
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos) {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("JSON の数値が不正です (位置 {start})")),
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let digits = self.pos;
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if digits == self.pos {
                return Err(format!("JSON の小数が不正です (位置 {start})"));
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let digits = self.pos;
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if digits == self.pos {
                return Err(format!("JSON の指数が不正です (位置 {start})"));
            }
        }
        Ok(Json::Number(self.text[start..self.pos].to_string()))
    }

    fn parse_array(&mut self) -> Result<Json, String> {
        self.pos += 1;
        self.skip_ws();
        let mut items = Vec::new();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(format!("JSON 配列の区切りが不正です (位置 {})", self.pos)),
            }
        }
    }

    fn parse_object(&mut self) -> Result<Json, String> {
        self.pos += 1;
        self.skip_ws();
        let mut map = BTreeMap::new();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Json::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err(format!("JSON オブジェクトの ':' がありません (位置 {})", self.pos));
            }
            self.pos += 1;
            let value = self.parse_value()?;
            map.insert(key, value);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(map));
                }
                _ => {
                    return Err(format!(
                        "JSON オブジェクトの区切りが不正です (位置 {})",
                        self.pos
                    ))
                }
            }
        }
    }
}

fn parse_json(text: &str) -> Result<Json, String> {
    JsonParser::new(text).parse()
}

fn matches(source: &str, expected: &str) -> bool {
    let source = source.to_lowercase();
    let expected = expected.to_lowercase();
    source == expected || source.ends_with(&format!("/{expected}")) || source.contains(&expected)
}

fn ndcg(relevant: &[String], retrieved: &[String]) -> f64 {
    let mut credited: Vec<String> = Vec::new();
    let mut dcg = 0.0f64;
    for (index, source) in retrieved.iter().take(K).enumerate() {
        let rank = index + 1;
        for expected in relevant {
            let key = expected.to_lowercase();
            if credited.contains(&key) {
                continue;
            }
            if matches(source, expected) {
                credited.push(key);
                dcg += 1.0 / ((rank as f64) + 1.0).log2();
                break;
            }
        }
    }
    let ideal_set: BTreeSet<String> = relevant.iter().map(|value| value.to_lowercase()).collect();
    let ideal = ideal_set.len().min(K);
    if ideal == 0 {
        return 0.0;
    }
    let idcg: f64 = (1..=ideal)
        .map(|rank| 1.0 / ((rank as f64) + 1.0).log2())
        .sum();
    if idcg != 0.0 {
        dcg / idcg
    } else {
        0.0
    }
}

fn recall(relevant: &[String], retrieved: &[String]) -> f64 {
    let found = retrieved.iter().take(K).any(|source| {
        relevant
            .iter()
            .any(|expected| matches(source, expected))
    });
    if found {
        1.0
    } else {
        0.0
    }
}

#[derive(Clone)]
struct QueryPair {
    query: String,
    relevant: Vec<String>,
}

fn string_array(value: &Json, key: &str) -> Result<Vec<String>, String> {
    let Some(field) = value.get(key) else {
        return Ok(Vec::new());
    };
    match field {
        Json::Null => Ok(Vec::new()),
        Json::Array(items) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("verify-metrics: {key} に文字列以外があります"))
            })
            .collect(),
        _ => Err(format!("verify-metrics: {key} が配列ではありません")),
    }
}

fn collect_pairs(root: &Json, list_key: &str, relevant_key: &str) -> Result<Vec<QueryPair>, String> {
    let Some(list) = root.get(list_key) else {
        return Ok(Vec::new());
    };
    if matches!(list, Json::Null) {
        return Ok(Vec::new());
    }
    let items = list
        .as_array()
        .ok_or_else(|| format!("verify-metrics: {list_key} が配列ではありません"))?;
    let mut pairs = Vec::new();
    for item in items {
        let query = item
            .get("query")
            .and_then(Json::as_str)
            .ok_or_else(|| format!("verify-metrics: {list_key} の要素に query がありません"))?
            .to_string();
        let relevant = string_array(item, relevant_key)?;
        pairs.push(QueryPair { query, relevant });
    }
    Ok(pairs)
}

fn query_hits(bin: &str, collection: &str, question: &str, mode: &str) -> Result<Vec<String>, String> {
    let output = Command::new(bin)
        .args([
            "query",
            question,
            "--mode",
            mode,
            "--no-answer",
            "--format",
            "jsonl",
            "--top-k",
            "10",
        ])
        .env("RAG_COLLECTION", collection)
        .output()
        .map_err(|e| format!("verify-metrics: {bin} を実行できません: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "verify-metrics: {bin} query が失敗しました: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut sources = Vec::new();
    for line in stdout.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let value =
            parse_json(line).map_err(|e| format!("verify-metrics: JSON 解析失敗: {e}"))?;
        sources.push(
            value
                .get("source")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
        );
    }
    Ok(sources)
}

fn average<F>(
    bin: &str,
    collection: &str,
    mode: &str,
    pairs: &[QueryPair],
    score: F,
) -> Result<Option<f64>, String>
where
    F: Fn(&[String], &[String]) -> f64,
{
    if pairs.is_empty() {
        return Ok(None);
    }
    let mut total = 0.0f64;
    for pair in pairs {
        let retrieved = query_hits(bin, collection, &pair.query, mode)?;
        total += score(&pair.relevant, &retrieved);
    }
    Ok(Some(total / pairs.len() as f64))
}

fn py_float(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let text = format!("{value}");
    if text.contains('.') || text.contains('e') || text.contains('E') {
        text
    } else {
        format!("{text}.0")
    }
}

fn py_quote(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for ch in value.chars() {
        if ch == quote || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push(quote);
    out
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let qrels_path = env::args()
        .nth(1)
        .ok_or_else(|| "verify-metrics: qrels.json のパスを指定してください".to_string())?;
    let cwd = env::current_dir().map_err(|e| format!("cwd を取得できません: {e}"))?;
    let mut root = cwd.clone();
    loop {
        if root.join("ragcore/Cargo.toml").is_file() {
            break;
        }
        if !root.pop() {
            root = cwd.clone();
            break;
        }
    }
    let bin = env::var("BIN").unwrap_or_else(|_| {
        PathBuf::from(&root)
            .join("ragcore/target/debug/ragcore")
            .to_string_lossy()
            .to_string()
    });
    let collection = env::var("RAG_COLLECTION").unwrap_or_else(|_| "rag_poc_docs".to_string());
    let mode = env::var("MODE").unwrap_or_else(|_| "keyword".to_string());
    let qrels_text = fs::read_to_string(&qrels_path)
        .map_err(|e| format!("verify-metrics: {qrels_path} を読めません: {e}"))?;
    let qrels = parse_json(&qrels_text)
        .map_err(|e| format!("verify-metrics: qrels の JSON 解析失敗: {e}"))?;
    let simple = collect_pairs(&qrels, "simple_queries", "expected")?;
    let heldout = collect_pairs(&qrels, "heldout_queries", "relevant_sources")?;
    if simple.is_empty() && heldout.is_empty() {
        return Err("verify-metrics: qrels にクエリがありません".to_string());
    }

    let expected_recall = average(&bin, &collection, &mode, &simple, recall)?;
    let expected_heldout_recall = average(&bin, &collection, &mode, &heldout, recall)?;
    let expected_ndcg = average(&bin, &collection, &mode, &heldout, ndcg)?;

    let work = PathBuf::from(env::var("WORK").unwrap_or_else(|_| "/tmp/verify-metrics".to_string()));
    fs::create_dir_all(&work)
        .map_err(|e| format!("verify-metrics: {} を作れません: {e}", work.display()))?;
    let artifact = work.join("eval.json");
    let artifact_text = artifact.to_string_lossy().to_string();
    let output = Command::new(&bin)
        .args([
            "evaluate",
            "--qrels",
            &qrels_path,
            "--mode",
            &mode,
            "--output",
            &artifact_text,
        ])
        .output()
        .map_err(|e| format!("verify-metrics: {bin} を実行できません: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "verify-metrics: evaluate が失敗しました: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let artifact_body = fs::read_to_string(&artifact)
        .map_err(|e| format!("verify-metrics: {} を読めません: {e}", artifact.display()))?;
    let eval = parse_json(&artifact_body)
        .map_err(|e| format!("verify-metrics: evaluate 出力の JSON 解析失敗: {e}"))?;
    let summary = eval.get("summary");
    let got_recall = summary
        .and_then(|value| value.get("recall_rates"))
        .and_then(|value| value.get(&mode))
        .and_then(Json::as_f64);
    let got_heldout_recall = summary
        .and_then(|value| value.get("heldout_recall_rates"))
        .and_then(|value| value.get(&mode))
        .and_then(Json::as_f64);
    let got_ndcg = summary
        .and_then(|value| value.get("heldout_ndcg_rates"))
        .and_then(|value| value.get(&mode))
        .and_then(Json::as_f64);

    let mut failures = Vec::new();
    let mut check = |label: &str, got: Option<f64>, want: f64| {
        let ok = got.is_some_and(|value| (value - want).abs() < 1e-6);
        let got_text = got.map(py_float).unwrap_or_else(|| "None".to_string());
        println!(
            "[{}] {label}: got={got_text} expected={want:.6}",
            if ok { "ok" } else { "NG" }
        );
        if !ok {
            failures.push(label.to_string());
        }
    };
    if let Some(value) = expected_recall {
        check("recall (simple)", got_recall, value);
    }
    if let Some(value) = expected_heldout_recall {
        check("recall (heldout)", got_heldout_recall, value);
    }
    if let Some(value) = expected_ndcg {
        check("nDCG@10 (heldout)", got_ndcg, value);
    }

    if !failures.is_empty() {
        let labels: Vec<String> = failures.iter().map(|value| py_quote(value)).collect();
        return Err(format!(
            "verify-metrics: {} 件不一致: [{}]",
            failures.len(),
            labels.join(", ")
        ));
    }
    println!("verify-metrics: 一致");
    Ok(ExitCode::SUCCESS)
}
