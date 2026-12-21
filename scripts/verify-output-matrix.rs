//! 出力形式 × モードの組み合わせを総当たりし、壊れた出力を検出する。

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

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

fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if in_quotes {
            if ch == '"' {
                if index + 1 < chars.len() && chars[index + 1] == '"' {
                    field.push('"');
                    index += 2;
                    continue;
                }
                in_quotes = false;
                index += 1;
                continue;
            }
            field.push(ch);
            index += 1;
            continue;
        }
        match ch {
            '"' => {
                if field.is_empty() {
                    in_quotes = true;
                } else {
                    field.push('"');
                }
                index += 1;
            }
            ',' => {
                row.push(std::mem::take(&mut field));
                index += 1;
            }
            '\r' | '\n' => {
                if ch == '\r' && index + 1 < chars.len() && chars[index + 1] == '\n' {
                    index += 1;
                }
                if row.is_empty() && field.is_empty() {
                    rows.push(Vec::new());
                } else {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                index += 1;
            }
            other => {
                field.push(other);
                index += 1;
            }
        }
    }
    if !row.is_empty() || !field.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

fn repo_root() -> Result<PathBuf, String> {
    if let Some(root) = env::var_os("REPO_ROOT") {
        let root = PathBuf::from(root);
        if root.join("ragcore/Cargo.toml").is_file() {
            return Ok(root);
        }
    }
    let mut dir = env::current_dir().map_err(|e| format!("cwd を取得できません: {e}"))?;
    loop {
        if dir.join("ragcore/Cargo.toml").is_file() {
            return Ok(dir);
        }
        if !dir.pop() {
            return Err("verify-output-matrix: リポジトリルートが見つかりません".to_string());
        }
    }
}

fn is_executable(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

fn resolve_bin(root: &Path) -> Result<PathBuf, String> {
    if let Some(bin) = env::var_os("BIN") {
        let path = PathBuf::from(bin);
        if is_executable(&path) {
            return Ok(path);
        }
    }
    for rel in ["ragcore/target/debug/ragcore", "ragcore/target/release/ragcore"] {
        let path = root.join(rel);
        if is_executable(&path) {
            return Ok(path);
        }
    }
    Err("ragcore のバイナリが見つかりません（cargo build を先に実行）".to_string())
}

fn run(bin: &Path, args: &[String]) -> Result<std::process::Output, String> {
    Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| format!("verify-output-matrix: {} を実行できません: {e}", bin.display()))
}

fn main() -> ExitCode {
    match run_all() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn check_query(bin: &Path, failures: &mut Vec<String>, modes: &str, fmt: &str) -> Result<(), String> {
    let args = vec![
        "query".to_string(),
        "Rust".to_string(),
        "--mode".to_string(),
        modes.to_string(),
        "--no-answer".to_string(),
        "--format".to_string(),
        fmt.to_string(),
    ];
    let output = run(bin, &args)?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let expected_modes = modes.split(',').count();
    let Some(status) = output.status.code() else {
        failures.push(format!("query {modes} {fmt}: exit=signal"));
        return Ok(());
    };
    if status != 0 {
        failures.push(format!("query {modes} {fmt}: exit={status}"));
        return Ok(());
    }
    if stderr.contains("panicked") {
        failures.push(format!("query {modes} {fmt}: panic"));
        return Ok(());
    }
    let result: Result<(), String> = match fmt {
        "json" => parse_json(&stdout).and_then(|payload| {
            if expected_modes > 1 {
                let count = payload
                    .get("modes")
                    .and_then(Json::as_array)
                    .map(<[Json]>::len)
                    .unwrap_or(0);
                if count != expected_modes {
                    return Err("modes count".to_string());
                }
            }
            Ok(())
        }),
        "jsonl" => {
            let mut result = Ok(());
            for line in stdout.lines() {
                if let Err(error) = parse_json(line) {
                    result = Err(error);
                    break;
                }
            }
            result
        }
        "csv" => parse_csv(&stdout).and_then(|parsed| {
            let rows: Vec<&Vec<String>> = parsed.iter().filter(|row| !row.is_empty()).collect();
            if rows.iter().filter(|row| row.first().map(String::as_str) == Some("mode")).count() > 1 {
                return Err("duplicate header".to_string());
            }
            let lengths: std::collections::BTreeSet<usize> =
                rows.iter().map(|row| row.len()).collect();
            if lengths.len() > 1 {
                return Err("column count".to_string());
            }
            Ok(())
        }),
        "tsv" => {
            let lines: Vec<&str> = stdout.lines().filter(|line| !line.is_empty()).collect();
            if lines.iter().filter(|line| line.starts_with("mode\t")).count() > 1 {
                Err("duplicate header".to_string())
            } else {
                let lengths: std::collections::BTreeSet<usize> =
                    lines.iter().map(|line| line.split('\t').count()).collect();
                if lengths.len() > 1 {
                    Err("column count".to_string())
                } else {
                    Ok(())
                }
            }
        }
        _ => Ok(()),
    };
    if let Err(error) = result {
        failures.push(format!("query {modes} {fmt}: {error}"));
    }
    Ok(())
}

fn check_other(bin: &Path, failures: &mut Vec<String>, name: &str, extra: &[&str]) -> Result<(), String> {
    for fmt in ["text", "json", "csv", "markdown", "jsonl"] {
        let mut args = vec![name.to_string(), "--format".to_string(), fmt.to_string()];
        args.extend(extra.iter().map(|value| value.to_string()));
        let output = run(bin, &args)?;
        let status = output.status.code().unwrap_or(-1);
        if !matches!(status, 0 | 1 | 2) {
            failures.push(format!("{name} {fmt}: exit={status}"));
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("panicked") {
            failures.push(format!("{name} {fmt}: panic"));
        }
        if fmt == "json" && status == 0 {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Err(error) = parse_json(&stdout) {
                failures.push(format!("{name} json: {error}"));
            }
        }
    }
    Ok(())
}

fn run_all() -> Result<ExitCode, String> {
    let root = repo_root()?;
    let bin = resolve_bin(&root)?;
    let mut failures = Vec::new();

    for mode_set in [
        "keyword",
        "dense",
        "keyword,dense",
        "keyword,hybrid,hybrid-rerank",
    ] {
        for format_name in ["json", "jsonl", "csv", "tsv", "markdown", "text"] {
            check_query(&bin, &mut failures, mode_set, format_name)?;
        }
    }

    let others: [(&str, &[&str]); 5] = [
        (
            "evaluate",
            &[
                "--qrels",
                "/tmp/verify-matrix-qrels.json",
                "--output",
                "/tmp/verify-matrix-eval.json",
            ],
        ),
        (
            "compare",
            &[
                "--left",
                "/tmp/verify-matrix-eval.json",
                "--right",
                "/tmp/verify-matrix-eval.json",
            ],
        ),
        ("stats", &[]),
        ("config", &[]),
        ("doctor", &[]),
    ];
    for (name, extra) in others {
        check_other(&bin, &mut failures, name, extra)?;
    }

    if !failures.is_empty() {
        eprintln!("verify-output-matrix: 問題あり");
        for failure in failures.iter().take(20) {
            eprintln!("  - {failure}");
        }
        return Ok(ExitCode::FAILURE);
    }
    println!("verify-output-matrix: ok (24 query combinations + 25 other combinations)");
    Ok(ExitCode::SUCCESS)
}
