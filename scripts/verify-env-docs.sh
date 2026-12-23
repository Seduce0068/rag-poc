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
# XDG_RUNTIME_DIR は systemd セッションが設定する OS 由来の変数で、RAG の設定ではない。
OS_VARS = {"HOME", "USERPROFILE", "PATH", "CARGO_MANIFEST_DIR", "CARGO_PKG_VERSION", "XDG_RUNTIME_DIR"}

code = "\n".join(p.read_text(encoding="utf-8") for p in sorted(src_dir.rglob("*.rs")))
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
doc_vars = {
    v for v in re.findall(r"`([A-Z][A-Z0-9_]{2,})`", docs)
    if "_" in v and not v.endswith("_")  # 「`RAG_` つき」のような表現は変数名ではない
}
doc_vars -= OS_VARS

# 接頭辞なしの設定変数は `RAG_` つきの別名も受け付けるので、docs にも併記が必要。
# （認証・接続先は外部契約の名前なので対象外。）
alias_exempt = {"OPENCODE_API_KEY", "OPENCODE_GO_API_KEY", "QDRANT_URL", "LLAMA_SERVER_URL"}
# 別名はコード上の文字列としては現れないので、接頭辞なし変数から導いて読み取り扱いにする。
read_vars |= {
    f"RAG_{v}" for v in list(read_vars)
    if not v.startswith("RAG_") and v not in alias_exempt
}
alias_missing = sorted(
    f"RAG_{v}" for v in read_vars
    if not v.startswith("RAG_") and v not in alias_exempt and f"RAG_{v}" not in doc_vars
)

unused = sorted(doc_vars - read_vars)
undocumented = sorted(read_vars - doc_vars)

status = 0
if unused:
    print("verify-env-docs: docs にあるが実装が読まない:", ", ".join(unused), file=sys.stderr)
    status = 1
if undocumented:
    print("verify-env-docs: 実装が読むが docs に無い:", ", ".join(undocumented), file=sys.stderr)
    status = 1
if alias_missing:
    print(
        "verify-env-docs: 接頭辞なし変数の別名が docs に無い:", ", ".join(alias_missing),
        file=sys.stderr,
    )
    status = 1
# README の「主要な環境変数」表も、実装に存在する変数だけを載せているか確認する。
readme_path = docs_path.parent.parent / "README.md"
readme = readme_path.read_text(encoding="utf-8") if readme_path.is_file() else ""
readme_vars = set(
    re.findall(r"`(RAG_[A-Z0-9_]+|QDRANT_URL|LLAMA_[A-Z_]+|OPENCODE_[A-Z_]+|CHUNK_[A-Z]+)`", readme)
)
readme_unknown = sorted(readme_vars - read_vars)
if readme_unknown:
    print(
        "verify-env-docs: README にあるが実装が読まない:",
        ", ".join(readme_unknown),
        file=sys.stderr,
    )
    status = 1

if status == 0:
    print(f"verify-env-docs: ok ({len(read_vars)} vars, README {len(readme_vars)} vars)")
sys.exit(status)
PY
