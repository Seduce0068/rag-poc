#!/usr/bin/env bash
# 大規模コーパスでの ingest --dry-run の所要時間と最大メモリを測る。
#
# 使い方: bash scripts/bench-scale.sh ~/references
# 環境変数: BIN（既定 ragcore/target/release/ragcore）、RAG_SCAN_MAX_FILES、RAG_SCAN_MAX_DEPTH
set -euo pipefail

CORPUS="${1:?usage: bench-scale.sh <corpus-dir>}"
BIN="${BIN:-ragcore/target/release/ragcore}"
if [ ! -x "$BIN" ]; then
  echo "bench-scale: $BIN がありません（cargo build --release を先に実行）" >&2
  exit 1
fi

if [ ! -x /usr/bin/time ]; then
  echo "bench-scale: /usr/bin/time がありません（GNU time が必要です）" >&2
  echo "  Debian/Ubuntu: sudo apt-get install -y time" >&2
  exit 1
fi

COLLECTION="ragcore_bench_$$"
trap 'echo "bench-scale: collection $COLLECTION は作成していません（dry-run のため）"' EXIT

echo "--- corpus: $CORPUS ---"
/usr/bin/time -v "$BIN" ingest \
  --corpus-dir "$CORPUS" \
  --allow-external-corpus \
  --dry-run \
  --skip-unreadable \
  --collection "$COLLECTION" 2>&1 \
  | grep -E 'files=|chunks=|dry-run:|Elapsed \(wall|Maximum resident' || true
