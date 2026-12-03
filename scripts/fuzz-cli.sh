#!/usr/bin/env bash
# CLI の異常系をまとめて叩き、panic と未分類エラーを検出する。
#
# 目的: 引数の組み合わせ・壊れた入力・存在しないパスなどを一通り通し、
#   - プロセスが panic しない（終了コードが 0/1/2 のいずれか）
#   - JSON エラーを返すなら error_code が既知の 7 種に入っている
# ことを確認する。ネットワークは使わない（Qdrant / 埋め込みは到達不能な宛先）。
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 1
cd "$REPO_ROOT" || exit 1

# shellcheck source=scripts/lib-bin.sh
. scripts/lib-bin.sh
resolve_ragcore_bin "$REPO_ROOT"

export QDRANT_URL="http://127.0.0.1:9"
export LLAMA_SERVER_URL="http://127.0.0.1:9"
export LLAMA_CHAT_URL="http://127.0.0.1:9"
export RAG_COLLECTION="fuzz_probe"
export RAG_ALLOW_EXTERNAL_CORPUS=1

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

printf '# A\n\n本文\n' >"$WORK/a.md"
printf '# B\n\n本文\n' >"$WORK/b.md"
mkdir -p "$WORK/corpus" && printf '# C\n\n本文\n' >"$WORK/corpus/c.md"
printf 'q1\nq2\n' >"$WORK/questions.txt"
printf '{"schema_version":1,"simple_queries":[],"heldout_queries":[]}' >"$WORK/qrels_empty.json"
printf '{"not":"a query artifact"}' >"$WORK/not_query.json"
printf '{{{' >"$WORK/broken.json"

known_codes="auth busy connection invalid_response timeout unknown validation"
failures=0

check() {
  local label="$1"
  shift
  local out status
  out="$("$@" 2>&1)" && status=0 || status=$?
  if [ "$status" -gt 2 ]; then
    printf '[NG] %s: exit=%s (panic?)\n%s\n' "$label" "$status" "$out" >&2
    failures=$((failures + 1))
    return
  fi
  case "$out" in
    *panicked* | *RUST_BACKTRACE*)
      printf '[NG] %s: panic detected\n' "$label" >&2
      failures=$((failures + 1))
      return
      ;;
  esac
  # JSON エラー行があれば error_code を確認する。
  local code
  # grep は該当なしで 1 を返す。set -e で止まらないよう握りつぶす。
  code="$(printf '%s' "$out" | grep -o '"error_code":"[a-z_]*"' | head -1 | sed 's/.*:"//; s/"//' || true)"
  if [ -n "$code" ]; then
    case " $known_codes " in
      *" $code "*) : ;;
      *)
        printf '[NG] %s: unknown error_code %s\n%s\n' "$label" "$code" "$out" >&2
        failures=$((failures + 1))
        return
        ;;
    esac
  fi
  printf '[ok] %s (exit=%s%s)\n' "$label" "$status" "${code:+, code=$code}"
}

BIN_RUN=("$BIN")

