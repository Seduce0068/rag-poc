#!/usr/bin/env bash
# スクリプトが ragcore のバイナリを解決する方法の規約を検査する。
#
# 既定を release に固定すると、debug しかビルドしない CI で落ちる（3 回やらかした）。
# `$BIN` を使うスクリプトは次のどちらかを満たすこと:
#   1. scripts/lib-bin.sh を source して resolve_ragcore_bin を呼ぶ
#   2. 先頭 20 行に `# release-only:` の理由を書く（ベンチマークなど意図的な場合）
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 1
cd "$REPO_ROOT" || exit 1

python3 - <<'PY'
import pathlib
import sys

violations = []
checked = 0
for path in sorted(pathlib.Path("scripts").glob("*.sh")):
    text = path.read_text(encoding="utf-8")
    if "$BIN" not in text and "${BIN" not in text:
        continue
    checked += 1
    head = "\n".join(text.splitlines()[:20])
    uses_lib = "lib-bin.sh" in text
    declared = "release-only:" in head
    if not uses_lib and not declared:
        violations.append(str(path))

if violations:
    print(
        "verify-script-paths: バイナリ解決の規約違反（lib-bin.sh を source するか "
        "`# release-only:` で理由を書く）: " + ", ".join(violations),
        file=sys.stderr,
    )
    sys.exit(1)
print(f"verify-script-paths: ok ({checked} scripts)")
PY
