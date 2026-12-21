//! docs/*.md の OKF v0.3 フロントマターと時刻規則を検査する。

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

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
            return Err("verify-okf: リポジトリルートが見つかりません".to_string());
        }
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let adjusted_month = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * adjusted_month + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_digits(text: &str, start: usize, len: usize) -> Option<i64> {
    let bytes = text.as_bytes();
    if start + len > bytes.len() {
        return None;
    }
    let mut value = 0i64;
    for &byte in &bytes[start..start + len] {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + i64::from(byte - b'0');
    }
    Some(value)
}

fn parse_iso_datetime(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.len() < 10 {
        return None;
    }
    let bytes = value.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = parse_digits(value, 0, 4)?;
    let month = parse_digits(value, 5, 2)?;
    let day = parse_digits(value, 8, 2)?;
    if month < 1 || month > 12 || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    let mut index = 10usize;
    let mut hour = 0i64;
    let mut minute = 0i64;
    let mut second = 0i64;
    let mut fraction = 0.0f64;
    if index < bytes.len() {
        if bytes[index] != b'T' && bytes[index] != b' ' && bytes[index] != b't' {
            return None;
        }
        index += 1;
        hour = parse_digits(value, index, 2)?;
        index += 2;
        if index >= bytes.len() || bytes[index] != b':' {
            return None;
        }
        index += 1;
        minute = parse_digits(value, index, 2)?;
        index += 2;
        if index < bytes.len() && bytes[index] == b':' {
            index += 1;
            second = parse_digits(value, index, 2)?;
            index += 2;
            if index < bytes.len() && bytes[index] == b'.' {
                index += 1;
                let frac_start = index;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                if index == frac_start {
                    return None;
                }
                let digits = &value[frac_start..index];
                fraction = digits
                    .parse::<f64>()
                    .ok()?
                    / 10f64.powi(digits.len() as i32);
            }
        }
        if hour > 23 || minute > 59 || second > 60 {
            return None;
        }
    }
    let mut offset_seconds = 0i64;
    if index < bytes.len() {
        match bytes[index] {
            b'Z' | b'z' => {
                index += 1;
            }
            b'+' | b'-' => {
                let sign = if bytes[index] == b'+' { 1 } else { -1 };
                index += 1;
                let offset_hour = parse_digits(value, index, 2)?;
                index += 2;
                if index < bytes.len() && bytes[index] == b':' {
                    index += 1;
                }
                let offset_minute = parse_digits(value, index, 2)?;
                index += 2;
                offset_seconds = sign * (offset_hour * 3600 + offset_minute * 60);
            }
            _ => return None,
        }
    }
    if index != bytes.len() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86400 + hour * 3600 + minute * 60 + second - offset_seconds;
    Some(seconds as f64 + fraction)
}

fn extract_at(lines: &[&str], key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    for (index, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix(&prefix) else {
            continue;
        };
        if !rest.trim().is_empty() {
            continue;
        }
        for candidate in &lines[index + 1..] {
            if candidate.is_empty()
                || !candidate.chars().next().is_some_and(char::is_whitespace)
            {
                break;
            }
            let trimmed = candidate.trim_start();
            if let Some(rest) = trimmed.strip_prefix("at:") {
                let rest = rest.trim_start();
                if let Some(quoted) = rest.strip_prefix('"') {
                    if let Some(end) = quoted.find('"') {
                        return Some(quoted[..end].to_string());
                    }
                }
            }
        }
    }
    None
}

fn py_repr(value: &str) -> String {
    let mut out = String::from("'");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('\'');
    out
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            if !message.is_empty() {
                eprintln!("{message}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let root = repo_root()?;
    let docs_dir = root.join("docs");
    let mut docs = Vec::new();
    let entries = fs::read_dir(&docs_dir)
        .map_err(|e| format!("verify-okf: {} を読めません: {e}", docs_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("verify-okf: {e}"))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
            docs.push(path);
        }
    }
    docs.sort();

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for path in &docs {
        let rel = path
            .strip_prefix(&root)
            .map(Path::display)
            .unwrap_or_else(|_| path.display())
            .to_string();
        let text = fs::read_to_string(path)
            .map_err(|e| format!("verify-okf: {rel} を読めません: {e}"))?;
        let lines: Vec<&str> = text.lines().collect();
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
        if name == "index.md" || name == "log.md" {
            if lines.first().is_some_and(|line| line.trim() == "---") {
                errors.push(format!("{rel}: 予約ファイルにフロントマターがある"));
            }
            let h1 = lines.iter().filter(|line| line.starts_with("# ")).count();
            if h1 != 1 {
                errors.push(format!(
                    "{rel}: 見出し `# ` は 1 つだけにする（今は {h1} 個）"
                ));
            }
            continue;
        }
        if lines.first().is_none_or(|line| line.trim() != "---") {
            errors.push(format!("{rel}: フロントマター（---）が無い"));
            continue;
        }
        let Some(end) = lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, line)| line.trim() == "---")
            .map(|(index, _)| index)
        else {
            errors.push(format!("{rel}: フロントマターが閉じていない"));
            continue;
        };
        let mut keys = BTreeMap::new();
        for line in &lines[1..end] {
            if line.trim().is_empty()
                || line.starts_with(' ')
                || line.starts_with('-')
                || line.starts_with('\t')
            {
                continue;
            }
            let Some((key, value)) = line.split_once(':') else {
                errors.push(format!(
                    "{rel}: フロントマターの行が `key: value` 形式でない: {}",
                    py_repr(line)
                ));
                continue;
            };
            keys.insert(key.trim().to_string(), value.trim().to_string());
        }
        if !keys.contains_key("type") {
            errors.push(format!("{rel}: 必須キー `type` が無い"));
        }
        for recommended in ["title", "description"] {
            if !keys.contains_key(recommended) {
                warnings.push(format!("{rel}: 推奨キー `{recommended}` が無い"));
            }
        }
        let generated = extract_at(&lines, "generated").and_then(|v| parse_iso_datetime(&v));
        let verified = extract_at(&lines, "verified").and_then(|v| parse_iso_datetime(&v));
        if let (Some(generated), Some(verified)) = (generated, verified) {
            if verified < generated {
                warnings.push(format!("{rel}: verified.at が generated.at より古い"));
            }
        }
        let stale_raw = keys
            .get("stale_after")
            .map(|value| value.trim().trim_matches('"'))
            .unwrap_or("");
        if let Some(stale) = parse_iso_datetime(stale_raw) {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_secs_f64())
                .unwrap_or(0.0);
            if now > stale {
                warnings.push(format!(
                    "{rel}: stale_after（{stale_raw}）を過ぎている。内容を再確認する"
                ));
            }
        }
    }

    for warning in &warnings {
        eprintln!("verify-okf: 警告: {warning}");
    }
    if !errors.is_empty() {
        for error in &errors {
            eprintln!("verify-okf: {error}");
        }
        return Err(String::new());
    }
    println!("verify-okf: ok ({} docs)", docs.len());
    Ok(())
}
