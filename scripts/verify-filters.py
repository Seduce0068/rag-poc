#!/usr/bin/env python3
"""フィルタ・並べ替えの意味論を、Qdrant を直接読む独立実装と突き合わせる。

使い方:
  RAG_COLLECTION=knowledge_probe python3 scripts/verify-filters.py "Rustonomicon"

前提: Qdrant が動いていて、対象コレクションが投入済み。
keyword 検索は「大文字小文字を無視した部分一致」として独立実装する（実装と同じ想定）。
"""
import json
import os
import subprocess
import sys
import urllib.request

BIN = os.environ.get("BIN", "ragcore/target/debug/ragcore")
COLLECTION = os.environ.get("RAG_COLLECTION", "rag_poc_docs")
QDRANT = os.environ.get("QDRANT_URL", "http://127.0.0.1:6333").rstrip("/")
TERM = sys.argv[1] if len(sys.argv) > 1 else "セキュリティ"


def scroll_all():
    points, offset = [], None
    while True:
        body = {"limit": 256, "with_payload": True, "with_vector": False}
        if offset:
            body["offset"] = offset
        req = urllib.request.Request(
            f"{QDRANT}/collections/{COLLECTION}/points/scroll",
            data=json.dumps(body).encode(),
            headers={"Content-Type": "application/json"},
        )
        result = json.load(urllib.request.urlopen(req))["result"]
        points += result["points"]
        offset = result.get("next_page_offset")
        if not offset:
            return points


def run_cli(*args):
    env = dict(os.environ, RAG_COLLECTION=COLLECTION)
    out = subprocess.run(
        [BIN, "query", TERM, "--mode", "keyword", "--no-answer", "--format", "jsonl", "--top-k", "200", *args],
        capture_output=True, text=True, env=env, check=True,
    ).stdout
    return [json.loads(line) for line in out.splitlines() if line.strip()]


def main():
    points = scroll_all()
    matching = [p for p in points if TERM.lower() in (p["payload"].get("text") or "").lower()]
    failures = []

    def check(label, got, expected):
        status = "ok" if got == expected else "NG"
        print(f"[{status}] {label}: got={got} expected={expected}")
        if got != expected:
            failures.append(label)

    check("no filter", len(run_cli()), len(matching))
    check(
        "--source-prefix",
        len(run_cli("--source-prefix", "rag/corpus")),
        sum(1 for p in matching if (p["payload"].get("source") or "").startswith("rag/corpus")),
    )
    check(
        "--source-exclude",
        len(run_cli("--source-exclude", "skills")),
        sum(1 for p in matching if "skills" not in (p["payload"].get("source") or "")),
    )
    check(
        "--heading-contains",
        len(run_cli("--heading-contains", "Overview")),
        sum(1 for p in matching if "Overview" in (p["payload"].get("heading") or "")),
    )

    for order, reverse in (("asc", False), ("desc", True)):
        got = [hit.get("modified") for hit in run_cli("--sort", "modified", "--order", order)]
        expected = sorted((p["payload"].get("modified") for p in matching), reverse=reverse)
        check(f"--sort modified {order}", got, expected)

    scores = [hit.get("score") for hit in run_cli("--sort", "score", "--order", "desc")]
    check("--sort score desc", all(a >= b for a, b in zip(scores, scores[1:])), True)

    if failures:
        print(f"verify-filters: {len(failures)} 件の不一致: {failures}", file=sys.stderr)
        return 1
    print("verify-filters: すべて一致")
    return 0


if __name__ == "__main__":
    sys.exit(main())
