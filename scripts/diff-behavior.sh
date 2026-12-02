#!/usr/bin/env bash
# 2 つの ragcore バイナリに同じ入力・同じ環境で CLI を実行し、出力を比較する。
#
# 使い方: bash scripts/diff-behavior.sh <old-bin> <new-bin>
# 用途: リファクタ前後で「観測できる出力」が変わっていないことの確認。
#       数値（時刻・レイテンシ）は正規化して比較する。
# 前提: Qdrant が動いていて、比較用コレクションが投入済みであること（COLLECTION で指定）。
set -uo pipefail

OLD="${1:?usage: diff-behavior.sh <old-bin> <new-bin>}"
NEW="${2:?usage: diff-behavior.sh <old-bin> <new-bin>}"
for bin in "$OLD" "$NEW"; do
  if [ ! -x "$bin" ]; then
    echo "diff-behavior: 実行可能なバイナリではありません: $bin" >&2
    exit 1
  fi
done

COLLECTION="${COLLECTION:-rag_poc_docs}"
WORK="${WORK:-$(mktemp -d)}"
trap 'rm -rf "$WORK"' EXIT

# リポジトリルートは実行ファイルの位置から解決されるため、両方に同じ値を与える
# （片方を別ディレクトリでビルドすると corpus の既定パスが変わって誤差分になる）。
export RAG_REPO_ROOT="${RAG_REPO_ROOT:-$(pwd)}"
# チェックポイントは比較用に隔離する（ローカルの状態で差分が出ないように）。
export RAG_CHECKPOINT_PATH="$WORK/checkpoint.json"
mkdir -p "$WORK/corpus"
printf '# Sample\n本文サンプル。\n' > "$WORK/corpus/sample.md"
export RAG_CORPUS_DIR="$WORK/corpus"

# 揮発する値を伏せる（時刻・レイテンシ・バージョンは環境で変わる）。
normalize() {
  sed -E \
    -e 's/"generated_at":[[:space:]]*"[^"]*"/"generated_at":"<TIME>"/g' \
    -e 's/"duration_ms":[[:space:]]*[0-9.]+/"duration_ms":<N>/g' \
    -e 's/"avg":[[:space:]]*[0-9.e-]+/"avg":<N>/g' \
    -e 's/"median":[[:space:]]*[0-9.e-]+/"median":<N>/g' \
    -e 's/"min":[[:space:]]*[0-9.e-]+/"min":<N>/g' \
    -e 's/"max":[[:space:]]*[0-9.e-]+/"max":<N>/g' \
    -e 's/"stdev":[[:space:]]*[0-9.e-]+/"stdev":<N>/g' \
    -e "s#$WORK#<WORK>#g"
}

fail=0
# JSON として解釈できたらキー順・空白差を無視して比較する。
canon() {
  python3 -c '
import json, sys
text = sys.stdin.read()
try:
    value = json.loads(text)
except Exception:
    sys.stdout.write(text)
else:
    sys.stdout.write(json.dumps(value, ensure_ascii=False, sort_keys=True, indent=0))
' 2>/dev/null || cat
}

compare() {
  local label="$1"; shift
  local oldout newout
  oldout=$("$OLD" "$@" 2>&1 | normalize | canon)
  newout=$("$NEW" "$@" 2>&1 | normalize | canon)
  if [ "$oldout" = "$newout" ]; then
    echo "[same] $label"
  else
    echo "[DIFF] $label" >&2
    diff <(printf '%s\n' "$oldout") <(printf '%s\n' "$newout") | head -20 >&2
    fail=1
  fi
}

compare "config json"          config --format json
compare "doctor text"          doctor --format text
compare "stats json"           stats --format json --collection "$COLLECTION"
compare "query keyword json"   query "セキュリティ" --mode keyword --no-answer --format json --collection "$COLLECTION"
compare "query hybrid jsonl"   query "セキュリティ" --mode hybrid --no-answer --format jsonl --collection "$COLLECTION"
compare "query markdown"       query "セキュリティ" --mode keyword --no-answer --format markdown --collection "$COLLECTION"
compare "query csv"            query "セキュリティ" --mode keyword --no-answer --format csv --collection "$COLLECTION"

if [ -f "$WORK/qrels.json" ]; then
  compare "evaluate" evaluate --qrels "$WORK/qrels.json" --mode keyword --collection "$COLLECTION"
fi

if [ "$fail" -eq 0 ]; then
  echo "diff-behavior: 出力は一致"
else
  echo "diff-behavior: 差分あり" >&2
  exit 1
fi
