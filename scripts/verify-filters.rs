//! フィルタ・並べ替えの意味論を Qdrant の直接読み取りと突き合わせる。
//!
//! 使い方: `verify-filters "検索語"`（環境変数 BIN / RAG_COLLECTION / QDRANT_URL）。

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::env;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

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
                Some(b',') => {
                    self.pos += 1;
                }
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
                Some(b',') => {
                    self.pos += 1;
                }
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

struct HttpUrl {
    host: String,
    port: u16,
    path: String,
}

fn parse_http_url(url: &str) -> Result<HttpUrl, String> {
    let Some(rest) = url.strip_prefix("http://") else {
        return Err(format!("http:// の URL のみ対応します: {url}"));
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(format!("URL にホストがありません: {url}"));
    }
    let (host, port) = if let Some((host, port_text)) = authority.rsplit_once(':') {
        let port = port_text
            .parse::<u16>()
            .map_err(|_| format!("URL のポートが不正です: {url}"))?;
        (host.to_string(), port)
    } else {
        (authority.to_string(), 80)
    };
    Ok(HttpUrl {
        host,
        port,
        path: path.to_string(),
    })
}

fn decode_chunked(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut index = 0usize;
    loop {
        let Some(line_rel) = data[index..].windows(2).position(|window| window == b"\r\n") else {
            return Err("chunked レスポンスのヘッダ行がありません".to_string());
        };
        let line_end = index + line_rel;
        let size_text = std::str::from_utf8(&data[index..line_end])
            .map_err(|_| "chunked サイズが UTF-8 ではありません".to_string())?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| format!("chunked サイズが不正です: {size_text}"))?;
        index = line_end + 2;
        if size == 0 {
            return Ok(out);
        }
        if index + size + 2 > data.len() {
            return Err("chunked データが途中で終わっています".to_string());
        }
        out.extend_from_slice(&data[index..index + size]);
        index += size;
        if &data[index..index + 2] != b"\r\n" {
            return Err("chunked データの終端が不正です".to_string());
        }
        index += 2;
    }
}

fn http_request(method: &str, url: &str, body: Option<&str>) -> Result<(u16, String), String> {
    if url.starts_with("https://") {
        return http_via_curl(method, url, body);
    }
    let parsed = parse_http_url(url)?;
    let addresses = (parsed.host.as_str(), parsed.port)
        .to_socket_addrs()
        .map_err(|e| format!("HTTP ホストを解決できません ({url}): {e}"))?;
    let mut stream = None;
    let mut last_error = String::new();
    for address in addresses {
        match TcpStream::connect_timeout(&address, Duration::from_secs(10)) {
            Ok(value) => {
                stream = Some(value);
                break;
            }
            Err(error) => last_error = error.to_string(),
        }
    }
    let mut stream = stream.ok_or_else(|| format!("HTTP 接続に失敗しました ({url}): {last_error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let body_bytes = body.map(str::as_bytes).unwrap_or(&[]);
    let mut request = format!(
        "{method} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\nAccept: application/json\r\n",
        parsed.path, parsed.host, parsed.port
    );
    if body.is_some() {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("HTTP リクエスト送信に失敗しました ({url}): {e}"))?;
    if body.is_some() {
        stream
            .write_all(body_bytes)
            .map_err(|e| format!("HTTP ボディ送信に失敗しました ({url}): {e}"))?;
    }
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|e| format!("HTTP レスポンス受信に失敗しました ({url}): {e}"))?;
    let Some(header_end) = response.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err(format!("HTTP レスポンスヘッダがありません ({url})"));
    };
    let header_text = String::from_utf8_lossy(&response[..header_end]);
    let mut lines = header_text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| format!("HTTP ステータス行が不正です: {status_line}"))?;
    let mut chunked = false;
    let mut content_length = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            } else if name == "content-length" {
                content_length = value.parse::<usize>().ok();
            }
        }
    }
    let payload = &response[header_end + 4..];
    let body_bytes = if chunked {
        decode_chunked(payload)?
    } else if let Some(length) = content_length {
        if payload.len() < length {
            return Err(format!("HTTP レスポンスボディが短いです ({url})"));
        }
        payload[..length].to_vec()
    } else {
        payload.to_vec()
    };
    Ok((status, String::from_utf8_lossy(&body_bytes).to_string()))
}

