#!/usr/bin/env bash
# リリース前チェック。タグを打つ前に実行する。
#
# 確認内容:
#   1. 作業ツリーがクリーン
#   2. ragcore/Cargo.toml の version と CHANGELOG の見出しが一致
#   3. rust-toolchain.toml と Cargo.toml の rust-version が一致
#   4. クリーンクローンで build / test / clippy / fmt / ci-smoke が通る
#   5. 追跡漏れ（ローカルにしか無い必須ファイル）が無い
set -uo pipefail

fail=0
note() { printf '%s\n' "$*"; }
ng() { printf '[NG] %s\n' "$*" >&2; fail=1; }
ok() { printf '[ok] %s\n' "$*"; }

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT" || ng "cannot enter $REPO_ROOT"

# 1. 作業ツリー
if [ -z "$(git status --porcelain)" ]; then
  ok "working tree is clean"
else
  ng "working tree has uncommitted changes"
fi

# 2. バージョンと CHANGELOG
version=$(sed -n 's/^version = "\(.*\)"/\1/p' ragcore/Cargo.toml | head -1)
if [ -z "$version" ]; then
  ng "cannot read version from ragcore/Cargo.toml"
else
  if grep -qE "^## \[?${version}\]?($| )" CHANGELOG.md; then
    ok "CHANGELOG has an entry for $version"
  elif grep -q '^## \[Unreleased\]' CHANGELOG.md; then
    note "[warn] CHANGELOG は Unreleased のまま（$version の見出しが無い）"
  else
    ng "CHANGELOG has no entry for $version"
  fi
fi

# 3. MSRV の一致
cargo_msrv=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' ragcore/Cargo.toml | head -1)
toolchain=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml | head -1)
if [ "$cargo_msrv" = "$toolchain" ]; then
  ok "MSRV matches rust-toolchain.toml ($cargo_msrv)"
else
  ng "MSRV mismatch: Cargo.toml=$cargo_msrv rust-toolchain.toml=$toolchain"
fi

# 4. クリーンクローン検証
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if git clone -q "$REPO_ROOT" "$work/check"; then
  ok "cloned to a temporary directory"
  cd "$work/check" || exit 1
  if cargo build --manifest-path ragcore/Cargo.toml --locked >/dev/null 2>&1; then
    ok "clean clone: build"
  else
    ng "clean clone: build"
  fi
  if cargo test --manifest-path ragcore/Cargo.toml --locked >/dev/null 2>&1; then
    ok "clean clone: test"
  else
    ng "clean clone: test"
  fi
  if cargo clippy --manifest-path ragcore/Cargo.toml --all-targets --locked -- -D warnings >/dev/null 2>&1; then
    ok "clean clone: clippy"
  else
    ng "clean clone: clippy"
  fi
  if cargo fmt --manifest-path ragcore/Cargo.toml -- --check >/dev/null 2>&1; then
    ok "clean clone: fmt"
  else
    ng "clean clone: fmt"
  fi
  if bash scripts/ci-smoke.sh >/dev/null 2>&1; then
    ok "clean clone: ci-smoke"
  else
    ng "clean clone: ci-smoke"
  fi
else
  ng "git clone failed"
fi

if [ "$fail" -eq 0 ]; then
  note "release-check: ok"
else
  note "release-check: 問題あり" >&2
  exit 1
fi
