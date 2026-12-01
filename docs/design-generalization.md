---
type: Design
title: "汎用化・容易化・機能拡充の設計提案"
description: "rag_poc（Rust 製 RAG CLI ragcore）を他コーパス・他プロバイダへ広げ、導入と運用を軽くし、機能を足すための段階的な設計提案。"
tags:
  - rag
  - design
  - cli
  - provider
  - ux
generated:
  by: "swarm-coding:design"
  at: "2026-12-01T23:40:00+09:00"
verified:
  - by: "human:lead"
    at: "2026-12-01T23:40:00+09:00"
status: "draft"
---

## この文書の目的

`ragcore` は現状、特定のコーパス・特定のローカル環境・特定のモデル構成に最適化されている。
本提案は次の 3 軸で改善案を整理し、実装の順序と受け入れ条件を決める。

1. 汎用化: 他のコーパス・他の埋め込みプロバイダ・複数コレクションへ広げる
2. 容易化: 導入から最初の検索までの手順と、失敗からの復帰を軽くする
3. 機能拡充: 検索・評価・出力の実用機能を足す

本書は提案であり、実装は含まない。採否は末尾の「実装フェーズ」に従う。

## 現状の確認（実測）

根拠は現行コードと docs の該当行。

- 既定コーパスが `passkey-gateway/docs` で、現行リポジトリに存在しない
  （`ragcore/src/config.rs:285`, `docs/reference.md:135`）。
- 環境変数は `docs/reference.md:122-190` に 33 件が記載され、`config.rs` が読む分を含めると
  さらに増える。`--help` に出るのは `corpus_dir` / `collection` / `top_k` 程度
  （`ragcore/src/main.rs:24-51`）。
- 次元が二重管理。`RAG_VECTOR_SIZE`（ローカル・Qdrant）と
  `RAG_CLOUD_EMBED_DIMENSION`（クラウド）が一致していないと起動時に落ちる
  （`ragcore/src/config.rs:535-542`）。
- 設定は単一 `collection` 前提（`ragcore/src/config.rs:292`）。
- 評価は 4 モード固定・固定 k（`ragcore/src/evaluate.rs:11-12`）。
- `query` は常に chat 生成を実行する（`ragcore/src/main.rs:103`）。
  埋め込み専用の llama-server だと `answer_error` になる。
- 増分投入は opt-in（`RAG_INGEST_CHECKPOINT`、既定無効、`ragcore/src/config.rs:289`）。
- クラウド埋め込みは `input_type` と部分 `index` の省略に対応済み
  （`ragcore/src/cloud.rs`）。Gemini / NVIDIA NIM の無料枠で e2e 実測済み。

## 1. 汎用化

### 1.1 プロバイダプリセット（高・S）

`RAG_CLOUD_BASE_URL` / `RAG_CLOUD_EMBED_MODEL` / `RAG_CLOUD_EMBED_DIMENSION` /
`RAG_CLOUD_INPUT_TYPE_*` / `RAG_CLOUD_ENCODING_FORMAT` を 1 つの名前でまとめる。

- 新設: `RAG_PRESET`（例: `gemini` / `nvidia-nim` / `local-ruri` / `opencode-go`）
- 解決順: 明示 env（個別指定） > プリセット > 既定値。個別 env は現行どおり有効。
- プリセット定義は Rust の定数表に置き、設定ファイルを持たない
  （設定ファイル乱立はアンチパターン。先行事例でも設定は 1 箇所に集約されている）。
- 受け入れ条件: プリセットのみで `ingest` と `query` が通り、個別 env 併用時は
  個別 env が勝つことをテストで固定する。既存 203 テストは不変。

### 1.2 次元の一元化（高・S）

`RAG_VECTOR_SIZE` を唯一の正とし、クラウド側の次元は「モデル既定 + 明示上書き」から
自動解決する。`RAG_CLOUD_EMBED_DIMENSION` は非推奨として残す。

- **fail-close は弱めない**。不一致は現行どおり起動時エラーとし、文言に
  「どちらをいくつに合わせるか」を入れる。警告へ格下げするのは移行期間の
  「非推奨 env を使っている」通知だけで、次元不一致そのものは常にエラーとする。
- 実装順は 1.1（プリセット）を先、1.2 を後に置く。プリセット解決が次元解決の
  入力になるため、逆順にすると解決ロジックを二度書き直すことになる。
- コレクションに保存済みの次元と設定が違う場合は `doctor`（1.5）で検出する。

### 1.3 複数コレクション（中・M）

`--collection` は既にあるため、設定を「名前付きプロファイル」に広げる案は採らない。
代わりに `RAG_COLLECTION` の切り替えを前提に、**コレクションごとの qrels と
評価結果の対応**だけを明示する（`evaluate` の出力に `collection` が既にある）。

- 受け入れ条件: 同一プロセスで複数コレクションを跨がないことを明文化し、
  `doctor` が「設定中のコレクション」と「存在するコレクション一覧」の差分を出す。

### 1.4 言語非依存化（中・M）

