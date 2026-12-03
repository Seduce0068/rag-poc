#!/usr/bin/env bash
# ローカル検証をまとめて実行する（CI と同じ順序 + ローカル専用の追加分）。
#
# 目的: `cargo clippy ... | grep ...` のようにパイプすると終了コードが後段のものになり、
#       失敗を見落とす。このスクリプトは `set -euo pipefail` で 1 つでも失敗したら止まる。
#
# 使い方:
#   bash scripts/verify-all.sh              # すべて実行
#   SKIP_E2E=1 bash scripts/verify-all.sh   # Qdrant が無い環境向け
set -euo pipefail

case "${1:-}" in
  -h | --help)
    cat <<'USAGE'
使い方: bash scripts/verify-all.sh

fmt / build / test / clippy / rustdoc / markdownlint / shellcheck / ci-smoke /
docs drift / e2e / secrets を順に実行し、1 つでも失敗したら止まる。
オプションは無い（環境変数 SKIP_E2E=1 で e2e を飛ばせる）。
USAGE
    exit 0
    ;;
esac

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 1
cd "$REPO_ROOT" || exit 1

MANIFEST=ragcore/Cargo.toml
# shellcheck source=scripts/lib-bin.sh
. scripts/lib-bin.sh
resolve_ragcore_bin "$REPO_ROOT"

step() { printf '\n=== %s ===\n' "$*"; }

step 'fmt'
cargo fmt --manifest-path "$MANIFEST" -- --check

step 'build'
cargo build --manifest-path "$MANIFEST" --locked

step 'test'
cargo test --manifest-path "$MANIFEST" --locked

step 'clippy'
cargo clippy --manifest-path "$MANIFEST" --all-targets --locked -- -D warnings

step 'rustdoc'
RUSTDOCFLAGS="-D warnings" cargo doc --manifest-path "$MANIFEST" --no-deps --locked --quiet

step 'markdownlint'
npx -y markdownlint-cli2@0.18.1 README.md CONTRIBUTING.md SECURITY.md PENDING.md CHANGELOG.md \
  todo.md ragcore/README.md docs/*.md

step 'shellcheck'
if command -v shellcheck >/dev/null 2>&1; then
  shellcheck -f gcc scripts/*.sh
else
  echo 'skip: shellcheck 未導入'
fi

step 'ci-smoke'
BIN="$BIN" bash scripts/ci-smoke.sh

step 'docs drift'
bash scripts/verify-cli-docs.sh
bash scripts/verify-env-docs.sh
bash scripts/verify-docs-surface.sh
bash scripts/verify-checks.sh
bash scripts/verify-script-paths.sh

if [ "${SKIP_E2E:-0}" != "1" ]; then
  step 'e2e-local'
  bash scripts/e2e-local.sh
else
  printf '\n=== e2e-local ===\nskip: SKIP_E2E=1\n'
fi

step 'secrets'
if command -v betterleaks >/dev/null 2>&1; then
  betterleaks git
else
  echo 'skip: betterleaks 未導入'
fi

printf '\nverify-all: ok\n'
