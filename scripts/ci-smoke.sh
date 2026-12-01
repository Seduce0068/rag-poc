#!/usr/bin/env bash
# リポジトリ直下から実行する煙テスト。CI とローカルで同一のコマンド列を使う。
set -euo pipefail
cd "$(dirname "$0")/.."

BIN=ragcore/target/debug/ragcore

cargo fmt --manifest-path ragcore/Cargo.toml -- --check
cargo build --manifest-path ragcore/Cargo.toml --locked
"$BIN" --help
"$BIN" ingest --help
"$BIN" query --help
"$BIN" evaluate --help
"$BIN" doctor --help
"$BIN" init --help
"$BIN" gen-qrels --help

# 再実行しても通るよう、生成物を先に消す。
rm -f /tmp/ragcore-ci.env
RAG_PRESET=gemini "$BIN" init --preset gemini --output /tmp/ragcore-ci.env
grep -q 'RAG_PRESET=gemini' /tmp/ragcore-ci.env

echo '{"op":"cosine","a":[1.0],"b":[1.0]}' | "$BIN"
echo '{"op":"check_eval_results","paths":["eval-results-baseline.json","eval-results-ruri-subset.json"]}' | "$BIN"
