---
type: Todo
title: "rag_poc 残タスク（バックログ補充 2026-11-28）"
description: "swarm-todo-discovery / swarm-project-review の R6 集約による残タスク一覧"
tags:
  - todo
  - rag
  - rust
generated:
  by: "lead/cross-skill-r6"
  at: "2026-11-28T17:20:00+09:00"
verified: []
status: draft
---

## 進行中

（なし）

## 未着手

### 優先度: 高

- [ ] **クラウド実 API の usage 照合（ユーザー承認待ち）** — `PENDING.md:98-102` / discovery / 実 RUN と Console Usage export の突き合わせ。承認前に実行しない

### 優先度: 中

- [ ] **markdownlint を CI ゲートへ追加（共有ワークフロー側の承認待ち）** — `ci.yml:16-31`, `PENDING.md:113-125` / discovery / まず pre-commit に追加可能
- [ ] **ingest にチェックポイント再開／差分投入を opt-in で追加** — `docs/explanation.md:426,105` / discovery
- [ ] **`--recreate` の削除保証と docs 記述を統一** — `docs/explanation.md:432`, `ingest.rs:707-725` / discovery
- [ ] **evaluate に usage / レイテンシ / repeat を記録** — `evaluate.rs:576`, `docs/explanation.md:443` / discovery
- [ ] **chat の session_id を実行単位で設定可能に** — `query.rs:188,344` / discovery / 既定は `ragcore-session` 維持
- [ ] **`retry_after` の HTTP-date で 60 秒固定待ちを解消** — `cloud.rs:228-235,832-834` / discovery / backoff フォールバック
- [ ] **RRF の fusion キーを `str(id)` 相当へ正規化** — `search.rs:179` / review
- [ ] **`simple_queries` の expected 照合を `source_matches` に統一** — `evaluate.rs:487` / review
- [ ] **`collect_markdown` に走査上限と VCS ディレクトリ除外を追加** — `ingest.rs:430` / review
- [ ] **`--recreate` 昇格の複数 HTTP 途中失敗を検出可能に** — `ingest.rs:695` / review
- [ ] **`check_eval_results` にファイルサイズ上限を追加** — `main.rs:324` / review
- [ ] **keyword 検索の日本語トークナイズを opt-in で追加** — `search.rs:30-65` / discovery / 採用可否は ai-selection で調査

### 優先度: 低

- [ ] **`encoding_format` をクラウド埋め込みリクエストへ追加** — `cloud.rs:43-52` / discovery
- [ ] **`Config::validate` に collection / モデル名 / rerank style の非空検証を追加** — `config.rs:404` / review
- [ ] **`write_atomic` の一時ファイル名を PID/nonce 付きへ** — `evaluate.rs:431` / review
- [ ] **Qdrant scroll のページサイズ・上限を設定可能化** — `qdrant.rs:25` / review

## 完了

- [x] ingest / query の Embedder を共通モジュールへ集約（178 tests / CI 条件 clippy 0）
- [x] source_matches 厳格化・loopback mock 統合テスト・マスク拡張・SearchError.attempts 伝播（178 tests）
- [x] 評価成果物の実効モデル・qrels 厳密化・atomic 書き込み・条件記録、recreate 保存ベクトル検証と古い point 削除（166 tests）
- [x] ローカル埋め込みの次元を Qdrant 書き込み前に検証（166 tests）
- [x] lib.rs をファサード化（ingest/search/evaluate/gate へ分離、公開 API 維持 / 163 tests）
- [x] RFC3339 実在日時・非有限値拒否・未使用 pub 整理・Cargo メタデータ・pre-commit（163 tests）
- [x] sha2/blake2 0.11 移行・docs 予約ファイル形式・実装済み項目の todo 整理（157 tests / audit 通過）
- [x] 型付き RagError・evaluate 統合テスト・CLI/op エラー出力統一（156 tests）
- [x] Usage CLI JSON 公開・cloud retry 構造化ログ・マスク境界共通化（147 tests）
- [x] CI audit input 追加・reqwest rustls-tls 化・OKF メタデータ/PENDING 現行化（141 tests / audit 通過）
- [x] fingerprint 境界・unreachable 置換・孤立 pyc 削除とクイックスタート修正（141 tests）
- [x] staging 重複 ID 拒否・埋め込み index 検証・LLM スコア不全扱いを修正（133 tests）
- [x] 検証済み Endpoint 型を全 HTTP アダプタへ適用（redirect 無効化含む / 120 tests）
- [x] `--recreate` を staging コレクション方式へ変更（116 tests）
- [x] ingest の読み取り・チャンク化失敗を fail-close 化（112 tests）
- [x] `chrono` を `time` へ置換し RUSTSEC-2026-0543 を解消（cargo audit 通過 / 109 tests）
- [x] Qdrant レスポンスの構造検証と truncated 伝播（109 tests）
- [x] 範囲外 citation を `answer_error` に記録（`c7bb68f` / 105 tests / CI success）
- [x] ローカル llama.cpp chat と回答検証を追加（`50c2646`）
- [x] コーパス範囲制限と公開ゲート fail-close を追加（`a65f2f6`）
- [x] hybrid-rerank・回答生成・cloud chat を追加（`e27f6be`）

## メモ

- 観点: ST / FG / TQ / DP / VU / AR / ER / IV / OB / DC（10 観点並列）
- モデル: discovery = `beam-free`、review = `hungerg-free`（いずれも 0 USD）
- 同一根拠は統合済み（例: Qdrant 部分結果は ER/AR/OB を 1 件に集約）
- 推測_only の指摘は採用せず、根拠 `path:line` を親が確認できた項目のみ記載
- 2026-11-30 バックログ補充: discovery = `hungerg-free`、review = `beam-free`（各 10 件、0 USD）
- 同一根拠（ローカル次元不一致 / SearchError.attempts）は discovery + review を 1 件へ集約
- `push_error` の mode 無視は旧 Python の dedup 契約（既存テストが明示）のため却下
- 2026-11-30 2回目バックログ補充: discovery = `hy4-flash-free`、review = `beam-free`（各 10 件、0 USD）
- qrels 非文字列黙殺と別名関数乱立は既に対応済み（`strict_string_array` / `#[cfg(test)]`）のため却下
