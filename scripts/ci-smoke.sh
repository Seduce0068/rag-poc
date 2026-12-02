#!/usr/bin/env bash
# リポジトリ直下から実行する煙テスト。CI とローカルで同一のコマンド列を使う。
set -euo pipefail
cd "$(dirname "$0")/.."

BIN=ragcore/target/debug/ragcore
WORK="$(mktemp -d)"
# 失敗しても一時ファイルを残さない。
trap 'rm -rf "$WORK"' EXIT

cargo fmt --manifest-path ragcore/Cargo.toml -- --check
cargo build --manifest-path ragcore/Cargo.toml --locked
# 単体・統合テストも煙テストの一部として実行する（ゲートの穴を塞ぐ）。
cargo test --manifest-path ragcore/Cargo.toml --locked

"$BIN" --help
for sub in ingest query evaluate doctor init gen-qrels; do
  "$BIN" "$sub" --help >/dev/null
done

RAG_PRESET=gemini "$BIN" init --preset gemini --output "$WORK/ci.env"
grep -q 'RAG_PRESET=gemini' "$WORK/ci.env"

# op モードは終了コードだけでなく値も確認する。
cosine="$(echo '{"op":"cosine","a":[1.0],"b":[1.0]}' | "$BIN")"
[ "$cosine" = "1.0" ] || { echo "cosine unexpected: $cosine" >&2; exit 1; }

gate="$(echo '{"op":"check_eval_results","paths":["eval-results-baseline.json","eval-results-ruri-subset.json"]}' | "$BIN")"
case "$gate" in
  *'"ok":true'*) ;;
  *) echo "check_eval_results unexpected: $gate" >&2; exit 1 ;;
esac

echo 'ci-smoke: ok'
