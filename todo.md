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

### 優先度: 中

### 優先度: 低

## 完了

- [x] `evaluate --csv` と `--baseline` の併用を実測し、回帰失敗時も JSON/CSV が残る仕様と chat 依存モードの `error` 記録を文書化
- [x] `evaluate --csv`（クエリ別結果の CSV。simple/heldout 両対応。最小コーパスで実測）
- [x] 旧コレクションでメタデータフィルタが無言の 0 件になる問題に警告を追加（フィルタ × 複数モードの併用も実測）
- [x] 複数モードで `jsonl` / `csv` / `tsv` を解禁（`mode` 列を付与）。6 format × 単一/複数モード × `--output` の全 12 組合せで stdout とファイル一致を実測
- [x] README の CLI 節を現行機能（init / doctor / gen-qrels / format / filter / baseline）に更新
- [x] 破壊的操作の監査（`delete_collection` は staging 限定と確認）・予約接尾辞 `__staging` の拒否・`query` 節の表崩れ修復
- [x] `--recreate` の空コーパス全消失を防止（`--allow-empty` で明示許可。ガードで 13 件保全、許可時のみ 0 件化を実測）
- [x] 空コーパスによる全件削除を防止（13 件が消える事象を再現 → fail-close 化。データ保全を実測）
- [x] env の解釈統一（空文字は未設定／opt-out フラグは false・no・off も受理し、不明値はエラー）と env テストの直列化
- [x] 数値系 env の不統一を修正（`RAG_CLOUD_TIMEOUT=abc` が警告＋既定値だったのをエラーへ。空文字は未設定扱いを維持）
- [x] 出力先異常（4 経路すべて exit 1 を実測）と、空 qrels を拒否するガード（`evaluate` と `doctor` の両方）
- [x] `#![forbid(unsafe_code)]` を lib/bin に追加（意図的な `unsafe` 追加がコンパイルエラーになることを実測）
- [x] テスト外の panic 候補を点検（`unreachable!` 2 箇所を Err へ、残り 5 箇所は検査済みと PENDING に記録）
- [x] `scripts/qdrant-cleanup-preview.sh`（候補表示のみ・削除しない）と整理手順の文書化
- [x] クラウド埋め込みの実経路を最小コーパスで検証（dense 検索・heading フィルタ・チェックポイント）し、429 対処とともに文書化
- [x] Qdrant 実接続経路の手動検証（keyword 動作 / dense 失敗 / ingest 失敗時に部分コレクションを残さない）と手順の文書化
- [x] 異常系の終了コード一巡（すべて 1 で一貫）と CLI テスト追加（エラー経路・heldout-limit 0、CLI 9 件）
- [x] `op` モード 11 種の入出力表を docs に追加し、全種を実測。`rrf_fuse` がスカラー ID を `null` に潰す罠を修正
- [x] 三者突き合わせ（環境変数 42/42、CLI オプション全 6 サブコマンド、op 11 種が一致）と終了コード節の追加
- [x] `ragcore/tests/cli.rs`（CLI 統合テスト 6 件: help / init / gen-qrels / 未知 format / 同一パス評価）
- [x] 未使用エイリアス 27 個の削除と `doctor` の終了コード集約（`Result<i32>` → main が exit）
- [x] `doctor --qrels` の `qrels_sources` チェック（存在しない relevant_sources を実測で検出）
- [x] ヒットの重複排除（source+text、最高スコアを残す）と `.txt` 対応（ingest と gen-qrels を実測）
- [x] `query --output`（stdout とファイルが同一内容、単一・複数モード両対応）
- [x] `query --min-score`（非有限値はエラー、実測で 3 件 → 0 件）
- [x] `evaluate --baseline` と `--output` の同一パス拒否、複数モード markdown の回答表示、空コーパスの `gen-qrels` 拒否
- [x] `gen-qrels`（コーパスから qrels 雛形を生成、`doctor --qrels` を通過、6 エントリを実測）
- [x] 後片付け手順を CONTRIBUTING に追加
- [x] ingest の差分削除（`RAG_INGEST_PRUNE`、削除ファイル 12 chunk を実測で prune、truncated 時は fail-close）
- [x] `doctor --format text`（`[status] name: message` + エラー時の hint）
- [x] CI とローカルの煙テストを `scripts/ci-smoke.sh` に一本化（冪等）
- [x] `query --mode` のカンマ区切り比較出力（未知モード・非対応 format はエラー）
- [x] 空 workspace の罠対応（gitignore `/target/`・`.env`、pre-commit clippy を CI と同一、CONTRIBUTING に manifest-path 必須を明記）
- [x] hit のスコア内訳（`base_score` / `llm_score` / `final_score` / `reranked_by_llm`）
- [x] `evaluate --baseline` の nDCG@10 比較（`--max-ndcg-drop`、214 + 26 tests）
- [x] `doctor --qrels`（スキーマと型の単独検証、不正時 exit 1）
- [x] ingest の進捗表示（`embedded n/total` / `upserted n/total`）・`run_init` の CLI テスト・doctor のパス相対化（214 + 25 tests）
- [x] `--top-k` / `RAG_TOP_K` の上限 1000（0 は未指定のまま、超過は明示エラー）
- [x] `query --no-answer`（chat を呼ばず検索のみ）と `summary` の heldout 集約（213 tests）
- [x] 日付検証の厳密化（2026-99-99 を拒否）と CI スモーク拡張（全サブコマンド `--help` + init 生成）
- [x] `evaluate` の `summary.recall_rates`（モード別 recall 率）と `--baseline` の集計共通化（212 tests）
- [x] 422（content safety）を `embed_failure_message` で分類し対処を案内（211 tests）
- [x] `doctor` の埋め込み接続チェック（local `/v1/models`・cloud `/models`、到達不能を実測で検出）
- [x] `query --format csv` / `tsv`（RFC 4180 クォート、実出力で確認、210 + 22 tests）
- [x] `RAG_INGEST_CHECKPOINT` を既定有効へ（2 回目実行で 76 件全スキップを実測）
- [x] `doctor` のコレクション差分チェック（`diff_collections`、未使用 15 件を実測で検出）
- [x] 更新日時メタデータ（`payload.modified`）と `query --modified-after`（Gemini 埋め込みで実測、210 + 19 tests）
- [x] 設定エラー文言に復帰手順を追加（プリセット一覧・タイムアウト範囲・https 指定）と doctor の suggestion 強化
- [x] 見出しメタデータ（payload.heading）と `query --heading-contains`（Gemini 埋め込みで実測）
- [x] 評価の回帰比較（`evaluate --baseline` / `--max-recall-drop`、モード別 recall 率で fail-close、210 + 17 tests）
- [x] `query --source-prefix` による source 接頭辞フィルタ（検索後・クライアント側）
- [x] 引用の構造化（`extract_citations`、範囲外は fail-close、JSON の `citations` へ出力、210 tests）
- [x] `query --format text|json|jsonl|markdown` を追加（`--json` は別名として維持、207 + 14 tests）
- [x] `ragcore init --preset`（local / gemini / nvidia / opencode-go、`<SET_ME>` プレースホルダ）と doctor 連携を実測（207 + 12 tests）
- [x] `ragcore doctor`（config/corpus/qdrant/collection/cloud を JSON 診断）と次元不一致の文言改善（207 + 8 tests）
- [x] `RAG_PRESET`（gemini / opencode-go / nvidia）と README のクラウド手順を実態に合わせて再構成（206 tests）
- [x] 既定コーパスを `corpus-subset` へ変更・429 バックオフにジッタ追加・質問長エラーに上限値（203 tests）
- [x] markdownlint を CI ゲートへ追加（`extra_gates` + pre-commit、CI success で確認済み）
- [x] keyword 検索の日本語 2-gram を opt-in で追加（`RAG_KEYWORD_NGRAM`）
- [x] Gemini `gemini-embedding-001` と NVIDIA NIM 無料埋め込みで e2e 実測・部分 index 許容（203 tests）
- [x] クラウド埋め込みの `input_type` 対応・空チャンク除外・console キーレスで e2e 実測（202 tests）
- [x] クラウド実 API の usage 照合（キーレス認証で実測・`cloud.rs` に回帰テスト追加、198 tests）
- [x] recreate 段階別失敗ログ・encoding_format・Qdrant scroll 上限の設定可能化（196 tests）
- [x] evaluate への usage/レイテンシ/repeat 記録と check_eval_results のサイズ上限（194 tests）
- [x] `--recreate` の削除保証と docs 記述を統一 — 削除後の再 scroll と残存 ID サブセット検証を追加し、検証失敗時は staging を残して Err（`docs/explanation.md:431` / `ingest.rs`）
- [x] collect_markdown 走査上限・Config 非空検証・write_atomic 一意化（193 tests）
- [x] ingest チェックポイント（opt-in）・retry_after backoff・chat session_id・RRF キー正規化（184 tests）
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
- `simple_queries` の `source_matches` 統一は却下（qrels.json の expected は検索語で heldout のファイル名とは意味が異なるため、部分一致契約を維持）
