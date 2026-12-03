#!/usr/bin/env bash
# docs に載っている環境変数と、実装が実際に読む環境変数のドリフト検出。
#
# - docs にあるが読まれない → 幽霊変数（設定しても効かない）
# - 読むが docs に無い → 未記載（利用者が存在に気づけない）
#
# OS 由来の変数（HOME など）は設定ではないので除外する。
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
src_dir="${SRC_DIR:-$repo_root/ragcore/src}"
docs="${DOCS:-$repo_root/docs/reference.md}"

if [ ! -d "$src_dir" ]; then
  echo "verify-env-docs: $src_dir not found" >&2
  exit 1
fi
if [ ! -f "$docs" ]; then
  echo "verify-env-docs: $docs not found" >&2
  exit 1
fi

python3 - "$src_dir" "$docs" <<'PY'
import pathlib
import re
import sys

src_dir, docs_path = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
# OS やツール由来で、RAG の設定ではない変数。
OS_VARS = {"HOME", "USERPROFILE", "PATH", "CARGO_MANIFEST_DIR", "CARGO_PKG_VERSION"}

code = "\n".join(p.read_text(encoding="utf-8") for p in sorted(src_dir.glob("*.rs")))
# 環境変数を読むヘルパ（env_str / env_usize / env_f64 / env_opt_token / env_usize_opt …）。
read_vars = set(re.findall(r'\benv[_a-z0-9]*\(\s*"([A-Z][A-Z0-9_]{2,})"', code))
read_vars |= set(re.findall(r'env::var(?:_os)?\(\s*"([A-Z][A-Z0-9_]{2,})"', code))
# 別名ヘルパ（env_usize_with_alias("A", "B", …)）は両方の名前を読むので、両方を対象にする。
for first, second in re.findall(
    r'env_[a-z0-9_]*_with_alias\(\s*"([A-Z][A-Z0-9_]{2,})"\s*,\s*"([A-Z][A-Z0-9_]{2,})"', code
):
    read_vars.update({first, second})
read_vars -= OS_VARS

docs = docs_path.read_text(encoding="utf-8")
doc_vars = {v for v in re.findall(r"`([A-Z][A-Z0-9_]{2,})`", docs) if "_" in v}
doc_vars -= OS_VARS

unused = sorted(doc_vars - read_vars)
undocumented = sorted(read_vars - doc_vars)

status = 0
if unused:
    print("verify-env-docs: docs にあるが実装が読まない:", ", ".join(unused), file=sys.stderr)
    status = 1
if undocumented:
    print("verify-env-docs: 実装が読むが docs に無い:", ", ".join(undocumented), file=sys.stderr)
    status = 1
if status == 0:
    print(f"verify-env-docs: ok ({len(read_vars)} vars)")
sys.exit(status)
PY
