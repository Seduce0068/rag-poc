#!/usr/bin/env bash
# docs と CLI のドリフト検出。
#
# 1. docs に書かれた `--flag` が実際の `--help` に存在するか
# 2. `--help` にあるフラグが docs に書かれているか
#
# 片方向だけだと「docs にだけある幽霊フラグ」や「実装したが未記載」を見逃すため両方向を見る。
# 3. `--help` に説明（doc コメント）が無い引数
# 4. `--format` / `--mode` の許容値が docs/reference.md に載っているか
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/lib-bin.sh
. "$repo_root/scripts/lib-bin.sh"
resolve_ragcore_bin "$repo_root"
bin="$BIN"
docs="${DOCS:-$repo_root/docs/reference.md}"

if [ ! -x "$bin" ]; then
  echo "verify-cli-docs: $bin not found (build first: cargo build --release)" >&2
  exit 1
fi
if [ ! -f "$docs" ]; then
  echo "verify-cli-docs: $docs not found" >&2
  exit 1
fi

python3 - "$bin" "$docs" <<'PY'
import re
import os
import subprocess
import sys

bin_path, docs_path = sys.argv[1], sys.argv[2]
docs = open(docs_path, encoding="utf-8").read()
doc_flags = set(re.findall(r"`(--[a-z][a-z-]+)", docs))

# トップレベルのフラグ（--version / --help）。
top = subprocess.run([bin_path, "--help"], capture_output=True, text=True).stdout
help_flags = set(re.findall(r"--[a-z][a-z-]+", top))

subcommands = ["ingest", "query", "evaluate", "compare", "gen-qrels", "doctor", "init", "config", "stats"]
for sub in subcommands:
    out = subprocess.run([bin_path, sub, "--help"], capture_output=True, text=True).stdout
    help_flags |= set(re.findall(r"--[a-z][a-z-]+", out))

# --help は自明なので除外する。
help_flags.discard("--help")
doc_flags.discard("--help")

missing_in_help = sorted(doc_flags - help_flags)
missing_in_docs = sorted(help_flags - doc_flags)

status = 0
if missing_in_help:
    print("verify-cli-docs: docs にあるが --help に無い:", ", ".join(missing_in_help), file=sys.stderr)
    status = 1
if missing_in_docs:
    print("verify-cli-docs: --help にあるが docs に無い:", ", ".join(missing_in_docs), file=sys.stderr)
    status = 1

# 3. `--help` に説明が無い引数を検出する。
#    説明があれば、同じ行の後ろ（2 列表示）か次行以降（1 列表示）に文章が続く。
missing_help = []
for sub in subcommands:
    out = subprocess.run([bin_path, sub, "--help"], capture_output=True, text=True).stdout
    lines = out.splitlines()
    for i, line in enumerate(lines):
        stripped = line.strip()
        if not stripped.startswith("--") or "<" not in stripped:
            continue
        # 同じ行に説明が続いていれば OK（例: `--top-k <TOP_K>   説明`）。
        _, _, same_line = stripped.partition(">")
        if same_line.strip():
            continue
        # 次行を見る。空行・`[env:`・別オプション・セクション見出しなら説明なし。
        following = lines[i + 1].strip() if i + 1 < len(lines) else ""
        if following == "" or following.startswith("--") or following.startswith("["):
            missing_help.append(f"{sub} {stripped}")
if missing_help:
    print(
        "verify-cli-docs: --help に説明が無い引数: " + "; ".join(missing_help),
        file=sys.stderr,
    )
    status = 1


# 4. `--format` / `--mode` の許容値が docs に載っているか。
#    不正値を渡すと「unknown --format 'x'; use a | b」の形で許容値が返るので突き合わせる。
# 正本は docs/reference.md（README 側の言及では通さない）。
docs_all = docs
missing_values = []
# 位置引数が要るコマンドにはダミーを渡す（質問が無いと別のエラーで止まる）。
dummy_args = {"query": ["dummy question"], "evaluate": ["--qrels", "/nonexistent.json"],
              "compare": ["--left", "/nonexistent.json", "--right", "/nonexistent.json"],
              "ingest": ["--corpus-dir", "/nonexistent-dir"]}
for sub in subcommands:
    for flag in ("--format", "--mode"):
        out = subprocess.run(
            [bin_path, sub, *dummy_args.get(sub, []), flag, "bogus"],
            capture_output=True,
            text=True,
        )
        text = out.stderr + out.stdout
        if "unknown " not in text or "use " not in text:
            continue
        tail = text.split("use ", 1)[1]
        tail = tail.split('"')[0]
        if "|" not in tail:
            continue
        for value in [v.strip() for v in tail.split("|") if v.strip()]:
            if value not in docs_all:
                missing_values.append(f"{sub} {flag} {value}")
if missing_values:
    print(
        "verify-cli-docs: docs に無い許容値: " + "; ".join(sorted(set(missing_values))),
        file=sys.stderr,
    )
    status = 1

if status == 0:
    print(f"verify-cli-docs: ok ({len(help_flags)} flags, {len(subcommands)} subcommands)")
sys.exit(status)
PY
