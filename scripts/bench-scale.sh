#!/usr/bin/env bash
# 大規模コーパスでの ingest --dry-run の所要時間と最大メモリを測る。
#
# 使い方: bash scripts/bench-scale.sh ~/references
# 環境変数: BIN（既定 ragcore/target/release/ragcore）、RAG_SCAN_MAX_FILES、RAG_SCAN_MAX_DEPTH
# release-only: ベンチマークは最適化ビルドが前提（debug の数値は意味がないため、あえて release 固定）。
set -euo pipefail

case "${1:-}" in
  -h | --help)
    cat <<'USAGE'
使い方: bash scripts/bench-scale.sh <corpus-dir>

大規模コーパスで ingest --dry-run の所要時間と最大メモリを測る（release ビルド必須）。
環境変数:
  BIN                    ragcore のバイナリ（既定 ragcore/target/release/ragcore）
  RAG_SCAN_MAX_FILES     走査するファイル数の上限（既定のままでは 10,000 件で止まる）
  RAG_SCAN_MAX_DEPTH     走査する深さの上限（既定 16）
USAGE
    exit 0
    ;;
esac

CORPUS="${1:?usage: bench-scale.sh <corpus-dir>（--help で詳細）}"
if [ ! -d "$CORPUS" ]; then
  echo "bench-scale: $CORPUS はディレクトリではありません" >&2
  exit 1
fi
# ベンチマークは最適化ビルドが前提（debug の数値を出すと誤解を招くため、あえて release 固定）。
BIN="${BIN:-ragcore/target/release/ragcore}"
if [ ! -x "$BIN" ]; then
  echo "bench-scale: $BIN がありません（cargo build --release を先に実行してください）" >&2
  echo "  計測には最適化ビルドが必要です。debug バイナリでは意味のある数値になりません。" >&2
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
