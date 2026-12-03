#!/usr/bin/env bash
# 検査スクリプト自身が「壊れた状態」を検出できるかを確かめる（mutation テスト）。
#
# 「検査を入れたが効いていない」を何度も経験したため、docs をわざと壊した一時コピーで
# 各検査を走らせ、**失敗すること**を確認する。ワークツリーは変更しない。
#
# 使い方: bash scripts/verify-checks.sh
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 1
cd "$REPO_ROOT" || exit 1

# verify-cli-docs が使うバイナリ。CI は debug しかビルドしないので debug → release の順に探す。
if [ -z "${BIN:-}" ]; then
  for candidate in "$REPO_ROOT/ragcore/target/debug/ragcore" "$REPO_ROOT/ragcore/target/release/ragcore"; do
    if [ -x "$candidate" ]; then BIN="$candidate"; break; fi
  done
fi
export BIN="${BIN:-$REPO_ROOT/ragcore/target/debug/ragcore}"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

fail=0

expect_fail() {
  local label="$1"
  shift
  if "$@" >"$WORK/out.log" 2>&1; then
    echo "[NG] $label: 壊れた docs なのに成功した" >&2
    tail -2 "$WORK/out.log" >&2
    fail=1
  else
    echo "[ok] $label: 検出した"
  fi
}

expect_ok() {
  local label="$1"
  shift
  if "$@" >"$WORK/out.log" 2>&1; then
    echo "[ok] $label: 正常な docs で成功"
  else
    echo "[NG] $label: 正常な docs なのに失敗した" >&2
    tail -2 "$WORK/out.log" >&2
    fail=1
  fi
}

# 1. 幽霊フラグ（docs にだけ存在するフラグ）。
cp docs/reference.md "$WORK/docs.md"
cat >> "$WORK/docs.md" <<'MARKDOWN'

| `--ghost-flag-xyz F` | 存在しない |
MARKDOWN
expect_fail 'verify-cli-docs (ghost flag)' \
  env DOCS="$WORK/docs.md" bash scripts/verify-cli-docs.sh

# 2. 環境変数の幽霊（docs にだけ存在する変数）。
cp docs/reference.md "$WORK/docs-env.md"
cat >> "$WORK/docs-env.md" <<'MARKDOWN'

`RAG_GHOST_VAR_XYZ` を設定する。
MARKDOWN
expect_fail 'verify-env-docs (ghost env var)' \
  env DOCS="$WORK/docs-env.md" bash scripts/verify-env-docs.sh

# 3. doctor の検査名が docs から消える。
python3 - "$REPO_ROOT/docs/reference.md" "$WORK/docs-surface.md" <<'PY'
import pathlib, sys
src, dst = sys.argv[1], sys.argv[2]
text = pathlib.Path(src).read_text(encoding="utf-8")
# doctor の検査名（ckpt など）を docs から消す。
text = text.replace("qrels_sources", "qrels_sources_removed")
pathlib.Path(dst).write_text(text, encoding="utf-8")
PY
expect_fail 'verify-docs-surface (removed doctor check)' \
  env DOCS="$WORK/docs-surface.md" bash scripts/verify-docs-surface.sh

# 4. 正常な docs では成功する（検査が常時失敗する壊れ方をしていないこと）。
expect_ok 'verify-cli-docs (clean)' bash scripts/verify-cli-docs.sh
expect_ok 'verify-env-docs (clean)' bash scripts/verify-env-docs.sh
expect_ok 'verify-docs-surface (clean)' bash scripts/verify-docs-surface.sh

if [ "$fail" -ne 0 ]; then
  echo 'verify-checks: NG' >&2
  exit 1
fi
echo 'verify-checks: ok'