日本語前提は `RAG_EMBED_PREFIX_*`（Ruri 系の `クエリ:` / `文章:`）と
`RAG_KEYWORD_NGRAM` の 2 箇所に閉じている。プリセット側へ移し、
既定は空（prefix なし・n-gram 無効）とする。

- 受け入れ条件: 既存の Ruri 利用時のみ prefix が付き、他プリセットでは付かない。

### 1.5 `ragcore doctor`（高・M）

設定・接続・次元・コレクション整合を検査し、直し方を返す読み取り専用コマンド。

- 検査項目: コーパス存在、Qdrant 接続、コレクション有無と次元、埋め込み接続
  （local/cloud の別）、`RAG_VECTOR_SIZE` とコレクション次元の一致、qrels の存在。
- 出力: JSON（`{"checks":[{"name","status","message","suggestion"}]}`）。
  秘密値・URL 全体は出さない（既存のマスク方針を維持）。
- 受け入れ条件: 各検査が純粋関数として単体テスト可能で、実接続は 1 回だけ試す。

## 2. 容易化

### 2.1 `ragcore init --preset`（高・S）

`.env` を生成する。値はプリセットから作り、既存ファイルは上書きしない。
API キーはプレースホルダ（`<SET_ME>`）を書き、値を書かない。

- 受け入れ条件: 生成した `.env` を読み込むと `doctor` が「キー未設定」以外を通す。

### 2.2 既定値の見直し（高・S）

`RAG_CORPUS_DIR` の既定を、実在する `corpus-subset` へ変える。
未設定で `ingest` したときに「存在しない旧パスを走査する」事故をなくす。

- 受け入れ条件: 既存テストのうち既定値前提のものを新しい既定へ更新し、
  外部コーパス拒否の挙動は不変であることを固定する。

### 2.3 エラー文言の統一（中・S）

すべての設定エラーに「何を設定すれば直るか」を入れる。
例: `RAG_QUESTION_MAX_CHARS` 超過時に上限値と短縮の案内を出す。

- 秘密値を出さない制約は維持（既存テストで固定済み）。

### 2.4 README の再構成（中・S）

前提（Rust / Qdrant / llama-server か クラウドか）を明示し、
「埋め込みのみ」「chat 込み」「フルクラウド」の 3 シナリオに分ける。
`query` が常に chat を呼ぶ事実を明記する。

## 3. 機能拡充

| 機能 | 優先 | 規模 | 要点 |
| --- | --- | --- | --- |
| 出力形式の拡充（`--format jsonl` / `--format markdown`、スコア内訳） | 中 | S | 既存 hits スキーマは維持し、追加フィールドのみ |
| 引用の構造化（`citations: [{index,source}]`） | 中 | M | `answer` は維持。範囲外引用は空にして `answer_error` |
| メタデータフィルタ（source 接頭辞・見出し・日付） | 中 | M | まずクライアント側、次に Qdrant filter |
| 評価の回帰比較（`--baseline` / しきい値） | 中 | M | `check_eval_results` と併用し CI ゲート化 |
| 429 バックオフ強化（Retry-After 尊重） | 高 | S | 無料枠の実測で 429 を確認済み |
| レート制御（リクエスト予算） | 中 | M | 無料枠前提の安全弁。超過は fail-close |

### 採用しない案

- **HTTP サーバモード**: 認証・TLS・レート制限・DoS 対策が必要になり、
  現行のセキュリティ境界（loopback 既定・endpoint 検証・秘密非出力）を大きく広げる。
  既存の stdin JSON op モードで代替できるため不採用。
- **設定ファイルの導入**: env 50 個の整理はプリセットで足りる。
  設定ファイルは「どこが正か」を曖昧にするため不採用（先行事例のアンチパターン）。
- **マルチクエリ拡張の既定化**: LLM コストとレイテンシが増える。opt-in で効果を測ってから。

## 実装フェーズ

1. **P1（早期・低リスク）**: 2.2 既定値 → 1.1 プリセット → 1.2 次元一元化 →
   429 バックオフ → 2.3 エラー文言（この順で実装する。1.2 は 1.1 の解決結果を使う）
2. **P2（導入体験）**: 1.5 `doctor`、2.1 `init`、2.4 README
3. **P3（機能）**: 出力形式、引用構造化、フィルタ、評価回帰

各フェーズで `cargo fmt --check` / `cargo test --locked` /
`cargo clippy --all-targets --locked -D warnings` / markdownlint / Betterleaks を通す。

既存の fail-close は変更しない。具体的には、走査上限での `Err`
（`ingest.rs` の `collect_markdown`）、staging 昇格の 3 条件同時成立
（`may_delete_original`）、引用の範囲外拒否（`citations_in_range`）、
次元不一致の起動時エラーを、新機能の追加によって緩めない。

## 未解決点

- プリセットの命名と既定プリセットの有無（無設定時に何を使うか）。
- 複数コレクションを本気で扱うか、単一コレクション前提を明文化して終えるか。
- `evaluate` の summary 集約（現状は空オブジェクト）をいつ埋めるか。
