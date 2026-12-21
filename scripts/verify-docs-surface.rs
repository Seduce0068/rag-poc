//! docs と実装の面（doctor の検査名 / error_code）のドリフトを検出する。

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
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
            return Err("verify-docs-surface: リポジトリルートが見つかりません".to_string());
        }
    }
}

fn skip_ws(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn extract_doctor_checks(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut names = BTreeSet::new();
    let mut cursor = 0usize;
    while let Some(rel) = text[cursor..].find("make_check(") {
        let start = cursor + rel + "make_check(".len();
        let mut index = skip_ws(bytes, start);
        if index < bytes.len() && bytes[index] == b'"' {
            index += 1;
            let name_start = index;
            while index < bytes.len()
                && (bytes[index].is_ascii_lowercase() || bytes[index] == b'_')
            {
                index += 1;
            }
            if index > name_start && index < bytes.len() && bytes[index] == b'"' {
                names.insert(text[name_start..index].to_string());
            }
        }
        cursor = start;
    }
    names.into_iter().collect()
}

fn extract_error_codes(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut codes = BTreeSet::new();
    let mut cursor = 0usize;
    while let Some(rel) = text[cursor..].find("ErrorKind::") {
        let mut index = cursor + rel + "ErrorKind::".len();
        let ident_start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
        {
            index += 1;
        }
        if index == ident_start {
            cursor = ident_start;
            continue;
        }
        index = skip_ws(bytes, index);
        if !text[index..].starts_with("=>") {
            cursor = index;
            continue;
        }
        index += 2;
        index = skip_ws(bytes, index);
        if index >= bytes.len() || bytes[index] != b'"' {
            cursor = index;
            continue;
        }
        index += 1;
        let code_start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_lowercase() || bytes[index] == b'_')
        {
            index += 1;
        }
        if index > code_start && index < bytes.len() && bytes[index] == b'"' {
            codes.insert(text[code_start..index].to_string());
        }
        cursor = index;
    }
    codes.into_iter().collect()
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

fn read_text(path: &Path, label: &str) -> Result<String, String> {
    fs::read_to_string(path)
        .map_err(|e| format!("verify-docs-surface: {label} を読めません: {e}"))
}

fn run() -> Result<(), String> {
    let root = repo_root()?;
    let src_dir = env::var_os("SRC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("ragcore/src"));
    let docs_path = env::var_os("DOCS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("docs/reference.md"));
    let docs = read_text(&docs_path, "docs")?;
    let mut status = 0;

    let doctor_path = if src_dir.join("doctor/mod.rs").is_file() {
        src_dir.join("doctor/mod.rs")
    } else {
        src_dir.join("doctor.rs")
    };
    let doctor = read_text(&doctor_path, "doctor")?;
    let check_names = extract_doctor_checks(&doctor);
    let missing: Vec<String> = check_names
        .iter()
        .filter(|name| !docs.contains(&format!("| `{name}` |")))
        .cloned()
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "verify-docs-surface: doctor の検査名が docs に無い: {}",
            missing.join(", ")
        );
        status = 1;
    }

    let gate = read_text(&src_dir.join("gate.rs"), "gate.rs")?;
    let codes = extract_error_codes(&gate);
    let missing_codes: Vec<String> = codes
        .iter()
        .filter(|code| !docs.contains(&format!("`{code}`")))
        .cloned()
        .collect();
    if !missing_codes.is_empty() {
        eprintln!(
            "verify-docs-surface: error_code が docs に無い: {}",
            missing_codes.join(", ")
        );
        status = 1;
    }

    let crate_readme = docs_path
        .parent()
        .and_then(Path::parent)
        .map(|parent| parent.join("ragcore/README.md"));
    if let Some(crate_readme) = crate_readme {
        if crate_readme.is_file() {
            let crate_text = read_text(&crate_readme, "ragcore/README.md")?;
            let mut modules = Vec::new();
            let entries = fs::read_dir(&src_dir)
                .map_err(|e| format!("verify-docs-surface: {} を読めません: {e}", src_dir.display()))?;
            for entry in entries {
                let entry = entry.map_err(|e| format!("verify-docs-surface: {e}"))?;
                let path = entry.path();
                if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                        modules.push(name.to_string());
                    }
                }
            }
            modules.sort();
            let missing_modules: Vec<String> = modules
                .into_iter()
                .filter(|name| !crate_text.contains(&format!("`{name}`")))
                .collect();
            if !missing_modules.is_empty() {
                eprintln!(
                    "verify-docs-surface: ragcore/README.md のモジュール表に無い: {}",
                    missing_modules.join(", ")
                );
                status = 1;
            }
        }
    }

    if status == 0 {
        println!(
            "verify-docs-surface: ok ({} doctor checks, {} error codes)",
            check_names.len(),
            codes.len()
        );
    }
    if status == 0 {
        Ok(())
    } else {
        Err(String::new())
    }
}
