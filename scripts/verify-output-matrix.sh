#!/usr/bin/env bash
# 出力形式 × モードの組み合わせを総当たりし、壊れた出力を検出する。
#
# 対象:
#   - query: 4 つのモード構成 × 6 形式（ヘッダー重複・列数不一致・JSON 破損・panic）
#   - evaluate / compare / stats / config / doctor: 5 形式（panic しない・json は parse できる）
#
# Qdrant と埋め込みサーバが要る（検索結果が空だと検査が弱くなるため、e2e の最後で実行する）。
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 1
cd "$REPO_ROOT" || exit 1

# shellcheck source=scripts/lib-bin.sh
. scripts/lib-bin.sh
resolve_ragcore_bin "$REPO_ROOT"

export BIN
python3 - <<'PY'
import csv
import io
import json
import os
import subprocess
import sys

bin_path = os.environ["BIN"]
failures = []


def run(args):
    return subprocess.run([bin_path, *args], capture_output=True, text=True)


def check_query(modes, fmt):
    result = run(["query", "Rust", "--mode", modes, "--no-answer", "--format", fmt])
    out = result.stdout
    expected_modes = len(modes.split(","))
    if result.returncode != 0:
        failures.append(f"query {modes} {fmt}: exit={result.returncode}")
        return
    if "panicked" in result.stderr:
        failures.append(f"query {modes} {fmt}: panic")
        return
    try:
        if fmt == "json":
            payload = json.loads(out)
            if expected_modes > 1 and len(payload.get("modes", [])) != expected_modes:
                failures.append(f"query {modes} json: modes count")
        elif fmt == "jsonl":
            for line in out.splitlines():
                json.loads(line)
        elif fmt == "csv":
            rows = [row for row in csv.reader(io.StringIO(out)) if row]
            if len([r for r in rows if r[0] == "mode"]) > 1:
                failures.append(f"query {modes} csv: duplicate header")
            if len({len(r) for r in rows}) > 1:
                failures.append(f"query {modes} csv: column count")
        elif fmt == "tsv":
            lines = [line for line in out.splitlines() if line]
            if len([l for l in lines if l.startswith("mode\t")]) > 1:
                failures.append(f"query {modes} tsv: duplicate header")
            if len({len(l.split("\t")) for l in lines}) > 1:
                failures.append(f"query {modes} tsv: column count")
    except Exception as error:  # noqa: BLE001 - 失敗理由をそのまま集める
        failures.append(f"query {modes} {fmt}: {error}")


def check_other(name, extra):
    for fmt in ("text", "json", "csv", "markdown", "jsonl"):
        result = run([name, "--format", fmt, *extra])
        if result.returncode not in (0, 1, 2):
            failures.append(f"{name} {fmt}: exit={result.returncode}")
        if "panicked" in result.stderr:
            failures.append(f"{name} {fmt}: panic")
        if fmt == "json" and result.returncode == 0:
            try:
                json.loads(result.stdout)
            except Exception as error:  # noqa: BLE001
                failures.append(f"{name} json: {error}")


for mode_set in ("keyword", "dense", "keyword,dense", "keyword,hybrid,hybrid-rerank"):
    for format_name in ("json", "jsonl", "csv", "tsv", "markdown", "text"):
        check_query(mode_set, format_name)

for name, extra in (
    ("evaluate", ["--qrels", "/tmp/verify-matrix-qrels.json", "--output", "/tmp/verify-matrix-eval.json"]),
    ("compare", ["--left", "/tmp/verify-matrix-eval.json", "--right", "/tmp/verify-matrix-eval.json"]),
    ("stats", []),
    ("config", []),
    ("doctor", []),
):
    check_other(name, extra)

if failures:
    print("verify-output-matrix: 問題あり", file=sys.stderr)
    for failure in failures[:20]:
        print(f"  - {failure}", file=sys.stderr)
    sys.exit(1)
print("verify-output-matrix: ok (24 query combinations + 25 other combinations)")
PY
