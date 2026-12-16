#!/usr/bin/env bash
# リポジトリ直下から実行する煙テスト。CI とローカルで同一のコマンド列を使う。
set -euo pipefail
cd "$(dirname "$0")/.."

# ci-smoke は CI の gates ジョブ（debug ビルド）で走る前提。release を要求しない。
# shellcheck source=scripts/lib-bin.sh
. scripts/lib-bin.sh
REPO_ROOT_REL="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
resolve_ragcore_bin "$REPO_ROOT_REL"
# 開発者シェルに残った設定でローカルだけ落ちないよう、外部依存の env を外す。
unset RAG_CLOUD_ENABLED RAG_CLOUD_CHAT_ENABLED RAG_CLOUD_BASE_URL \
  RAG_CLOUD_EMBED_MODEL RAG_CLOUD_EMBED_DIMENSION RAG_CLOUD_MODEL \
  RAG_ALLOW_REMOTE_ENDPOINTS RAG_ALLOWED_ENDPOINT_HOSTS RAG_ALLOW_EXTERNAL_CORPUS \
  OPENCODE_API_KEY OPENCODE_GO_API_KEY RAG_CHAT_SESSION_ID RAG_KEYWORD_NGRAM \
  RAG_INGEST_PRUNE RAG_INGEST_CHECKPOINT RAG_EVAL_REPEAT 2>/dev/null || true
WORK="$(mktemp -d)"
# 失敗しても一時ファイルを残さない。
trap 'rm -rf "$WORK"' EXIT

cargo fmt --manifest-path ragcore/Cargo.toml -- --check
cargo build --manifest-path ragcore/Cargo.toml --locked
# 単体・統合テストも煙テストの一部として実行する（ゲートの穴を塞ぐ）。
cargo test --manifest-path ragcore/Cargo.toml --locked

"$BIN" --help
for sub in ingest query evaluate doctor init gen-qrels compare stats config; do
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

# 公開 API の rustdoc が壊れていないか（リンク切れ・未文書化）。
if RUSTDOCFLAGS="-D warnings" cargo doc --manifest-path ragcore/Cargo.toml --no-deps --locked --quiet >/dev/null 2>&1; then
  echo 'ci-smoke: rustdoc ok'
else
  echo 'ci-smoke: rustdoc failed' >&2
  exit 1
fi

# stdin JSON op モードの全 11 種が応答するか（後方互換インターフェースの退行検出）。
op_cases=(
  '{"op":"chunk","text":"# H\n本文","chunk_size":50,"overlap":5}'
  '{"op":"cosine","a":[1,0],"b":[1,0]}'
  '{"op":"cosine_batch","pairs":[[[1,0],[1,0]]]}'
  '{"op":"distribution","scores":[1,2]}'
  '{"op":"recall","relevant":["a"],"retrieved":["a"],"k":1}'
  '{"op":"ndcg","relevant":["a"],"retrieved":["a"],"k":1}'
  '{"op":"latency","samples":[0.1]}'
  '{"op":"fingerprint","paths":[{"path":"a","content":"b"}]}'
  '{"op":"point_id","source":"a","chunk_index":0}'
  '{"op":"rrf_fuse","rankings":[["a"]],"top_k":1}'
  '{"op":"check_eval_results","paths":[]}'
)
for case in "${op_cases[@]}"; do
  if ! printf '%s\n' "$case" | "$BIN" >/dev/null 2>&1; then
    echo "ci-smoke: op mode failed for: $case" >&2
    exit 1
  fi
done
echo 'ci-smoke: op mode ok'

# ドキュメント中のコピペ例がシェルとして壊れていないか（`VAR=<...>` はリダイレクト記号）。
if grep -nE '^\s*(export\s+)?[A-Z_]+=<[^>]*>' README.md docs/*.md 2>/dev/null | grep -v 'SET_ME>"' ; then
  echo 'ci-smoke: shell examples must quote angle-bracket placeholders' >&2
  exit 1
fi
echo 'ci-smoke: shell examples ok'

# docs と CLI のフラグが一致しているか（幽霊フラグ・未記載フラグの検出）。
# ci-smoke が使っている binary をそのまま渡す（release 固定だと debug しか無い CI で skip される）。
# docs の OKF フロントマター。
bash scripts/verify-okf.sh

# Markdown の相対リンクとアンカー（ネットワーク不要）。
bash scripts/verify-doc-links.sh

# CLI の異常系をまとめて叩く（panic と未分類エラーの検出）。
bash scripts/fuzz-cli.sh

BIN="$BIN" bash scripts/verify-cli-docs.sh

# 環境変数のドリフト検出（docs と実装の両方向）。
bash scripts/verify-env-docs.sh

# docs と実装の「面」（doctor の検査名 / error_code）のドリフト検出。
bash scripts/verify-docs-surface.sh

# スクリプトの静的検査（shellcheck がある場合だけ。無い環境では黙って飛ばす）。
if command -v shellcheck >/dev/null 2>&1; then
  if shellcheck -f gcc scripts/*.sh; then
    echo 'ci-smoke: shellcheck ok'
  else
    echo 'ci-smoke: shellcheck failed' >&2
    exit 1
  fi
else
  echo 'ci-smoke: shellcheck skipped (not installed)'
fi

# 検査スクリプト自身が壊れた docs を検出できるか（mutation テスト）。
BIN="$BIN" bash scripts/verify-checks.sh

# バイナリ解決の規約（release 固定で CI が落ちる事故の再発防止）。
bash scripts/verify-script-paths.sh

echo 'ci-smoke: ok'

# スクリプト自体の構文検査（実行はしない）。
for script in scripts/*.sh; do
  bash -n "$script"
done
echo 'ci-smoke: script syntax ok'
