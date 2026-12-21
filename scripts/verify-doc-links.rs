//! Markdown の相対リンクとアンカーを検査する。

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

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
            return Err("verify-doc-links: リポジトリルートが見つかりません".to_string());
        }
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn extract_links(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut links = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let Some(open_rel) = text[index..].find('[') else {
            break;
        };
        let open = index + open_rel;
        let Some(close_rel) = text[open + 1..].find(']') else {
            break;
        };
        let close = open + 1 + close_rel;
        if close + 1 >= bytes.len() || bytes[close + 1] != b'(' {
            index = open + 1;
            continue;
        }
        let Some(paren_rel) = text[close + 2..].find(')') else {
            break;
        };
        let paren = close + 2 + paren_rel;
        links.push(text[close + 2..paren].trim().to_string());
        index = paren + 1;
    }
    links
}

fn anchors(path: &Path) -> Result<HashSet<String>, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("verify-doc-links: {} を読めません: {e}", path.display()))?;
    let mut result = HashSet::new();
    for line in text.lines() {
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if hashes == 0 || hashes > 6 {
            continue;
        }
        let rest: String = line.chars().skip(hashes).collect();
        if !rest.chars().next().is_some_and(char::is_whitespace) {
            continue;
        }
        let title = rest.trim();
        let slug: String = title
            .chars()
            .filter(|c| {
                c.is_alphanumeric()
                    || *c == '_'
                    || ('\u{3040}'..='\u{30ff}').contains(c)
                    || ('\u{4e00}'..='\u{9fff}').contains(c)
                    || *c == '-'
                    || *c == ' '
            })
            .collect();
        let anchor = slug.trim().to_lowercase().replace(' ', "-");
        result.insert(anchor);
    }
    Ok(result)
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
    let mut targets = Vec::new();
    for rel in [
        "README.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "PENDING.md",
        "CHANGELOG.md",
        "todo.md",
        "ragcore/README.md",
    ] {
        let path = root.join(rel);
        if path.is_file() {
            targets.push(path);
        }
    }
    let docs_dir = root.join("docs");
    let mut docs = Vec::new();
    let entries = fs::read_dir(&docs_dir)
        .map_err(|e| format!("verify-doc-links: {} を読めません: {e}", docs_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("verify-doc-links: {e}"))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
            docs.push(path);
        }
    }
    docs.sort();
    targets.extend(docs);

    let mut missing_files = Vec::new();
    let mut missing_anchors = Vec::new();
    for path in &targets {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("verify-doc-links: {} を読めません: {e}", path.display()))?;
        for target in extract_links(&text) {
            if target.starts_with("http://")
                || target.starts_with("https://")
                || target.starts_with("mailto:")
            {
                continue;
            }
            let (file_part, anchor) = match target.split_once('#') {
                Some((file, anchor)) => (file, anchor),
                None => (target.as_str(), ""),
            };
            let destination = if file_part.is_empty() {
                normalize(path)
            } else {
                let parent = path.parent().unwrap_or_else(|| Path::new(""));
                normalize(&parent.join(file_part))
            };
            let rel = path
                .strip_prefix(&root)
                .map(Path::display)
                .unwrap_or_else(|_| path.display());
            let label = format!("{rel}: {target}");
            if !destination.exists() {
                missing_files.push(label);
                continue;
            }
            if !anchor.is_empty()
                && destination.extension().and_then(|ext| ext.to_str()) == Some("md")
            {
                let heading_set = anchors(&destination)?;
                if !heading_set.contains(anchor) {
                    missing_anchors.push(label);
                }
            }
        }
    }

    if !missing_files.is_empty() || !missing_anchors.is_empty() {
        for label in &missing_files {
            eprintln!("verify-doc-links: リンク切れ: {label}");
        }
        for label in &missing_anchors {
            eprintln!("verify-doc-links: アンカーが無い: {label}");
        }
        return Err(String::new());
    }
    println!("verify-doc-links: ok ({} files)", targets.len());
    Ok(())
}
