//! docs と CLI `--help` のドリフトを両方向で検出する。

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const SUBCOMMANDS: [&str; 9] = [
    "ingest",
    "query",
    "evaluate",
    "compare",
    "gen-qrels",
    "doctor",
    "init",
    "config",
    "stats",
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
            return Err("verify-cli-docs: リポジトリルートが見つかりません".to_string());
        }
    }
}

fn is_executable(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

fn resolve_ragcore_bin(root: &Path) -> Result<PathBuf, String> {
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

fn run_output(bin: &Path, args: &[String]) -> Result<(String, String), String> {
    let output = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| format!("verify-cli-docs: {} を実行できません: {e}", bin.display()))?;
    Ok((
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
    ))
}

fn scan_flags(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    let mut flags = BTreeSet::new();
    let mut index = 0usize;
    while index + 3 < bytes.len() {
        if bytes[index] == b'-'
            && bytes[index + 1] == b'-'
            && bytes[index + 2].is_ascii_lowercase()
        {
            let mut end = index + 3;
            while end < bytes.len()
                && (bytes[end].is_ascii_lowercase() || bytes[end] == b'-')
            {
                end += 1;
            }
            if end >= index + 4 {
                flags.insert(text[index..end].to_string());
            }
            index = end.max(index + 3);
        } else {
            index += 1;
        }
    }
    flags
}

fn doc_flags(docs: &str) -> BTreeSet<String> {
    let bytes = docs.as_bytes();
    let mut flags = BTreeSet::new();
    let mut cursor = 0usize;
    while let Some(rel) = docs[cursor..].find('`') {
        let open = cursor + rel;
        let start = open + 1;
        if start + 3 < bytes.len()
            && bytes[start] == b'-'
            && bytes[start + 1] == b'-'
            && bytes[start + 2].is_ascii_lowercase()
        {
            let mut end = start + 3;
            while end < bytes.len() && (bytes[end].is_ascii_lowercase() || bytes[end] == b'-') {
                end += 1;
            }
            if end >= start + 4 {
                flags.insert(docs[start..end].to_string());
            }
        }
        cursor = start;
    }
    flags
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
    let bin = resolve_ragcore_bin(&root)?;
    if !is_executable(&bin) {
        return Err(format!(
            "verify-cli-docs: {} not found (build first: cargo build --release)",
            bin.display()
        ));
    }
    let docs_path = env::var_os("DOCS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("docs/reference.md"));
    if !docs_path.is_file() {
        return Err(format!("verify-cli-docs: {} not found", docs_path.display()));
    }
    let docs = fs::read_to_string(&docs_path)
        .map_err(|e| format!("verify-cli-docs: {} を読めません: {e}", docs_path.display()))?;
    let mut doc_flags = doc_flags(&docs);

    let (top, _) = run_output(&bin, &["--help".to_string()])?;
    let mut help_flags = scan_flags(&top);
    for sub in SUBCOMMANDS {
        let (out, _) = run_output(&bin, &[sub.to_string(), "--help".to_string()])?;
        help_flags.extend(scan_flags(&out));
    }
    help_flags.remove("--help");
    doc_flags.remove("--help");

    let missing_in_help: Vec<String> = doc_flags.difference(&help_flags).cloned().collect();
    let missing_in_docs: Vec<String> = help_flags.difference(&doc_flags).cloned().collect();
    let mut status = 0;
    if !missing_in_help.is_empty() {
        eprintln!(
            "verify-cli-docs: docs にあるが --help に無い: {}",
            missing_in_help.join(", ")
        );
        status = 1;
    }
    if !missing_in_docs.is_empty() {
        eprintln!(
            "verify-cli-docs: --help にあるが docs に無い: {}",
            missing_in_docs.join(", ")
        );
        status = 1;
    }

    let mut missing_help = Vec::new();
    for sub in SUBCOMMANDS {
        let (out, _) = run_output(&bin, &[sub.to_string(), "--help".to_string()])?;
        let lines: Vec<&str> = out.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let stripped = line.trim();
            if !stripped.starts_with("--") || !stripped.contains('<') {
                continue;
            }
            let same_line = stripped
                .split_once('>')
                .map(|(_, rest)| rest)
                .unwrap_or("");
            if !same_line.trim().is_empty() {
                continue;
            }
            let following = lines.get(index + 1).map(|line| line.trim()).unwrap_or("");
            if following.is_empty()
                || following.starts_with("--")
                || following.starts_with('[')
            {
                missing_help.push(format!("{sub} {stripped}"));
            }
        }
    }
    if !missing_help.is_empty() {
        eprintln!(
            "verify-cli-docs: --help に説明が無い引数: {}",
            missing_help.join("; ")
        );
        status = 1;
    }

    let mut missing_values = BTreeSet::new();
    for sub in SUBCOMMANDS {
        for flag in ["--format", "--mode"] {
            let mut args = vec![sub.to_string()];
            match sub {
                "query" => args.push("dummy question".to_string()),
                "evaluate" => {
                    args.push("--qrels".to_string());
                    args.push("/nonexistent.json".to_string());
                }
                "compare" => {
                    args.push("--left".to_string());
                    args.push("/nonexistent.json".to_string());
                    args.push("--right".to_string());
                    args.push("/nonexistent.json".to_string());
                }
                "ingest" => {
                    args.push("--corpus-dir".to_string());
                    args.push("/nonexistent-dir".to_string());
                }
                _ => {}
            }
            args.push(flag.to_string());
            args.push("bogus".to_string());
            let (stdout, stderr) = run_output(&bin, &args)?;
            let text = format!("{stderr}{stdout}");
            if !text.contains("unknown ") || !text.contains("use ") {
                continue;
            }
            let Some((_, tail)) = text.split_once("use ") else {
                continue;
            };
            let tail = tail.split('"').next().unwrap_or("");
            if !tail.contains('|') {
                continue;
            }
            for value in tail.split('|') {
                let value = value.trim();
                if !value.is_empty() && !docs.contains(value) {
                    missing_values.insert(format!("{sub} {flag} {value}"));
                }
            }
        }
    }
    if !missing_values.is_empty() {
        eprintln!(
            "verify-cli-docs: docs に無い許容値: {}",
            missing_values.into_iter().collect::<Vec<_>>().join("; ")
        );
        status = 1;
    }

    if status == 0 {
        println!(
            "verify-cli-docs: ok ({} flags, {} subcommands)",
            help_flags.len(),
            SUBCOMMANDS.len()
        );
        Ok(())
    } else {
        Err(String::new())
    }
}
