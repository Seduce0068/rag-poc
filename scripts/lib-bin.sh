#!/usr/bin/env bash
# ragcore のバイナリ位置を解決する共通処理（各スクリプトから source する）。
#
# 既定を release に固定すると、debug しかビルドしない CI の gates ジョブで「見つからない」に
# なる（実際に 3 回やらかした）。呼び出し元が BIN を渡した場合はそれを尊重し、
# 未指定なら debug → release の順に探す。
#
# 使い方:
#   . "$(dirname "${BASH_SOURCE[0]}")/lib-bin.sh"
#   resolve_ragcore_bin "$REPO_ROOT"
resolve_ragcore_bin() {
  local root="$1"
  if [ -n "${BIN:-}" ] && [ -x "$BIN" ]; then
    return 0
  fi
  local candidate
  for candidate in "$root/ragcore/target/debug/ragcore" "$root/ragcore/target/release/ragcore"; do
    if [ -x "$candidate" ]; then
      export BIN="$candidate"
      return 0
    fi
  done
  echo "ragcore のバイナリが見つかりません（cargo build を先に実行）" >&2
  return 1
}
