#!/usr/bin/env bash
# 検証用 Qdrant コレクションの候補を表示するだけのスクリプト（削除はしない）。
#
# 使い方: bash scripts/qdrant-cleanup-preview.sh [接頭辞...]
#   引数なしの既定は ragcore_ / knowledge_ / jarvis_。
# 出力された名前を確認し、消してよいものだけ手動で削除する。
set -euo pipefail

QDRANT_URL="${QDRANT_URL:-http://127.0.0.1:6333}"
PREFIXES=("$@")
if [ ${#PREFIXES[@]} -eq 0 ]; then
  PREFIXES=(ragcore_ knowledge_ jarvis_)
fi

names=$(curl -fsS "$QDRANT_URL/collections" \
  | python3 -c 'import sys,json;print("\n".join(c["name"] for c in json.load(sys.stdin)["result"]["collections"]))')

echo "Qdrant: $QDRANT_URL"
echo "総コレクション数: $(printf '%s\n' "$names" | grep -c . || true)"
echo

for prefix in "${PREFIXES[@]}"; do
  matched=$(printf '%s\n' "$names" | grep "^${prefix}" || true)
  count=$(printf '%s' "$matched" | grep -c . || true)
  echo "接頭辞 '${prefix}': ${count} 件"
  if [ -n "$matched" ]; then
    printf '%s\n' "$matched" | sed 's/^/  - /'
  fi
done

cat <<'EOS'

削除する場合は、対象を目視確認したうえで 1 件ずつ実行する（取り消し不可）。

  curl -fsS -X DELETE "$QDRANT_URL/collections/<name>"

アプリ側のコレクション（doctor の collection が指すもの）は削除しないこと。
EOS
