#!/usr/bin/env python3
"""evaluate の recall / nDCG@10 を独立実装で再計算して突き合わせる。

使い方:
  RAG_COLLECTION=<投入済みコレクション> python3 scripts/verify-metrics.py <qrels.json>

前提: Qdrant が動いていること。qrels は evaluate が読める形式（simple_queries / heldout_queries）。
定義は docs/reference.md と実装に合わせる:
  - recall@k = 上位 k 件に正解が 1 件でも含まれれば 1（query 単位の hit）
  - nDCG@k   = 正解を小文字化してユニーク化した数を理想とし、DCG は各正解を 1 回だけ加点
"""
import json
import math
import os
import subprocess
import sys

BIN = os.environ.get("BIN", "ragcore/target/debug/ragcore")
COLLECTION = os.environ.get("RAG_COLLECTION", "rag_poc_docs")
K = 10


def matches(source: str, expected: str) -> bool:
    """source が正解文字列に一致するか（パス末尾の一致も許す）。"""
    s, e = source.lower(), expected.lower()
    return s == e or s.endswith("/" + e) or e in s


def ndcg(relevant, retrieved) -> float:
    head = retrieved[:K]
    credited = []
    dcg = 0.0
    for index, source in enumerate(head):
        rank = index + 1
        for expected in relevant:
            key = expected.lower()
            if key in credited:
                continue
            if matches(source, expected):
                credited.append(key)
                dcg += 1.0 / math.log2(rank + 1.0)
                break
    ideal = len({r.lower() for r in relevant})
    ideal = min(ideal, K)
    if ideal == 0:
        return 0.0
    idcg = sum(1.0 / math.log2(rank + 1.0) for rank in range(1, ideal + 1))
    return dcg / idcg if idcg else 0.0


def recall(relevant, retrieved) -> float:
    return 1.0 if any(matches(s, e) for s in retrieved[:K] for e in relevant) else 0.0


def query_hits(question: str, mode: str):
    env = dict(os.environ, RAG_COLLECTION=COLLECTION)
    out = subprocess.run(
        [BIN, "query", question, "--mode", mode, "--no-answer", "--format", "jsonl", "--top-k", str(K)],
        capture_output=True, text=True, env=env, check=True,
    ).stdout
    return [json.loads(line).get("source", "") for line in out.splitlines() if line.strip()]


def main():
    qrels_path = sys.argv[1]
    qrels = json.load(open(qrels_path, encoding="utf-8"))
    mode = os.environ.get("MODE", "keyword")

    # evaluate は simple と heldout を別々に集計する（混ぜない）。
    simple = [(e["query"], e.get("expected", [])) for e in qrels.get("simple_queries", [])]
    heldout = [(e["query"], e.get("relevant_sources", [])) for e in qrels.get("heldout_queries", [])]
    if not simple and not heldout:
        print("verify-metrics: qrels にクエリがありません", file=sys.stderr)
        return 1

    def average(pairs, score):
        return sum(score(rel, query_hits(q, mode)) for q, rel in pairs) / len(pairs) if pairs else None

    expected_recall = average(simple, recall)
    expected_heldout_recall = average(heldout, recall)
    expected_ndcg = average(heldout, ndcg)

    work = os.environ.get("WORK", "/tmp/verify-metrics")
    os.makedirs(work, exist_ok=True)
    artifact = os.path.join(work, "eval.json")
    subprocess.run(
        [BIN, "evaluate", "--qrels", qrels_path, "--mode", mode, "--output", artifact],
        check=True, capture_output=True, text=True,
    )
    ev = json.load(open(artifact, encoding="utf-8"))
    got_recall = ev["summary"]["recall_rates"].get(mode)
    got_heldout_recall = ev["summary"].get("heldout_recall_rates", {}).get(mode)
    got_ndcg = ev["summary"].get("heldout_ndcg_rates", {}).get(mode)

    failures = []
    def check(label, got, want):
        ok = got is not None and abs(float(got) - want) < 1e-6
        print(f"[{'ok' if ok else 'NG'}] {label}: got={got} expected={want:.6f}")
        if not ok:
            failures.append(label)

    if expected_recall is not None:
        check("recall (simple)", got_recall, expected_recall)
    if expected_heldout_recall is not None:
        check("recall (heldout)", got_heldout_recall, expected_heldout_recall)
    if expected_ndcg is not None:
        check("nDCG@10 (heldout)", got_ndcg, expected_ndcg)

    if failures:
        print(f"verify-metrics: {len(failures)} 件不一致: {failures}", file=sys.stderr)
        return 1
    print("verify-metrics: 一致")
    return 0


if __name__ == "__main__":
    sys.exit(main())
