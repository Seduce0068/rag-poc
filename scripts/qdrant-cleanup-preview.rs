//! 検証用 Qdrant コレクションの候補を表示する（削除はしない）。
//!
//! 使い方: `qdrant-cleanup-preview [接頭辞...]`（環境変数 QDRANT_URL）。

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::env;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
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

fn http_get(url: &str) -> Result<(u16, String), String> {
    if url.starts_with("https://") {
        return http_via_curl(url);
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
    let mut stream =
        stream.ok_or_else(|| format!("HTTP 接続に失敗しました ({url}): {last_error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\nAccept: application/json\r\n\r\n",
        parsed.path, parsed.host, parsed.port
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("HTTP リクエスト送信に失敗しました ({url}): {e}"))?;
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

fn http_via_curl(url: &str) -> Result<(u16, String), String> {
    let output = Command::new("curl")
        .args(["-sS", "--max-time", "60", "-w", "\n%{http_code}", url])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("curl を実行できません ({url}): {e}"))?;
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

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let qdrant = env::var("QDRANT_URL").unwrap_or_else(|_| "http://127.0.0.1:6333".to_string());
    let mut prefixes: Vec<String> = env::args().skip(1).collect();
    if prefixes.is_empty() {
        prefixes = vec![
            "ragcore_".to_string(),
            "knowledge_".to_string(),
            "jarvis_".to_string(),
        ];
    }
    let url = format!("{qdrant}/collections");
    let (status, text) = http_get(&url)?;
    if !(200..300).contains(&status) {
        return Err(format!("qdrant-cleanup-preview: GET {url} が HTTP {status} を返しました"));
    }
    let root = parse_json(&text)?;
    let collections = root
        .get("result")
        .and_then(|result| result.get("collections"))
        .and_then(Json::as_array)
        .ok_or("qdrant-cleanup-preview: collections レスポンスが不正です")?;
    let mut names = Vec::new();
    for collection in collections {
        let name = collection
            .get("name")
            .and_then(Json::as_str)
            .ok_or("qdrant-cleanup-preview: collection に name がありません")?;
        names.push(name.to_string());
    }

    println!("Qdrant: {qdrant}");
    println!("総コレクション数: {}", names.len());
    println!();
    for prefix in &prefixes {
        let matched: Vec<&String> = names
            .iter()
            .filter(|name| name.starts_with(prefix))
            .collect();
        println!("接頭辞 '{prefix}': {} 件", matched.len());
        for name in matched {
            println!("  - {name}");
        }
    }
    println!();
    println!("削除する場合は、対象を目視確認したうえで 1 件ずつ実行する（取り消し不可）。");
    println!();
    println!("  curl -fsS -X DELETE \"$QDRANT_URL/collections/<name>\"");
    println!();
    println!("アプリ側のコレクション（doctor の collection が指すもの）は削除しないこと。");
    Ok(())
}
