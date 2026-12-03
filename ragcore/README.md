---
type: Reference
title: ragcore — Rust のみの RAG ライブラリ / CLI
description: RAG の投入・検索・評価を unsafe なしで実装した Rust crate。
tags: [rust, rag, cli]
generated:
  by: "team:rag-poc"
  at: "2026-11-28T01:00:00+09:00"
verified:
  - by: "agent:metadata-cleanup-impl"
    at: "2026-11-29T14:40:06+09:00"
status: "stable"
stale_after: "2027-02-28T00:00:00+09:00"
---

## 概要

`ragcore` は llama.cpp (llama-server) + Qdrant を使う RAG を Rust だけで実装した crate です。
`unsafe` は使用していません。依存は `serde` / `serde_json` / `sha2` / `blake2` /
`reqwest` / `clap` / `url` / `time` です。

## CLI サブコマンド

```bash
ragcore ingest     # コーパスを Qdrant へ投入する
ragcore query      # 質問して検索・回答
ragcore evaluate   # qrels に対する recall / nDCG の測定
ragcore doctor     # 設定・接続・コレクションの診断
ragcore init       # プリセットから .env を作る
ragcore gen-qrels  # qrels の雛形を生成する
ragcore compare    # 2 つの評価結果をモード別に比較する
ragcore stats      # コレクションの件数・状態を表示する
ragcore config     # 実効設定を表示する（text / json。秘密値は含めない）
```

## op 一覧

| op | 必須入力フィールド | 出力 |
| --- | --- | --- |
| `chunk` | `text`, `chunk_size`, `overlap` | チャンク文字列の配列 |
| `cosine` | `a`, `b` (数値配列) | コサイン類似度 (数値) |
| `cosine_batch` | `pairs` (ベクトルペア配列) | コサイン類似度の数値配列 |
| `distribution` | `scores` (数値配列) | `{"min","max","mean","stdev"}` |
| `recall` | `relevant`, `retrieved`, `k` | hit@k (0.0 / 1.0) |
| `ndcg` | `relevant`, `retrieved`, `k` | nDCG@k (6 桁丸め) |
| `latency` | `samples` (数値配列) | `{"count","avg","median","min","max","stdev"}` |
| `fingerprint` | `paths` | `{"count","sha256"}` |
| `point_id` | `source`, `chunk_index` | u64 ID |
| `check_eval_results` | `paths` | `{"ok","checked","failed","diagnostics"}` |
| `rrf_fuse` | `rankings`, `top_k` | RRF 統合後の配列 |

`check_eval_results` は成果物の必須キー・禁止キー・`generated_at` の UTC を検査し、
diagnostics にはファイル名とキー名のみ含めます（値は含めない）。

## モジュール

| ファイル | 役割 |
| --- | --- |
| `config.rs` | 環境変数と検証 |
| `llama.rs` | llama-server の OpenAI 互換 `/v1/embeddings` |
| `cloud.rs` | opencodeGO の `/embeddings`（`RAG_CLOUD_ENABLED=1` のときだけ生成） |
| `qdrant.rs` | コレクション／points API |
| `search.rs` | keyword / RRF / rerank の純粋計算 |
| `ingest.rs` | コーパス走査・投入 |
| `query.rs` | 検索モードの統合 |
| `evaluate.rs` | qrels 評価と成果物生成 |
| `doctor.rs` | 設定・接続・コレクションの診断と `stats` |
| `embedder.rs` | 埋め込みの共通インターフェース（local / cloud の切替） |
| `gate.rs` | エラーの分類（`error_code` / `retryable`）と公開ゲート |
| `fsutil.rs` | 原子的な書き込み・出力先の検査 |
| `render.rs` | 出力の整形とファイル書き出し |
| `main.rs` | CLI の引数解析と各コマンドの配線 |
| `lib.rs` | 指標計算 op |

## 検証コマンド

```bash
# まとめて通す（リポジトリ直下から）。fmt / build / test / clippy / rustdoc / markdownlint /
# shellcheck / ci-smoke / docs drift / e2e / secrets を順に実行する。
bash scripts/verify-all.sh

# 個別に走らせるとき（`--locked` と `--all-targets` を忘れない）
cargo fmt --manifest-path ragcore/Cargo.toml -- --check
cargo test --manifest-path ragcore/Cargo.toml --locked
cargo clippy --manifest-path ragcore/Cargo.toml --all-targets --locked -- -D warnings
```
