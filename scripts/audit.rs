//! 依存の既知脆弱性を `cargo audit` で確認する。

#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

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
            return Err("audit: リポジトリルートが見つかりません".to_string());
        }
    }
}

const NO_CARGO: &str = "cargo が見つかりません（Rust ツールチェーンが未導入です）。\n\n  https://rustup.rs/ の手順で rustup を入れ、cargo を使えるようにしてください。\n";
const NO_AUDIT: &str = "cargo-audit が未導入です。次のいずれかで導入してください。\n\n  cargo install cargo-audit --locked\n  # もしくは CI（rust-gates の audit）に任せ、ローカルでは実行しない\n\n導入後の実行: bash scripts/audit.sh\n";

fn main() -> ExitCode {
    let root = match repo_root() {
        Ok(root) => root,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(1);
        }
    };
    if Command::new("cargo")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_err()
    {
        print!("{NO_CARGO}");
        return ExitCode::from(2);
    }
    if !Command::new("cargo")
        .args(["audit", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
    {
        print!("{NO_AUDIT}");
        return ExitCode::from(2);
    }
    match Command::new("cargo")
        .arg("audit")
        .current_dir(root.join("ragcore"))
        .status()
    {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1) as u8),
        Err(error) => {
            eprintln!("audit: cargo audit を実行できません: {error}");
            ExitCode::from(1)
        }
    }
}