fn http_via_curl(method: &str, url: &str, body: Option<&str>) -> Result<(u16, String), String> {
    let mut command = Command::new("curl");
    command.args(["-sS", "--max-time", "60", "-X", method, "-w", "\n%{http_code}"]);
    if body.is_some() {
        command.args([
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
        ]);
        command.stdin(Stdio::piped());
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("curl を実行できません ({url}): {e}"))?;
    if let Some(body) = body {
        if let Some(mut pipe) = child.stdin.take() {
            let _ = pipe.write_all(body.as_bytes());
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("curl の完了を待てません ({url}): {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "curl が失敗しました ({url}): {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let Some((payload, code_text)) = stdout.rsplit_once('\n') else {
        return Err(format!("curl のステータス出力が不正です ({url})"));
    };
    let status = code_text
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("curl のステータスが不正です ({url}): {code_text}"))?;
    Ok((status, payload.to_string()))
}

fn scroll_all(qdrant: &str, collection: &str) -> Result<Vec<Json>, String> {
    let mut payloads = Vec::new();
    let mut offset: Option<String> = None;
    loop {
        let mut body = String::from("{\"limit\":256,\"with_payload\":true,\"with_vector\":false");
        if let Some(offset) = &offset {
            body.push_str(&format!(",\"offset\":{offset}"));
        }
        body.push('}');
        let url = format!("{qdrant}/collections/{collection}/points/scroll");
        let (status, text) = http_request("POST", &url, Some(&body))?;
        if !(200..300).contains(&status) {
            return Err(format!("verify-filters: Qdrant scroll が HTTP {status} を返しました"));
        }
        let root = parse_json(&text)?;
        let result = root
            .get("result")
            .ok_or("verify-filters: scroll レスポンスに result がありません")?;
        let points = result
            .get("points")
            .and_then(Json::as_array)
            .ok_or("verify-filters: scroll レスポンスに points がありません")?;
        for point in points {
            payloads.push(point.get("payload").cloned().unwrap_or(Json::Null));
        }
        match result.get("next_page_offset") {
            None | Some(Json::Null) => return Ok(payloads),
            Some(Json::Number(raw)) if raw == "0" => return Ok(payloads),
            Some(Json::Number(raw)) => offset = Some(raw.clone()),
            Some(_) => return Err("verify-filters: next_page_offset が数値ではありません".to_string()),
        }
    }
}

fn payload_str<'a>(payload: &'a Json, key: &str) -> &'a str {
    payload.get(key).and_then(Json::as_str).unwrap_or("")
}

fn payload_modified(payload: &Json) -> Option<String> {
    payload.get("modified").and_then(Json::as_str).map(str::to_string)
}

fn run_cli(
    bin: &str,
    collection: &str,
    term: &str,
    extra_args: &[&str],
) -> Result<Vec<Json>, String> {
    let output = Command::new(bin)
        .args([
            "query",
            term,
            "--mode",
            "keyword",
            "--no-answer",
            "--format",
            "jsonl",
            "--top-k",
            "200",
        ])
        .args(extra_args)
        .env("RAG_COLLECTION", collection)
        .output()
        .map_err(|e| format!("verify-filters: {bin} を実行できません: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "verify-filters: {bin} query が失敗しました: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut hits = Vec::new();
    for line in stdout.lines() {
        if line.trim().is_empty() {
            continue;
        }
        hits.push(parse_json(line).map_err(|e| format!("verify-filters: JSON 解析失敗: {e}"))?);
    }
    Ok(hits)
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

fn py_repr_string_list(values: &[Option<String>]) -> String {
    let items: Vec<String> = values
        .iter()
        .map(|value| match value {
            Some(value) => py_quote(value),
            None => "None".to_string(),
        })
        .collect();
    format!("[{}]", items.join(", "))
}

fn py_repr_labels(values: &[String]) -> String {
    let items: Vec<String> = values.iter().map(|value| py_quote(value)).collect();
    format!("[{}]", items.join(", "))
}

struct Checker {
    failures: Vec<String>,
}

impl Checker {
    fn check(&mut self, label: &str, got: String, expected: String, equal: bool) {
        let status = if equal { "ok" } else { "NG" };
        println!("[{status}] {label}: got={got} expected={expected}");
        if !equal {
            self.failures.push(label.to_string());
        }
    }

    fn check_count(&mut self, label: &str, got: usize, expected: usize) {
        self.check(
            label,
            got.to_string(),
            expected.to_string(),
            got == expected,
        );
    }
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
    let qdrant = env::var("QDRANT_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:6333".to_string())
        .trim_end_matches('/')
        .to_string();
    let term = env::args().nth(1).unwrap_or_else(|| "セキュリティ".to_string());

    let payloads = scroll_all(&qdrant, &collection)?;
    let term_lower = term.to_lowercase();
    let matching: Vec<Json> = payloads
        .into_iter()
        .filter(|payload| payload_str(payload, "text").to_lowercase().contains(&term_lower))
        .collect();

    let mut failed = Vec::new();
    let mut checker = Checker { failures: Vec::new() };

    let no_filter = run_cli(&bin, &collection, &term, &[])?.len();
    checker.check_count("no filter", no_filter, matching.len());

    let prefix = run_cli(&bin, &collection, &term, &["--source-prefix", "rag/corpus"])?.len();
    let prefix_expected = matching
        .iter()
        .filter(|payload| payload_str(payload, "source").starts_with("rag/corpus"))
        .count();
    checker.check_count("--source-prefix", prefix, prefix_expected);

    let exclude = run_cli(&bin, &collection, &term, &["--source-exclude", "skills"])?.len();
    let exclude_expected = matching
        .iter()
        .filter(|payload| !payload_str(payload, "source").contains("skills"))
        .count();
    checker.check_count("--source-exclude", exclude, exclude_expected);

    let heading = run_cli(&bin, &collection, &term, &["--heading-contains", "Overview"])?.len();
    let heading_expected = matching
        .iter()
        .filter(|payload| payload_str(payload, "heading").contains("Overview"))
        .count();
    checker.check_count("--heading-contains", heading, heading_expected);

    for (order, reverse) in [("asc", false), ("desc", true)] {
        let hits = run_cli(
            &bin,
            &collection,
            &term,
            &["--sort", "modified", "--order", order],
        )?;
        let got: Vec<Option<String>> = hits
            .iter()
            .map(|hit| hit.get("modified").and_then(Json::as_str).map(str::to_string))
            .collect();
        let mut expected: Vec<Option<String>> =
            matching.iter().map(payload_modified).collect();
        expected.sort();
        if reverse {
            expected.reverse();
        }
        let label = format!("--sort modified {order}");
        checker.check(
            &label,
            py_repr_string_list(&got),
            py_repr_string_list(&expected),
            got == expected,
        );
    }

    let score_hits = run_cli(
        &bin,
        &collection,
        &term,
        &["--sort", "score", "--order", "desc"],
    )?;
    let scores: Vec<Option<f64>> = score_hits
        .iter()
        .map(|hit| hit.get("score").and_then(Json::as_f64))
        .collect();
    let sorted = scores.windows(2).all(|pair| match (pair[0], pair[1]) {
        (Some(a), Some(b)) => a >= b,
        _ => false,
    });
    checker.check(
        "--sort score desc",
        if sorted { "True" } else { "False" }.to_string(),
        "True".to_string(),
        sorted,
    );

    failed.extend(checker.failures.iter().cloned());
    if !failed.is_empty() {
        eprintln!(
            "verify-filters: {} 件の不一致: {}",
            failed.len(),
            py_repr_labels(&failed)
        );
        return Ok(ExitCode::FAILURE);
    }
    println!("verify-filters: すべて一致");
    Ok(ExitCode::SUCCESS)
}
