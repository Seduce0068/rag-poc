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

- [ ] **ローカル埋め込みの次元を Qdrant 書き込み前に検証** — `ingest.rs:338,399-414`, `query.rs:80` / discovery + review / `validate_dim` が None のまま

### 優先度: 中

- [ ] **クラウド評価がローカルモデル名を成果物へ記録する** — `evaluate.rs:478-479` / discovery / 実効モデルを記録
- [ ] **`--recreate` が staging の保存ベクトルを再検証していない** — `qdrant.rs:257-262`, `ingest.rs:448-453` / discovery
- [ ] **`--recreate` が消えたチャンクの古い point を残す** — `ingest.rs:460` / review / staging の安全設計は維持
- [ ] **qrels の欠損・型不正を空値として評価する** — `evaluate.rs:345-355,382-384` / discovery
- [ ] **評価成果物の直接上書きを atomic 化** — `evaluate.rs:487-489` / discovery / 一時ファイル＋rename
- [ ] **`SearchError.attempts` にクラウド retry 回数を伝播** — `query.rs:144-153`, `cloud.rs:656-695` / discovery + review
- [ ] **markdownlint を CI ゲートへ追加** — `ci.yml:16-31`, `PENDING.md:113-125` / discovery
- [ ] **`ragcore/README.md` を現行実装へ更新** — `ragcore/README.md:19,37,55` / discovery / chrono→time、local chat 既定、stderr 出力
- [ ] **HTTP アダプタの実経路を loopback mock で統合テスト** — `qdrant.rs:525-530`, `ci.yml:26-31` / discovery
- [ ] **評価成果物にチャンク・rerank 条件を記録** — `evaluate.rs:470-486` / discovery
- [ ] **`source_matches` の basename 一致を廃止** — `evaluate.rs:170` / review / 同名別ディレクトリの誤照合
- [ ] **`env_f64` の不正値を黙って既定値に置換しない** — `config.rs:115` / review
- [ ] **Qdrant `delete_collection` の成功判定を 2xx + 404 に絞る** — `qdrant.rs:238` / review
- [ ] **マスク対象を全絶対パス・全 URL スキームへ拡張** — `cloud.rs:254-262` / review
- [ ] **`rerank_max_docs=0` で default layers を付与** — `search.rs:579` / review

### 優先度: 低

- [ ] **ingest / query の Embedder enum を共通モジュールへ集約** — `ingest.rs:297`, `query.rs` / review

## 完了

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
