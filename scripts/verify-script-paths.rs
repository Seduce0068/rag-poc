//! `$BIN` を使う `.sh` スクリプトのバイナリ解決規約を検査する。

#![forbid(unsafe_code)]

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
            return Err("リポジトリルートが見つかりません".to_string());
        }
    }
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
    let root = repo_root()?;
    let scripts_dir = root.join("scripts");
    let mut paths = Vec::new();
    let entries = fs::read_dir(&scripts_dir)
        .map_err(|e| format!("verify-script-paths: {} を読めません: {e}", scripts_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("verify-script-paths: {e}"))?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("sh") {
            paths.push(path);
        }
    }
    paths.sort();

    let mut violations = Vec::new();
    let mut checked = 0usize;
    for path in paths {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("verify-script-paths: {} を読めません: {e}", path.display()))?;
        if !text.contains("$BIN") && !text.contains("${BIN") {
            continue;
        }
        checked += 1;
        let head = text
            .lines()
            .take(20)
            .collect::<Vec<_>>()
            .join("\n");
        let uses_lib = text.contains("lib-bin.sh");
        let declared = head.contains("release-only:");
        if !uses_lib && !declared {
            let rel = path
                .strip_prefix(&root)
                .map(Path::display)
                .unwrap_or_else(|_| path.display());
            violations.push(rel.to_string());
        }
    }

    if !violations.is_empty() {
        return Err(format!(
            "verify-script-paths: バイナリ解決の規約違反（lib-bin.sh を source するか `# release-only:` で理由を書く）: {}",
            violations.join(", ")
        ));
    }
    println!("verify-script-paths: ok ({checked} scripts)");
    Ok(())
}
