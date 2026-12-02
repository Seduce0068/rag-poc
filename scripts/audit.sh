#!/usr/bin/env bash
# 依存の既知脆弱性を確認する。CI では委譲ワークフローの audit が走るが、
# ローカルでも同じ確認をできるようにする（導入されていなければ案内して終わる）。
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1; then
  cat <<'EOS'
cargo が見つかりません（Rust ツールチェーンが未導入です）。

  https://rustup.rs/ の手順で rustup を入れ、cargo を使えるようにしてください。
EOS
  exit 2
fi

if ! cargo audit --version >/dev/null 2>&1; then
  cat <<'EOS'
cargo-audit が未導入です。次のいずれかで導入してください。

  cargo install cargo-audit --locked
  # もしくは CI（rust-gates の audit）に任せ、ローカルでは実行しない

導入後の実行: bash scripts/audit.sh
EOS
  # 「監査できていない」ことを成功と区別する。
  exit 2
fi

cd ragcore
cargo audit
