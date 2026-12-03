#!/usr/bin/env bash
# ローカルだけで ingest → query → evaluate → compare を通す E2E 検証。
#
# 埋め込みサーバ（llama-server）やクラウド鍵が無くても、決定的な擬似埋め込みを返す
# スタブを立てて実 Qdrant 相手に全経路を確認する。Qdrant が無い環境では skip する。
#
# release-only: ここでは debug を明示的に使い、無ければ自分でビルドする（CI と同じ条件）。
# 使い方:
#   bash scripts/e2e-local.sh            # 検証後に一時コレクションを削除
#   bash scripts/e2e-local.sh --keep     # 一時コレクションを残す
#   bash scripts/e2e-local.sh --cleanup  # 過去の実行で残った一時コレクションを削除
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
QDRANT_ENDPOINT="${QDRANT_URL:-http://127.0.0.1:6333}"
COLLECTION="ragcore_e2e_local_$$"
STUB_PORT="${E2E_STUB_PORT:-18081}"
KEEP=0
CLEANUP_ONLY=0

for arg in "$@"; do
  case "$arg" in
    --keep) KEEP=1 ;;
    --cleanup) CLEANUP_ONLY=1 ;;
    -h | --help)
      cat <<'USAGE'
使い方: bash scripts/e2e-local.sh [--keep] [--cleanup]

  --keep     一時コレクションを残す（調査用）
  --cleanup  過去の実行で残った一時コレクションを削除する
  --help     この説明を出す

Qdrant（QDRANT_URL、既定 http://127.0.0.1:6333）とスタブ埋め込みサーバが必要。
SKIP_E2E=1 を付けると verify-all.sh からは実行されない。
USAGE
      exit 0
      ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

if [[ "$CLEANUP_ONLY" == "1" ]]; then
  for name in $(curl -s "$QDRANT_ENDPOINT/collections" | grep -o '"ragcore_e2e_local_[0-9]*"' | tr -d '"'); do
    echo "deleting $name"
    curl -s -X DELETE "$QDRANT_ENDPOINT/collections/$name" >/dev/null
  done
  exit 0
fi

if ! curl -sf -m 3 "$QDRANT_ENDPOINT/collections" >/dev/null 2>&1; then
  echo "skip: Qdrant is not reachable at $QDRANT_ENDPOINT"
  exit 0
fi

BIN="$REPO_ROOT/ragcore/target/debug/ragcore"
if [[ ! -x "$BIN" ]]; then
  cargo build --manifest-path "$REPO_ROOT/ragcore/Cargo.toml" --locked >/dev/null
fi

