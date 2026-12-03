#!/usr/bin/env bash
# 独立検証スクリプト（オラクル）が本当に不一致を検出できるかを確かめる。
#
# 「一致しました」と言うだけの検証は根拠にならない。わざと出力を壊したラッパーを BIN に渡し、
# NG で終了することを確認する。Qdrant とスタブ埋め込みが動いている環境で実行する。
#
# 使い方:
#   bash scripts/verify-oracles.sh            # 環境変数は e2e-local.sh と同じ
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 1
cd "$REPO_ROOT" || exit 1

# 実行者が BIN を渡すのが基本。無ければ debug → release の順に探す（CI は debug しか無い）。
if [ -z "${BIN:-}" ]; then
  for candidate in "$REPO_ROOT/ragcore/target/debug/ragcore" "$REPO_ROOT/ragcore/target/release/ragcore"; do
    if [ -x "$candidate" ]; then BIN="$candidate"; break; fi
  done
fi
BIN="${BIN:-$REPO_ROOT/ragcore/target/debug/ragcore}"
# 対象コレクションが無いと検証が空振りするため、前提として要求する。
: "${RAG_COLLECTION:?RAG_COLLECTION must be set}"
QRELS="${QRELS:-}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

if [ ! -x "$BIN" ]; then
  echo "verify-oracles: $BIN not found" >&2
  exit 1
fi

fail=0

# 1. 正常系は一致する（前提の確認）。
if python3 scripts/verify-metrics.py "$QRELS" >"$WORK/ok-metrics.log" 2>&1; then
  echo '[ok] verify-metrics: 正常な成果物で一致'
else
  echo '[NG] verify-metrics: 正常な成果物で不一致（オラクル側の不具合）' >&2
  tail -3 "$WORK/ok-metrics.log" >&2
  fail=1
fi

# 2. summary の nDCG を改ざんしたら NG になる。
cat > "$WORK/fake-metrics.sh" <<'SH'
#!/usr/bin/env bash
out=""; prev=""
for a in "$@"; do
  if [ "$prev" = "--output" ]; then out="$a"; fi
  prev="$a"
done
"$REAL_BIN" "$@" || exit $?
if [ "$1" = "evaluate" ] && [ -n "$out" ]; then
  python3 - "$out" <<'PY'
import json, sys
path = sys.argv[1]
data = json.load(open(path))
for key in data["summary"].get("heldout_ndcg_rates", {}):
    data["summary"]["heldout_ndcg_rates"][key] = 0.5
json.dump(data, open(path, "w"))
PY
fi
SH
chmod +x "$WORK/fake-metrics.sh"
export REAL_BIN="$BIN"
export BIN="$WORK/fake-metrics.sh"
if python3 scripts/verify-metrics.py "$QRELS" >"$WORK/ng-metrics.log" 2>&1; then
  echo '[NG] verify-metrics: 改ざんを検出できていない' >&2
  fail=1
else
  echo '[ok] verify-metrics: 改ざんを検出（exit 1）'
fi

# 3. query の出力から 1 行落としたら NG になる。
cat > "$WORK/fake-filters.sh" <<'SH'
#!/usr/bin/env bash
out="$("$REAL_BIN" "$@")" || exit $?
if [ "$1" = "query" ]; then
  printf '%s\n' "$out" | sed '1d'
else
  printf '%s\n' "$out"
fi
SH
chmod +x "$WORK/fake-filters.sh"
export BIN="$WORK/fake-filters.sh"
# 質問はコレクションに存在する語でなければ比較が空振りする（環境変数で差し替え可能）。
if python3 scripts/verify-filters.py "${ORACLE_QUESTION:-セキュリティ}" >"$WORK/ng-filters.log" 2>&1; then
  echo '[NG] verify-filters: 改ざんを検出できていない' >&2
  fail=1
else
  echo '[ok] verify-filters: 改ざんを検出（exit 1）'
fi

if [ "$fail" -ne 0 ]; then
  echo 'verify-oracles: NG' >&2
  exit 1
fi
echo 'verify-oracles: ok'
