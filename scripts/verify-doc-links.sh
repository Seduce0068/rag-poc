#!/usr/bin/env bash
# Markdown の相対リンクとアンカーを検査する（リンク切れ・存在しない見出しへの参照）。
#
# 対象はリポジトリ直下と docs/ の Markdown。外部 URL（http/https/mailto）は対象外。
# 網絡不要なので ci-smoke から毎回実行できる。
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 1
cd "$REPO_ROOT" || exit 1

python3 - <<'PY'
import pathlib
import re
import sys

targets = [pathlib.Path("README.md"), pathlib.Path("CONTRIBUTING.md"), pathlib.Path("SECURITY.md"),
           pathlib.Path("PENDING.md"), pathlib.Path("CHANGELOG.md"), pathlib.Path("todo.md"),
           pathlib.Path("ragcore/README.md")]
targets += sorted(pathlib.Path("docs").glob("*.md"))
targets = [path for path in targets if path.is_file()]

link_re = re.compile(r"\[([^\]]+)\]\(([^)]+)\)")
heading_re = re.compile(r"^(#{1,6})\s+(.*)$")


def anchors(path):
    """GitHub 風のアンカー集合（英数字・日本語・ハイフンのみ、空白は -）。"""
    result = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        match = heading_re.match(line)
        if not match:
            continue
        title = match.group(2).strip()
        slug = re.sub(r"[^\w\u3040-\u30ff\u4e00-\u9fff\- ]", "", title)
        result.add(slug.strip().lower().replace(" ", "-"))
    return result


missing_files = []
missing_anchors = []
for path in targets:
    text = path.read_text(encoding="utf-8")
    for match in link_re.finditer(text):
        target = match.group(2).strip()
        if target.startswith(("http://", "https://", "mailto:")):
            continue
        file_part, _, anchor = target.partition("#")
        destination = (path.parent / file_part).resolve() if file_part else path.resolve()
        label = f"{path}: {target}"
        if not destination.exists():
            missing_files.append(label)
            continue
        if anchor and destination.suffix == ".md" and anchor not in anchors(destination):
            missing_anchors.append(label)

if missing_files or missing_anchors:
    for label in missing_files:
        print("verify-doc-links: リンク切れ:", label, file=sys.stderr)
    for label in missing_anchors:
        print("verify-doc-links: アンカーが無い:", label, file=sys.stderr)
    sys.exit(1)
print(f"verify-doc-links: ok ({len(targets)} files)")
PY
