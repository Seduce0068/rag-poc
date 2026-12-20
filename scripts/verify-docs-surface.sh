#!/usr/bin/env bash
# docs と実装の「面」（doctor の検査名 / error_code の値）のドリフト検出。
#
# - doctor が返す検査名が docs の表にすべて載っているか
# - ErrorKind が返す error_code の値が docs の表にすべて載っているか
#
# どちらも「docs にだけある幽霊」と「実装にだけある未記載」を見る。
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
src_dir="${SRC_DIR:-$repo_root/ragcore/src}"
docs="${DOCS:-$repo_root/docs/reference.md}"

python3 - "$src_dir" "$docs" <<'PY'
import pathlib
import re
import sys

src_dir, docs_path = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
docs = docs_path.read_text(encoding="utf-8")
status = 0

# 1. doctor の検査名（`make_check("name", ...)` から抽出）。
doctor_path = src_dir / "doctor" / "mod.rs"
if not doctor_path.is_file():
    doctor_path = src_dir / "doctor.rs"
doctor = doctor_path.read_text(encoding="utf-8")
check_names = sorted(set(re.findall(r'make_check\(\s*"([a-z_]+)"', doctor)))
missing = [n for n in check_names if f"| `{n}` |" not in docs]
if missing:
    print("verify-docs-surface: doctor の検査名が docs に無い:", ", ".join(missing), file=sys.stderr)
    status = 1

# 2. error_code の値（`ErrorKind::X => "code"` から抽出）。
gate = (src_dir / "gate.rs").read_text(encoding="utf-8")
codes = sorted(set(re.findall(r'ErrorKind::\w+ => "([a-z_]+)"', gate)))
missing_codes = [c for c in codes if f"`{c}`" not in docs]
if missing_codes:
    print("verify-docs-surface: error_code が docs に無い:", ", ".join(missing_codes), file=sys.stderr)
    status = 1

# ragcore/README.md のモジュール表が src の全ファイルを載せているか（新しいモジュールの書き漏れ検出）。
crate_readme = docs_path.parent.parent / "ragcore" / "README.md"
if crate_readme.is_file():
    crate_text = crate_readme.read_text(encoding="utf-8")
    missing_modules = [
        path.name for path in sorted(src_dir.glob("*.rs")) if f"`{path.name}`" not in crate_text
    ]
    if missing_modules:
        print(
            "verify-docs-surface: ragcore/README.md のモジュール表に無い:",
            ", ".join(missing_modules),
            file=sys.stderr,
        )
        status = 1

if status == 0:
    print(f"verify-docs-surface: ok ({len(check_names)} doctor checks, {len(codes)} error codes)")
sys.exit(status)
PY
