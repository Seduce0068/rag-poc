//! docs の環境変数と実装が読む環境変数のドリフトを両方向で検出する。

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const OS_VARS: [&str; 5] = [
    "HOME",
    "USERPROFILE",
    "PATH",
    "CARGO_MANIFEST_DIR",
    "CARGO_PKG_VERSION",
];
const ALIAS_EXEMPT: [&str; 4] = [
    "OPENCODE_API_KEY",
    "OPENCODE_GO_API_KEY",
    "QDRANT_URL",
    "LLAMA_SERVER_URL",
];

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
            return Err("verify-env-docs: リポジトリルートが見つかりません".to_string());
        }
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        fs::read_dir(dir).map_err(|e| format!("verify-env-docs: {} を読めません: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("verify-env-docs: {e}"))?;
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn skip_ws(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn read_env_name(bytes: &[u8], index: &mut usize) -> Option<String> {
    let quote = *index;
    if quote >= bytes.len() || bytes[quote] != b'"' {
        return None;
    }
    let mut cursor = quote + 1;
    let start = cursor;
    if cursor >= bytes.len() || !bytes[cursor].is_ascii_uppercase() {
        return None;
    }
    cursor += 1;
    while cursor < bytes.len() && (bytes[cursor].is_ascii_uppercase() || bytes[cursor].is_ascii_digit() || bytes[cursor] == b'_') {
        cursor += 1;
    }
    if cursor - start < 3 || cursor >= bytes.len() || bytes[cursor] != b'"' {
        return None;
    }
    let name = String::from_utf8_lossy(&bytes[start..cursor]).to_string();
    *index = cursor + 1;
    Some(name)
}

fn extract_read_vars(code: &str) -> BTreeSet<String> {
    let bytes = code.as_bytes();
    let mut vars = BTreeSet::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let Some(rel) = code[cursor..].find("env") else {
            break;
        };
        let start = cursor + rel;
        let boundary = start == 0
            || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        if !boundary {
            cursor = start + 3;
            continue;
        }
        let mut index = start + 3;
        while index < bytes.len()
            && (bytes[index].is_ascii_lowercase()
                || bytes[index].is_ascii_digit()
                || bytes[index] == b'_')
        {
            index += 1;
        }
        let suffix = &code[start + 3..index];
        if suffix.ends_with("_with_alias") {
            let mut arg_index = skip_ws(bytes, index);
            if arg_index < bytes.len() && bytes[arg_index] == b'(' {
                arg_index = skip_ws(bytes, arg_index + 1);
                if let Some(first) = read_env_name(bytes, &mut arg_index) {
                    arg_index = skip_ws(bytes, arg_index);
                    if arg_index < bytes.len() && bytes[arg_index] == b',' {
                        arg_index = skip_ws(bytes, arg_index + 1);
                        if let Some(second) = read_env_name(bytes, &mut arg_index) {
                            vars.insert(first);
                            vars.insert(second);
                        }
                    }
                }
            }
        }
        let mut arg_index = skip_ws(bytes, index);
        if arg_index < bytes.len() && bytes[arg_index] == b'(' {
            arg_index = skip_ws(bytes, arg_index + 1);
            if let Some(name) = read_env_name(bytes, &mut arg_index) {
                vars.insert(name);
                cursor = arg_index;
                continue;
            }
        }
        cursor = start + 3;
    }

    let mut var_cursor = 0usize;
    while let Some(rel) = code[var_cursor..].find("env::var") {
        let mut index = var_cursor + rel + "env::var".len();
        if code[index..].starts_with("_os") {
            index += 3;
        }
        index = skip_ws(bytes, index);
        if index < bytes.len() && bytes[index] == b'(' {
            index = skip_ws(bytes, index + 1);
            if let Some(name) = read_env_name(bytes, &mut index) {
                vars.insert(name);
            }
        }
        var_cursor = index.max(var_cursor + rel + 1);
    }
    for os in OS_VARS {
        vars.remove(os);
    }
    vars
}

fn backtick_spans(text: &str) -> Vec<&str> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = text[cursor..].find('`') {
        let open = cursor + rel;
        let Some(close_rel) = text[open + 1..].find('`') else {
            break;
        };
        let close = open + 1 + close_rel;
        spans.push(&text[open + 1..close]);
        cursor = close + 1;
    }
    spans
}

fn is_upper_var(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_uppercase() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
}

fn readme_var(value: &str) -> bool {
    if value == "QDRANT_URL" {
        return true;
    }
    let patterns: [(&str, bool); 4] = [
        ("RAG_", true),
        ("LLAMA_", false),
        ("OPENCODE_", false),
        ("CHUNK_", false),
    ];
    for (prefix, allow_digit) in patterns {
        if let Some(rest) = value.strip_prefix(prefix) {
            if rest.is_empty() {
                return false;
            }
            let ok = rest.bytes().all(|b| {
                b.is_ascii_uppercase() || b == b'_' || (allow_digit && b.is_ascii_digit())
            });
            if ok {
                return true;
            }
        }
    }
    false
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
    let src_dir = env::var_os("SRC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("ragcore/src"));
    let docs_path = env::var_os("DOCS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("docs/reference.md"));
    if !src_dir.is_dir() {
        return Err(format!("verify-env-docs: {} not found", src_dir.display()));
    }
    if !docs_path.is_file() {
        return Err(format!("verify-env-docs: {} not found", docs_path.display()));
    }

    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files)?;
    files.sort();
    let mut code = String::new();
    for path in files {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("verify-env-docs: {} を読めません: {e}", path.display()))?;
        code.push_str(&text);
        code.push('\n');
    }
    let mut read_vars = extract_read_vars(&code);
    for value in read_vars.clone() {
        if !value.starts_with("RAG_") && !ALIAS_EXEMPT.contains(&value.as_str()) {
            read_vars.insert(format!("RAG_{value}"));
        }
    }

    let docs = fs::read_to_string(&docs_path)
        .map_err(|e| format!("verify-env-docs: {} を読めません: {e}", docs_path.display()))?;
    let mut doc_vars = BTreeSet::new();
    for span in backtick_spans(&docs) {
        if is_upper_var(span) && span.contains('_') && !span.ends_with('_') {
            doc_vars.insert(span.to_string());
        }
    }
    for os in OS_VARS {
        doc_vars.remove(os);
    }
    let alias_missing: Vec<String> = read_vars
        .iter()
        .filter(|value| {
            !value.starts_with("RAG_")
                && !ALIAS_EXEMPT.contains(&value.as_str())
                && !doc_vars.contains(&format!("RAG_{value}"))
        })
        .map(|value| format!("RAG_{value}"))
        .collect();
    let unused: Vec<String> = doc_vars.difference(&read_vars).cloned().collect();
    let undocumented: Vec<String> = read_vars.difference(&doc_vars).cloned().collect();
    let mut status = 0;
    if !unused.is_empty() {
        eprintln!(
            "verify-env-docs: docs にあるが実装が読まない: {}",
            unused.join(", ")
        );
        status = 1;
    }
    if !undocumented.is_empty() {
        eprintln!(
            "verify-env-docs: 実装が読むが docs に無い: {}",
            undocumented.join(", ")
        );
        status = 1;
    }
    if !alias_missing.is_empty() {
        eprintln!(
            "verify-env-docs: 接頭辞なし変数の別名が docs に無い: {}",
            alias_missing.join(", ")
        );
        status = 1;
    }

    let readme_path = docs_path
        .parent()
        .and_then(Path::parent)
        .map(|parent| parent.join("README.md"));
    let readme = readme_path
        .filter(|path| path.is_file())
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default();
    let readme_vars: BTreeSet<String> = backtick_spans(&readme)
        .into_iter()
        .filter(|span| readme_var(span))
        .map(str::to_string)
        .collect();
    let readme_unknown: Vec<String> = readme_vars
        .difference(&read_vars)
        .cloned()
        .collect();
    if !readme_unknown.is_empty() {
        eprintln!(
            "verify-env-docs: README にあるが実装が読まない: {}",
            readme_unknown.join(", ")
        );
        status = 1;
    }
    if status == 0 {
        println!(
            "verify-env-docs: ok ({} vars, README {} vars)",
            read_vars.len(),
            readme_vars.len()
        );
        Ok(())
    } else {
        Err(String::new())
    }
}