check 'ingest: missing corpus dir' "${BIN_RUN[@]}" ingest --corpus-dir "$WORK/nope"
check 'ingest: unknown flag' "${BIN_RUN[@]}" ingest --bogus
check 'ingest: dry-run' "${BIN_RUN[@]}" ingest --dry-run --corpus-dir "$WORK/corpus"
check 'ingest: recreate without --yes' "${BIN_RUN[@]}" ingest --recreate --corpus-dir "$WORK/corpus"
check 'ingest: bad vector size' env RAG_VECTOR_SIZE=abc "${BIN_RUN[@]}" ingest --dry-run --corpus-dir "$WORK/corpus"
check 'query: missing question' "${BIN_RUN[@]}" query
check 'query: bad mode' "${BIN_RUN[@]}" query x --mode bogus
check 'query: top-k 0' "${BIN_RUN[@]}" query x --top-k 0
check 'query: bad date' "${BIN_RUN[@]}" query x --modified-after 2026-1-1
check 'query: empty exclude' "${BIN_RUN[@]}" query x --source-exclude ""
check 'query: input without hits' "${BIN_RUN[@]}" query --input "$WORK/not_query.json" --format json
check 'query: input missing path' "${BIN_RUN[@]}" query --input "$WORK/absent.json" --format json
check 'query: input broken json' "${BIN_RUN[@]}" query --input "$WORK/broken.json" --format json
check 'query: input missing file' "${BIN_RUN[@]}" query --input "$WORK/nope.json" --format json
check 'query: questions-file missing' "${BIN_RUN[@]}" query --questions-file "$WORK/nope.txt"
check 'query: format and questions-file' "${BIN_RUN[@]}" query --questions-file "$WORK/questions.txt" --format json
check 'query: sort bogus' "${BIN_RUN[@]}" query x --sort bogus
check 'query: ngram conflict' "${BIN_RUN[@]}" query x --ngram --no-ngram
check 'evaluate: missing qrels' "${BIN_RUN[@]}" evaluate --qrels "$WORK/nope.json" --output "$WORK/e.json"
check 'evaluate: empty qrels' "${BIN_RUN[@]}" evaluate --qrels "$WORK/qrels_empty.json" --output "$WORK/e.json"
check 'evaluate: baseline not evaluation' "${BIN_RUN[@]}" evaluate --qrels "$WORK/qrels_empty.json" --output "$WORK/e.json" --baseline "$WORK/not_query.json"
check 'evaluate: repeat 0' "${BIN_RUN[@]}" evaluate --qrels "$WORK/qrels_empty.json" --output "$WORK/e.json" --repeat 0
check 'evaluate: missing output dir' "${BIN_RUN[@]}" evaluate --qrels "$WORK/qrels_empty.json" --output "$WORK/nodir/e.json"
check 'compare: missing left' "${BIN_RUN[@]}" compare --left "$WORK/nope.json" --right "$WORK/nope.json"
check 'compare: broken json' "${BIN_RUN[@]}" compare --left "$WORK/broken.json" --right "$WORK/broken.json"
check 'stats: bad collection' "${BIN_RUN[@]}" stats --collection "does not exist"
check 'config: bad format' "${BIN_RUN[@]}" config --format yaml
check 'doctor: bad format' "${BIN_RUN[@]}" doctor --format yaml
check 'doctor: missing qrels' "${BIN_RUN[@]}" doctor --qrels "$WORK/nope.json"
check 'gen-qrels: missing corpus' "${BIN_RUN[@]}" gen-qrels --corpus-dir "$WORK/nope" --output "$WORK/q.json"
check 'gen-qrels: existing output' "${BIN_RUN[@]}" gen-qrels --corpus-dir "$WORK/corpus" --output "$WORK/a.md"
check 'init: unknown preset' "${BIN_RUN[@]}" init --preset bogus --output "$WORK/.env"
# shellcheck disable=SC2016  # JSON はリテラルのまま渡したい
# --format の全値（docs に載っている 6 種）が、検索できない環境でも panic しないこと。
for fmt in text json jsonl markdown csv tsv; do
  check "query: format $fmt" "${BIN_RUN[@]}" query x --format "$fmt"
done
check 'query: format bogus' "${BIN_RUN[@]}" query x --format yaml

# 数値系 env の異常値が黙って既定に落ちないこと。
for var in RAG_TOP_K RAG_VECTOR_SIZE RAG_CHUNK_SIZE RAG_CHUNK_OVERLAP RAG_QDRANT_MAX_SCROLL_PAGES RAG_EVAL_REPEAT; do
  check "env: $var=abc" env "$var=abc" "${BIN_RUN[@]}" query x --no-answer
done
# 走査上限は ingest でしか読まないので ingest で叩く。
for var in RAG_SCAN_MAX_FILES RAG_SCAN_MAX_DEPTH; do
  check "env: $var=abc (ingest)" env "$var=abc" "${BIN_RUN[@]}" ingest --dry-run --corpus-dir "$WORK/corpus"
done

# 出力先の異常（ディレクトリを出力ファイルとして指定）。
check 'query: output is a directory' "${BIN_RUN[@]}" query x --output "$WORK"

# shellcheck disable=SC2016
check 'op: missing op' sh -c 'echo "{}" | "$0"' "$BIN"
# shellcheck disable=SC2016
check 'op: unknown op' sh -c 'echo "{\"op\":\"bogus\"}" | "$0"' "$BIN"
# shellcheck disable=SC2016
check 'op: recall without relevant' sh -c 'echo "{\"op\":\"recall\"}" | "$0"' "$BIN"
# shellcheck disable=SC2016
check 'op: broken stdin' sh -c 'echo "not json" | "$0"' "$BIN"
# shellcheck disable=SC2016
check 'op: unknown mode' sh -c 'echo "{\"op\":\"recall\",\"relevant\":[],\"retrieved\":[],\"mode\":\"bogus\"}" | "$0"' "$BIN"

if [ "$failures" -gt 0 ]; then
  printf 'fuzz-cli: %s failure(s)\n' "$failures" >&2
  exit 1
fi
printf 'fuzz-cli: ok (all invocations exited 0-2 with known error codes)\n'