WORK="$(mktemp -d)"
STUB_PID=""
cleanup() {
  if [[ -n "$STUB_PID" ]]; then kill "$STUB_PID" 2>/dev/null || true; fi
  if [[ "$KEEP" == "1" ]]; then
    echo "kept collection: $COLLECTION (remove with: $0 --cleanup)"
  else
    curl -s -X DELETE "$QDRANT_ENDPOINT/collections/$COLLECTION" >/dev/null || true
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

cat > "$WORK/stub.py" <<'PY'
import hashlib, json, math
from http.server import BaseHTTPRequestHandler, HTTPServer

DIM = 8

def embed(text):
    vec = [0.0] * DIM
    for token in text.split():
        h = int(hashlib.blake2b(token.encode(), digest_size=8).hexdigest(), 16)
        for i in range(DIM):
            vec[i] += ((h >> (i * 8)) & 0xFF) / 255.0
    norm = math.sqrt(sum(v * v for v in vec)) or 1.0
    return [v / norm for v in vec]

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self._send({"data": [{"id": "stub-embed"}]})

    def do_POST(self):
        length = int(self.headers.get("Content-Length", 0))
        payload = json.loads(self.rfile.read(length) or b"{}")
        if "embeddings" in self.path:
            inputs = payload.get("input", [])
            if isinstance(inputs, str):
                inputs = [inputs]
            self._send({"data": [{"embedding": embed(t), "index": i} for i, t in enumerate(inputs)],
                        "usage": {"prompt_tokens": 1, "total_tokens": 1}})
        elif "chat/completions" in self.path:
            self._send({"choices": [{"message": {"content": "stub answer"}}],
                        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
        else:
            self._send({"error": "unknown"}, 404)

    def _send(self, body, code=200):
        raw = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

HTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
PY

python3 -c "
import pathlib, sys
src = pathlib.Path('$WORK/stub.py').read_text()
pathlib.Path('$WORK/stub.py').write_text(src.replace('PORT', '$STUB_PORT'))
"
python3 "$WORK/stub.py" >"$WORK/stub.log" 2>&1 &
STUB_PID=$!

# 固定待ちにせず、実際に応答するまで待つ（ポート衝突や起動失敗を早期に検出する）。
stub_ready=0
for _ in $(seq 1 40); do
  if ! kill -0 "$STUB_PID" 2>/dev/null; then
    echo "stub embedder died on startup (port $STUB_PORT)" >&2
    sed -n '1,5p' "$WORK/stub.log" >&2 || true
    echo "set E2E_STUB_PORT to a free port and re-run" >&2
    exit 1
  fi
  if curl -sf -m 2 -o /dev/null -X POST "http://127.0.0.1:$STUB_PORT/v1/embeddings" \
      -H 'Content-Type: application/json' -d '{"input":["ping"]}'; then
    stub_ready=1
    break
  fi
  sleep 0.5
done
if [ "$stub_ready" -ne 1 ]; then
  echo "stub embedder did not become ready on port $STUB_PORT" >&2
  sed -n '1,5p' "$WORK/stub.log" >&2 || true
  exit 1
fi

export RAG_COLLECTION="$COLLECTION"
export RAG_VECTOR_SIZE=8
export CHUNK_SIZE=400
export CHUNK_OVERLAP=50
export LLAMA_SERVER_URL="http://127.0.0.1:$STUB_PORT"
export LLAMA_CHAT_URL="http://127.0.0.1:$STUB_PORT"
export RAG_CORPUS_DIR=corpus-subset
export RAG_INGEST_CHECKPOINT=0
export QDRANT_URL="$QDRANT_ENDPOINT"

cd "$REPO_ROOT"

echo '--- ingest ---'
"$BIN" ingest 2>&1 | tail -2

# doctor を実 Qdrant に対して実行し、error が無いことを確認する
# （qdrant / collection / embedding の検査は Qdrant が無いと skip され、CI では検証されない）。
doctor_json=$("$BIN" doctor --format json 2>/dev/null)
printf '%s' "$doctor_json" | python3 -c '
import json, sys
report = json.load(sys.stdin)
checks = {c["name"]: c["status"] for c in report["checks"]}
errors = [name for name, status in checks.items() if status == "error"]
assert not errors, f"doctor reported errors: {errors} ({checks})"
# ingest 直後なので、Qdrant 側の検査は実際に ok になっているはず。
for name in ("qdrant", "collection", "embedding"):
    assert checks.get(name) == "ok", f"doctor {name} should be ok after ingest, got {checks.get(name)}"
print("doctor: all checks ok (qdrant/collection/embedding verified against live Qdrant)")
'

echo '--- query (dense) ---'
"$BIN" query "セキュリティ" --mode dense --no-answer --format jsonl 2>/dev/null | head -2 | cut -c1-100


# docs/reference.md の「hits スキーマ」に書いたトップレベルキーが実際に出るか確認する
# （ドキュメントと実装のドリフト防止）。
expected_keys="answer answer_error citations degraded errors hits meta mode rerank_unchanged sources truncated usage"
actual_keys=$("$BIN" query "セキュリティ" --mode hybrid --no-answer --format json 2>/dev/null \
    | python3 -c 'import json,sys; print(" ".join(sorted(json.load(sys.stdin))))')
if [ "$expected_keys" != "$actual_keys" ]; then
    echo "query JSON keys differ from docs/reference.md" >&2
    echo "  expected: $expected_keys" >&2
    echo "  actual:   $actual_keys" >&2
    exit 1
fi
echo "query JSON keys match docs/reference.md"

# hits のキーも docs/reference.md の「hits スキーマ」と一致するか確認する。
expected_hit_keys="base_score final_score heading id llm_score modified reranked_by_llm score source text"
actual_hit_keys=$("$BIN" query "セキュリティ" --mode keyword --no-answer --format jsonl 2>/dev/null \
    | head -1 \
    | python3 -c 'import json,sys; print(" ".join(sorted(json.load(sys.stdin))))')
if [ "$expected_hit_keys" != "$actual_hit_keys" ]; then
    echo "hit JSON keys differ from docs/reference.md" >&2
    echo "  expected: $expected_hit_keys" >&2
    echo "  actual:   $actual_hit_keys" >&2
    exit 1
fi
echo "hit JSON keys match docs/reference.md"

# 複数モード（--mode a,b）の JSON も docs と同じキーか確認する。
expected_multi_top="answer answer_error any_truncated degraded meta modes question"
actual_multi_top=$("$BIN" query "セキュリティ" --mode keyword,hybrid --no-answer --format json 2>/dev/null \
    | python3 -c 'import json,sys; print(" ".join(sorted(json.load(sys.stdin))))')
if [ "$expected_multi_top" != "$actual_multi_top" ]; then
    echo "multi-mode JSON keys differ from docs/reference.md" >&2
    echo "  expected: $expected_multi_top" >&2
    echo "  actual:   $actual_multi_top" >&2
    exit 1
fi
expected_multi_row="degraded errors hits mode truncated usage"
actual_multi_row=$("$BIN" query "セキュリティ" --mode keyword,hybrid --no-answer --format json 2>/dev/null \
    | python3 -c 'import json,sys; print(" ".join(sorted(json.load(sys.stdin)["modes"][0])))')
if [ "$expected_multi_row" != "$actual_multi_row" ]; then
    echo "multi-mode row keys differ from docs/reference.md" >&2
    echo "  expected: $expected_multi_row" >&2
    echo "  actual:   $actual_multi_row" >&2
    exit 1
fi
echo "multi-mode JSON keys match docs/reference.md"

# モード単位の失敗は全体を止めず、per-mode の errors / degraded に載る。
if LLAMA_SERVER_URL="http://127.0.0.1:9" "$BIN" query "セキュリティ" --mode keyword,dense --no-answer --format json >"$WORK/multi.json" 2>"$WORK/multi.err"; then
  python3 - "$WORK/multi.json" <<'CHECK'
import json, sys
data = json.load(open(sys.argv[1]))
assert data["degraded"] is True, data["degraded"]
by_mode = {m["mode"]: m for m in data["modes"]}
assert by_mode["keyword"]["hits"], "keyword の結果が失われている"
assert by_mode["dense"]["degraded"] is True
assert len(by_mode["dense"]["errors"]) == 1
print("multi-mode partial failure is reported per mode")
CHECK
else
  echo "multi-mode partial failure run failed" >&2
  cat "$WORK/multi.err" >&2
  exit 1
fi



echo '--- query (hybrid-rerank) ---'
"$BIN" query "セキュリティ" --mode hybrid-rerank --format json 2>/dev/null \
  | python3 -c "import sys,json;d=json.load(sys.stdin);print('hits:',len(d['hits']),'degraded:',d['degraded'],'answer:',d.get('answer'))"

echo '--- evaluate (keyword only: embeddings optional) ---'
"$BIN" gen-qrels --corpus-dir corpus-subset --output "$WORK/qrels.json" --auto-fill --force >/dev/null
python3 - "$WORK/qrels.json" <<'PY'
import json, sys
path = sys.argv[1]
data = json.load(open(path))
# simple_queries の expected は「ヒットした source（パス）に部分一致する語」。
# ファイル名の一部を指定しないと recall は常に 0 になる。
for entry in data.get("simple_queries", []):
    entry["query"] = "セキュリティ"
    entry["expected"] = ["security"]
json.dump(data, open(path, "w"), ensure_ascii=False, indent=2)
PY
"$BIN" evaluate --qrels "$WORK/qrels.json" --output "$WORK/eval.json" --mode keyword 2>&1 | tail -2

echo '--- recreate (staging → promote) ---'
"$BIN" ingest --recreate --yes 2>&1 | tail -1
"$BIN" stats 2>&1 | sed -n '2p'

echo '--- compare (self) ---'
"$BIN" compare --left "$WORK/eval.json" --right "$WORK/eval.json" 2>&1 | head -2

echo '--- output matrix (形式 × モード) ---'
BIN="$BIN" bash scripts/verify-output-matrix.sh

echo '--- oracles (検出力) ---'
# 独立検証スクリプトが「不一致を検出できる」ことを確認する（一致するだけの検証は根拠にならない）。
BIN="$BIN" QRELS="$WORK/qrels.json" ORACLE_QUESTION="セキュリティ" bash scripts/verify-oracles.sh

echo 'e2e-local: ok'
