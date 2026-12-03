#!/usr/bin/env bash
# docs/*.md の OKF v0.3 フロントマターを検査する。
#
# - `index.md` は予約ファイル: フロントマター無し、単一の `#` で始まる
# - それ以外の docs/*.md は `---` で囲まれたフロントマターを持ち、`type` を必ず含む
#   （推奨の `title` / `description` が欠けていれば警告のみ）
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 1
cd "$REPO_ROOT" || exit 1

python3 - <<'PY'
import datetime
import pathlib
import re
import sys

docs = sorted(pathlib.Path("docs").glob("*.md"))
errors = []
warnings = []

for path in docs:
    text = path.read_text(encoding="utf-8")
    lines = text.splitlines()

    if path.name in {"index.md", "log.md"}:
        if lines and lines[0].strip() == "---":
            errors.append(f"{path}: 予約ファイルにフロントマターがある")
        h1 = [line for line in lines if line.startswith("# ")]
        if len(h1) != 1:
            errors.append(f"{path}: 見出し `# ` は 1 つだけにする（今は {len(h1)} 個）")
        continue

    if not lines or lines[0].strip() != "---":
        errors.append(f"{path}: フロントマター（---）が無い")
        continue
    try:
        end = next(i for i, line in enumerate(lines[1:], start=1) if line.strip() == "---")
    except StopIteration:
        errors.append(f"{path}: フロントマターが閉じていない")
        continue
    body = lines[1:end]
    keys = {}
    for line in body:
        if not line.strip() or line.startswith((" ", "-", "\t")):
            continue
        key, sep, value = line.partition(":")
        if not sep:
            errors.append(f"{path}: フロントマターの行が `key: value` 形式でない: {line!r}")
            continue
        keys[key.strip()] = value.strip()
    if "type" not in keys:
        errors.append(f"{path}: 必須キー `type` が無い")
    for recommended in ("title", "description"):
        if recommended not in keys:
            warnings.append(f"{path}: 推奨キー `{recommended}` が無い")

    # OKF の時刻規則: `verified.at >= generated.at` のときだけ信頼レベルに効く。
    generated_at = re.search(
        r"^generated:\s*\n(?:\s+.*\n)*?\s+at:\s*\"([^\"]+)\"", text, re.MULTILINE
    )
    verified_at = re.search(
        r"^verified:\s*\n(?:\s+.*\n)*?\s+at:\s*\"([^\"]+)\"", text, re.MULTILINE
    )
    stale_after = keys.get("stale_after", "").strip().strip('"')

    def parse(value):
        if not value:
            return None
        try:
            return datetime.datetime.fromisoformat(value)
        except ValueError:
            return None

    generated = parse(generated_at.group(1)) if generated_at else None
    verified = parse(verified_at.group(1)) if verified_at else None
    if generated and verified and verified < generated:
        warnings.append(f"{path}: verified.at が generated.at より古い")

    stale = parse(stale_after)
    if stale is not None:
        now = datetime.datetime.now(stale.tzinfo)
        if now > stale:
            warnings.append(f"{path}: stale_after（{stale_after}）を過ぎている。内容を再確認する")

for message in warnings:
    print("verify-okf: 警告:", message, file=sys.stderr)
if errors:
    for message in errors:
        print("verify-okf:", message, file=sys.stderr)
    sys.exit(1)
print(f"verify-okf: ok ({len(docs)} docs)")
PY
