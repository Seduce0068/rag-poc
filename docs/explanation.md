---
type: Explanation
title: "rag_poc 設計判断の説明"
description: "ローカル RAG 検証 PoC の構成・ハイブリッド検索・モデル比較の設計理由と既知の制限を、README の各章を根拠に説明する。"
tags:
  - rag
  - explanation
  - hybrid-search
  - embedding
  - ollama
  - qdrant
  - japanese
generated:
  by: "team:eh-explanation"
  at: "2026-11-26T21:40:00+09:00"
verified:
  - by: "human:lead"
    at: "2026-11-26T21:41:00+09:00"
status: "stable"
stale_after: "2026-12-26T00:00:00+09:00"
---

## この文書の目的と位置づけ

`rag_poc/README.md` が現行 Rust CLI の入口である。本書は旧 Python 実装の
設計判断・実測結果を保持する背景資料であり、CLI・環境変数・出力形式については
現行 Rust 実装に合わせて記載する。現行仕様の正は `ragcore/src/` である。

既存の見出しとリンクを維持するため、旧 Python 時代の名称を残した節がある。
その場合も本文中に現行実装との違いを明記する。数値・相対パス・コマンドのうち
旧 Python 固有の条件は歴史資料として扱い、現行 Rust で再現できる例は
`ragcore` コマンドに置き換える。

旧 Python 時代の主な根拠は分割前 README スナップショット
（`/tmp/README-full-backup.md`）の次の 6 章である。

- `## 構成図（テキスト）`
- `## 検索モード`（設計背景のみ）
- `## 既知の制限`
- `## モデル比較実験`
- `## 別ドメインベンチマーク`
- `## 入力と設定の検証`

## 構成の設計判断

### ローカル Ollama と Qdrant を既定にした理由

見出しは旧 Python 時代の名称を保持している。現行の既定は Ollama ではなく
llama-server（llama.cpp）と Qdrant である。埋め込みと回答生成を llama-server、
ベクトル検索を Qdrant が担う。クラウドは `RAG_CLOUD_ENABLED=1` の opt-in とし、
既定はローカルを維持する。既定の loopback 構成では外部送信も token 課金も
発生しない。

データの流れは `corpus/*.md` → `ragcore ingest`（`ingest.rs` のチャンク分割）
→ `llama.rs` の `/v1/embeddings`（または `cloud.rs` の `/embeddings`）
→ Qdrant コレクション `rag_poc_docs`（Cosine / 既定 2048 次元）
→ `ragcore query`（4 モード）→ 再ランク / 回答生成（`/v1/chat/completions`）
→ `ragcore evaluate` → `--output` で指定した JSON である。

### 共通クライアントと設定の一元化

`config.rs` が接続先・モデル・チャンク設定を一元管理し、各値は環境変数で
上書きできる。`llama.rs` はローカル埋め込み / chat を共通化し、`cloud.rs` は
opencodeGO の埋め込み / chat、リトライ、usage の内部蓄積を担当する。
prefix・次元検証・接続先検証を一箇所で管理するのは、モデル差と API 差を
呼び出し側へ漏らさないためである。ローカル経路に旧 Ollama API への
フォールバックはない。

ローカル埋め込みの次元は `RAG_VECTOR_SIZE` を明示する。Ruri 系は 768、
`qwen2.5:3b` は 2048 を設定する。クラウド経路だけは明示次元・移行期互換の
複数形・既知モデル表の順で期待次元を解決し、`RAG_VECTOR_SIZE` との一致を検証する。

### Rust の段階的導入

見出しは旧 Python 時代の移行判断を残すが、現行実装は Rust のみである。
Rust バイナリは `ragcore/target/debug/ragcore` に生成され、Python bridge や
Python へのフォールバックはない。stdin JSON op は 11 件（`chunk` / `cosine` /
`cosine_batch` / `distribution` / `recall` / `ndcg` / `latency` /
`fingerprint` / `point_id` / `check_eval_results` / `rrf_fuse`）である。

本番経路は Rust 関数を直接呼ぶ。`ingest` は `chunk_text` / `point_id`、
`query` は `rrf_fuse`、`evaluate` は `recall_at` / `ndcg_at` を使う。
`cosine` / `cosine_batch` / `distribution` / `latency` / `fingerprint` は
op モードで利用できるが、現行の検索・評価 CLI からは呼ばれない。
`check_eval_results` は成果物検査用の独立 op である。

### 入力と設定の検証が設計に与える影響

`config.rs` はチャンクサイズ・重なり、取得件数、質問最大文字数、ベクトル次元、
タイムアウト、接続先、クラウド設定を検証する。`RAG_QUESTION_MAX_CHARS`
（既定 2000）を超過した質問は `query` CLI が拒否する。

再ランク / 回答生成は `<question>` / `<chunk>` タグ内の値をエスケープする
（`&` `<` `>` `"`）。指示は system ロールに固定し、ユーザーロールには
タグ付きデータだけを置く。タグ内の文章を指示として扱わない設計である。
再ランク / 回答のエラーは `mask_error_message()` でマスクし、検索エラーと
回答生成エラーを分離する。

接続先は既定でループバック（`127.0.0.1` / `::1` / `localhost`）のみ許可し、
リモート URL は `RAG_ALLOW_REMOTE_ENDPOINTS=1` と許可ホスト、https が必要。
オプトインすると質問文・チャンク本文・ベクトルがそのホストへ送信されるため、
信頼できるホスト以外への変更は避ける。コーパスも既定ではリポジトリ配下のみで、
外部ディレクトリは `RAG_ALLOW_EXTERNAL_CORPUS=1` の明示的な opt-in が必要である。

現行 `ingest` にチェックポイント再開はない。毎回すべてを再埋め込み・再投入する。
`--recreate --yes` は staging へ全件投入し、読戻しとベクトル照合が成功した
ときだけ元コレクションへ昇格する。

## 検索モードの設計判断

### 4 モードの役割分担

| モード | 動作 |
| --- | --- |
| `dense` | 質問を埋め込み、Qdrant でコサイン類似度の意味検索 |
| `keyword` | 全ポイントを scroll し、語の中包含一致でスコア化 |
| `hybrid` | dense と keyword の順位を RRF (k=60) で統合 |
| `hybrid-rerank` | hybrid の上位 `RAG_RERANK_MAX_DOCS` 件（既定 5）を chat で再ランクし全件を返す |

現行の chat は既定では llama-server、`RAG_CLOUD_CHAT_ENABLED=1` のときだけ
opencodeGO を使う。再ランク失敗時は元順・元スコアを保ち、`errors` に記録する。

### なぜハイブリッドが必要だったか

以下は旧 Python 実装による 88 ファイル／2200 チャンク（`rag_poc_full`）・
held-out 9 クエリ・repeat=10（ウォームアップ 1 回＋10 回計測＝60 サンプル）の
ベースラインである。`dense` は recall@10 / nDCG@10 ともに 0.0 だった。

| モード | recall@10 | nDCG@10 | レイテンシ平均 | 中央値 | 標準偏差 |
| --- | --- | --- | --- | --- | --- |
| `dense` | 0.0 | 0.0 | 0.183 秒 | 0.182 | 0.017 |
| `keyword` | 1.0 | 0.7681 | 0.045 秒 | 0.044 | 0.006 |
| `hybrid` | 1.0 | 0.6292 | 0.22 秒 | 0.218 | 0.021 |
| `hybrid-rerank` | 1.0 | 0.6243 | 6.22 秒 | 6.25 | 0.66 |

旧 Python 実装の追跡実験 `compare_embeddings.py` では `qwen2.5:3b` の
`avg_top_score` が 0.748604、`qwen2.5:7b` が 0.749004 とほぼ同値で、
両モデルとも「パスキー sudo の使い方」「DSH 起動トークン」の
top_source が `jarvis-muse-dsh-roles.md` だった（正解は
`passkey-sudo-design.md` / `dsh-token-rd-fix-2026-11-25.md`）。
つまり原因はモデルサイズではなく、この汎用埋め込み空間では
日本語クエリと文書の意味が十分に分離されていないことである。
一方 `keyword` は日本語を空白・記号で分割し形態素解析をしないため、
「起動トークン」のような複合語の部分一致が弱い。
両者の弱点が補完関係にあるため、順位を RRF (k=60) で統合する
`hybrid` を既定（`--mode` 省略時）にした。`hybrid` は片方の検索が
失敗してももう片方で継続するが、結果が片面だけになることがある。

### 再ランクのトレードオフ

`hybrid-rerank` が LLM で評価するのは上位 `RAG_RERANK_MAX_DOCS`
件（既定 5）だけである。返却件数は `--top-k` のまま変わらない。
スコアは `llm_score` / `base_score` / `final_score`（0..1 の並び替え用、
`score` と同値）に分離し、各 hit の `reranked_by_llm` が `true` なら
LLM 再ランク対象、`false` なら対象外または失敗時のフォールバックである。
`base_score` に再ランク前の値を残す。

旧 Python の全量 Ruri では `hybrid` の nDCG@10=0.8624 に対し
`hybrid-rerank` は 0.7542 と下がった。旧 README のスナップショットには
`RAG_RERANK_MAX_DOCS=5` により再ランク前の約 11 秒から約 5.4 秒へ
短縮した記録がある。現行 Rust の `evaluate` はレイテンシを記録しないため、
この値は歴史資料であり、[docs/reference.md](reference.md#代表的な実測値)
に条件を明記して保持する。レイテンシと精度の調整ノブとして残す判断である。

## モデル比較の設計判断

### なぜ Ruri を比較したか

2026-11-26 時点のベースラインでは `dense` の recall@10 が 0.0 で、
日本語技術文書に対する汎用埋め込みの限界が見えた。候補は
`qwen2.5:7b` と日本語特化モデルを想定し、取得可能なモデルを選ぶ。
日本語特化 `kun432/cl-nagoya-ruri-base`（768 次元、Apache-2.0、
クエリ側「クエリ: 」／文章側「文章: 」prefix）を組み込んだ結果、
サブセット 6 ファイル・6 クエリで Ruri は正解を rank1 に置けたのに対し、
qwen は 6 件中 1 件しか rank1 に置けなかった。`recall@10` は両者 1.0 だが、
ランキング品質は埋め込みモデルで大きく変わる。
Ruri は 512 トークン context のため `CHUNK_SIZE=300` /
`CHUNK_OVERLAP=50` を使う（800 のままでは HTTP 400 になる）。

全量（88 ファイル／2200 チャンク、`rag_poc_ruri_full`、`qrels.json`
9 クエリ、2026-11-26）でも改善は維持された。

| モード | recall@10 | nDCG@10 |
| --- | --- | --- |
| `dense` | 1.0 | 0.7992 |
| `keyword` | 1.0 | 0.8179 |
| `hybrid` | 1.0 | 0.8624 |
| `hybrid-rerank` | 1.0 | 0.7542 |

`hybrid` が最良で、rerank は nDCG を下げた（0.7542）。
他構成の `hybrid-rerank` 平均は ruri 全量 3.32 秒
（中央値 3.33 / 標準偏差 0.18, `eval-results-ruri-full.json`）、
別ドメイン 7.17 秒（中央値 7.05 / 標準偏差 0.45,
`eval-results-alt.json`）。Ruri は埋め込みが高速な分だけ rerank も速い。

### モデル比較実験（2026-11-26 時点）

2026-11-26 時点のベースラインでは `dense` の recall@10 が 0.0 で、
日本語技術文書に対する汎用埋め込みの限界が見えた。候補モデルに
入れ替えて同じ held-out 9 クエリで比較する手順を記す。候補は
`qwen2.5:7b` と日本語特化モデルを想定し、取得可能なモデルを選ぶ。

```bash
# rag_poc ディレクトリで実行する。
# 旧 Python 時代の比較条件を現行 Rust で再現する場合。
# 対応コーパスが実在し、外部パスなら RAG_ALLOW_EXTERNAL_CORPUS=1 を設定する。
export RAG_CORPUS_DIR=passkey-gateway/docs
export CHUNK_SIZE=800 CHUNK_OVERLAP=100
export RAG_TOP_K=10 RAG_RERANK_MAX_DOCS=5
export RAG_COLLECTION=rag_poc_qwen25_7b

# 候補モデルを llama-server でロード済みにし、埋め込み次元を実測する。
: "${NEW_VECTOR_SIZE:?候補モデルの埋め込み次元を設定}"
export EMBED_MODEL=qwen2.5:7b RAG_VECTOR_SIZE="$NEW_VECTOR_SIZE"

ragcore/target/debug/ragcore ingest \
  --corpus-dir "$RAG_CORPUS_DIR" --collection "$RAG_COLLECTION"
ragcore/target/debug/ragcore evaluate \
  --qrels qrels.json \
  --output eval-results-qwen25-7b.json
```

`RAG_VECTOR_SIZE` は候補モデルの実測次元に合わせる。既定の 2048 は
`qwen2.5:3b` の値であり、ローカルモデルの次元を自動上書きしない。
不一致は Qdrant の collection / upsert で失敗し得る。`ingest` は既存
コレクションを消さないため、比較用は専用名（`rag_poc_qwen25_7b`）へ
切り替え、ベースラインは残す。回答生成と再ランクの `CHAT_MODEL` は
既定のまま変えず、埋め込みモデルだけを比較対象にする。

現行 `evaluate` は `collection` / `embed_model` / `chat_model` /
`vector_size` / `top_k` / `qrels_label` / `modes` / `schema_version` を
記録する。加えて `repeat` / `latency_stats` / `usage` も記録する
（`corpus_sha256`・回答は記録しない）。
比較条件はコーパス、チャンク（`CHUNK_SIZE` / `CHUNK_OVERLAP`）、
取得件数（`RAG_TOP_K`、held-out は `max(10, RAG_TOP_K)`）、
再ランク件数（`RAG_RERANK_MAX_DOCS`）、プロンプト（`search.rs` /
`query.rs`）を揃える。既定は 1 回検索だが `RAG_EVAL_REPEAT`（1..100）で
反復できる。旧 Python の repeat 回や 5.38 秒などのレイテンシ値は
歴史資料として扱い、現行の計測値と直接比較しない。

### Ruri での再現手順

日本語特化モデル `kun432/cl-nagoya-ruri-base` でサブセットの結果を
再現する手順。Ruri は 512 トークン context のため
`CHUNK_SIZE=300` / `CHUNK_OVERLAP=50` を使う（800 のままでは HTTP 400
になる）。

```bash
# rag_poc ディレクトリで実行。Ruri モデルを llama-server でロード済みにする。
export RAG_CORPUS_DIR=corpus-subset
export RAG_COLLECTION=rag_poc_ruri
export EMBED_MODEL=kun432/cl-nagoya-ruri-base
export RAG_VECTOR_SIZE=768
export CHUNK_SIZE=300
export CHUNK_OVERLAP=50
export RAG_TOP_K=10
export RAG_RERANK_MAX_DOCS=5

# 既定でも Ruri 系には同じ prefix が入るが、比較条件を明示する。
export RAG_EMBED_PREFIX_QUERY='クエリ: '
export RAG_EMBED_PREFIX_PASSAGE='文章: '

ragcore/target/debug/ragcore ingest \
  --corpus-dir "$RAG_CORPUS_DIR" --collection "$RAG_COLLECTION"
ragcore/target/debug/ragcore evaluate \
  --qrels qrels-subset.json \
  --output eval-results-ruri-subset.json
```

現行 `config.rs` は Ruri 系モデルに `RAG_VECTOR_SIZE=768` と
`CHUNK_SIZE<=512` を要求する。ローカルモデルの次元や prefix を既知モデル表で
自動上書きすることはないが、モデル名に `ruri` を含む場合は既定 prefix として
`クエリ:` / `文章:` の末尾に半角空白を1つ付けた値を使う。上の例のように値を明示すると検証違いを避けられる。
全量コーパスで再現する場合は `RAG_CORPUS_DIR` / `RAG_COLLECTION` /
`--qrels` / `--output` を全量用へ切り替える。旧 Python の全量結果は
`rag_poc/eval-results-ruri-full.json` に歴史資料として残っている。

### なぜクラウドを比較したか

opencodeGO の OpenAI 互換 API はユーザー承認で使えるが、
**既定は無効**で `RAG_CLOUD_ENABLED=1` を明示する。
有効化すると質問文・チャンク本文・ベクトルが外部 API へ送信され、
token 課金が発生するため、ローカル Ruri と同等の品質を別経路でも
確認し、opt-in の判断材料にする目的で比較した。

埋め込みモデルの単価は `text-embedding-3-small` が $0.02、
`qwen3-embedding-8b` が $0.01、`gemini-embedding-2` が $0.20 である。
単価は `qwen3-embedding-8b` の方が安いが、この日本語コーパスでは
`text-embedding-3-small` が精度・レイテンシともに上回った。
`gemini-embedding-2`（3072 次元、1M 入力トークン $0.20）も
同一サブセットで計測し、`hit@1=1.0` / `nDCG@10=1.0` だった。

公式の [Inference API / Cost](https://opencode.ai/docs/console/api/inference/#cost)
の資料では `usage.cost` は「残高から請求した米ドル」で、Go の上限内の
利用では `0` を返す。要求単位の消費額は `opencode.allowance`、
`opencode.billing_source`、`opencode.list_cost` に別途報告される。
つまり `0.0` は課金ゼロを意味しない。ただし本 PoC では実 API レスポンスとの
照合・実請求との照合は未実施である。

usage の記録処理は実装済みである。旧 Python 実装は `usage.allowance_usd` /
`usage.billing_source` / `usage.list_cost_usd` を成果物へ記録し、
手掛かりがある場合は `cost_source=go-allowance-zero` を付けた。
`usage_raw_sample` は直近リクエストのホワイトリストを最大 2 件残す。
現行 Rust の `CloudClient` も有限数値と既知の課金ソース、直近 1 リクエスト分の
ホワイトリストを内部に保持するが、`query --json` / `evaluate` には公開しない。

旧 Python の `summary.estimated_cost_usd` は API cost（0.0）を維持し、
6 桁丸めで 0.0 に潰れる場合は `estimated_cost_from_tokens_usd` を
主指標として読む（キーの使い分けは
[reference.md のコストと token 推定キー](reference.md#コストと-token-推定キー)を参照）。
生成込みの旧 Python 評価では `total_tokens` に生成トークンが混在し、
埋め込み単価を掛けた推定値は請求額との照合に使えない。
実請求との突き合わせには Console の
[Usage export API](https://opencode.ai/docs/console/api/usage-export/)
と Go の usage percent が必要だが、未実施である。

### 最新の実測値と旧値の扱い

以下は旧 Python 実装が生成した成果物の値である。全量クラウドは
91 ファイル／1380 チャンク（旧 `ingest.iter_chunks` 委譲後）、
`qrels.json` 9 クエリ、repeat=1 で計測した。
`hit@1=0.7778`（query-level）/ `set_recall@1=0.7222`（集合 recall）/
`hit@10=1.0` / `nDCG@10=0.8597`（現行定義＝上位10件・ファイル1回）
だった（`eval-results-cloud-full.json`）。
生成モデル `deepseek-v4.1-flash` による rerank / 回答生成は
9 クエリで動作を確認した（`rerank_query_count=9`、
`rerank_ndcg_at_5=0.8819`）。

| モデル | definition | nDCG@10 | rerank nDCG@5 (n=9) |
| --- | --- | --- | --- |
| `qwen3-embedding-8b`（クラウド） | cloud_bench top10 | 0.8978 | — |
| `gemini-embedding-2`（クラウド） | cloud_bench top10 | 1.0 | — |
| `text-embedding-3-small`（クラウド・全量） | cloud_bench top10 | 0.8597 | 0.8819 |
| （旧値）`text-embedding-3-small`（クラウド・全量） | legacy 全順位 | 0.9034（旧 ndcg_at_10、全順位ベース） | — |

Qdrant 投入後の正式パイプラインでは hybrid が `nDCG@10=0.8681`
で最良だった（`eval-results-cloud-pipeline.json`、
88 ファイル／214 チャンク）。旧 Python の `cloud_bench.py` の nDCG は
上位10件・ファイル単位1回の定義へ揃えたため、旧 `ndcg_at_10=0.9034` は
全順位ベースの値であり旧 `evaluate.py` の同名指標と直接比較できない。
rerank の `nDCG@5` は旧 0.3608 が ideal のファイル重複カウントバグに
よる過小評価だったため、修正後の値で置き換えた。

全量クラウドと全量 Ruri はコーパスとチャンク条件が異なる
（91 ファイル／1380 チャンクと 88 ファイル／2200 チャンク）ため、
両者の nDCG に優劣は付けられない。レイテンシも計測対象が異なる
（クラウドは埋め込み平均 42.3 秒、ローカルは hybrid-rerank の検索平均）
ため、単純比較しない。

## 別ドメインベンチマーク（2026-11-26 時点）

2026-11-26 時点のベースラインは簡易 6 クエリ＋held-out 9 クエリの
計 15 クエリで、いずれも `passkey-gateway/docs` のドメイン内コーパスと
その中の実在ファイル名を正解ラベルに使う。ドメイン内 15 クエリだけでは
分野内の傾向しか見えず、他ドメインや一般の RAG 方式への一般化は
示せない。別ドメイン（openrustbooks の ADR）で `dense` / `keyword` /
`hybrid` / `hybrid-rerank` の優劣が変わるかを検証するため、
コーパスと正解ラベルを切り替えて同一モードで再計測する。

2026-11-26 時点の別ドメイン用アセットは
`rag_poc/corpus-alt/`（openrustbooks の ADR 6 ファイル）と
`rag_poc/qrels-alt.json`（`simple_queries` 6 件 / `heldout_queries` 6 件）
である。既存の `rag_poc/qrels.json`（ドメイン内 15 クエリ）は変更しない。
`corpus-alt/` の ADR は openrustbooks 由来で AGPL-3.0 の下にある。
本リポジトリも AGPL-3.0-or-later とし、出典をここに明記する。

```bash
# rag_poc ディレクトリで実行。
# コーパスとコレクションを別ドメイン用へ切り替える。
export RAG_CORPUS_DIR=corpus-alt
export RAG_COLLECTION=rag_poc_other_domain

# 別コーパスを埋め込みして専用コレクションへ投入する。
ragcore/target/debug/ragcore ingest \
  --corpus-dir "$RAG_CORPUS_DIR" --collection "$RAG_COLLECTION"

# ラベルと出力先を明示する。
ragcore/target/debug/ragcore evaluate \
  --qrels qrels-alt.json \
  --output eval-results-other-domain.json
```

`RAG_CORPUS_DIR` は `ingest` のコーパス切り替え口である。相対パスは
`RAG_REPO_ROOT` 基準で解決されるため cwd に依存しない。`evaluate` は
コーパスを走査せず、設定されたコレクションと qrels だけを使う。
`RAG_COLLECTION` は専用名（`rag_poc_other_domain`）にして、
ベースラインと旧ポイントが混在しないようにする。`RAG_TOP_K` と
`RAG_RERANK_MAX_DOCS` はベースラインと揃え、4 モードを比較する。

現行 `evaluate` の `--qrels` は必須で、省略時の既定ファイルはない。
出力 JSON の `qrels_label` に指定したファイル名が記録される。
ラベルは別コーパス側のファイル名で用意する。現行実装にはコーパス存在の
preflight も旧 Python の `notes` もないため、正解ファイルと投入済み
コレクションの対応は利用者が確認する。`corpus_file_count` /
`corpus_sha256` は旧 Python 成果物だけの比較条件である。

### 実測結果（2026-11-26、ADR 6 ファイル／50 チャンク）

| モード | recall@10 | nDCG@10 |
| --- | --- | --- |
| `dense` | 0.8333 | 0.5774 |
| `keyword` | 1.0 | 1.0 |
| `hybrid` | 1.0 | 0.8552 |
| `hybrid-rerank` | 1.0 | 0.7936 |

ドメイン内（passkey docs）でも keyword が最良だったが、ADR では
`keyword` が `recall@1` から 1.0 / `nDCG` も 1.0 と明確に最良。
`dense` は 0.83 まで改善したが、ファイル名・見出しの語が一致しやすい
構造のため keyword が有利な点は共通している。結果は
`rag_poc/eval-results-other-domain.json` に退避済み。

結果の解釈には注意が必要である。正解ラベルも人手で作成している
ため完全な客観性は無く、作成者の選択バイアスが残る。数値の差は
「ドメイン内 15 クエリでは見えなかった順位の入れ替わり」を示す
仮説であり、一般の RAG 方式の優劣を確定させるものではない。

## 制限と解釈の注意

### 検索・一致の限界

- `keyword` は日本語を空白・記号で分割するため、「起動トークン」の
  ような複合語の部分一致が弱い。形態素解析はしていないが、
  `RAG_KEYWORD_NGRAM=1` で日本語の 2-gram を term に追加できる（opt-in）。
  語境界ではない部分一致のため誤ヒットのリスクがあり、既定は無効。
- 一致判定は小文字化のみ。同義語・表記ゆれ・送り仮名の差は吸収しない。
- `hybrid` は片方の検索が失敗してももう片方で継続するが、結果が
  片面だけになることがある。
- `dense` / 再ランク / 回答生成は llama-server が応答しないと失敗する。
  クラウド chat を有効した場合は opencodeGO の障害も同じ影響を持つ。
- `ingest` は既定で毎回すべてを再埋め込み・再投入する。チェックポイント再開はない。
  旧 Python の全量 88 ファイル／2200 チャンクは数分かかるという歴史記録がある。
- Qdrant のベクトル次元は `RAG_VECTOR_SIZE`（既定 2048、
  `qwen2.5:3b` の値）。モデルを変更する場合は同値を変更し、専用コレクションか
  `--recreate --yes` を使う。point ID は BLAKE2b 64bit のため、ID が変わると
  旧ポイントは残り得る。現行の `--recreate` は staging 検証後に元へ upsert する
  方式で、元コレクションを全件スクロールできた場合に限り、昇格に含まれない
  古い point を削除する。削除後も元コレクションを再スクロールし、全件取得
  できていて残存 ID が昇格済み ID のサブセットであることを検証する。
  スクロールが打ち切られた場合や残存が検出された場合は Err とし、
  staging を保持して回収可能にする（途中経過の元コレクションは部分更新の
  まま残る）。
- チャンク本文は `CHUNK_SIZE` 以内だが、見出し行を先頭に付けるため
  `payload.text` 全体は見出し長だけ長くなる。

### 評価指標の限界

- 現行 `evaluate` の simple `recall` は、`source` に `expected` 語が 1 つでも
  含まれるかの any-match であり、真の `recall@k` ではない。
- held-out の `recall@1/3/5/10` は query-level hit@k、`nDCG@3/10` は
  正解ファイルを 1 回だけ計上する。正解ファイル全体の回収割合を測る
  集合 recall ではない。qrels ごとに held-out は 9 または 6 クエリである。
- 現行 `evaluate` は各クエリを既定 1 回検索し、`RAG_EVAL_REPEAT` で反復可能。
  レイテンシ統計・repeat・usage（cloud rerank 時のみ）を成果物へ記録する。
  性能表の値は旧 Python 実装の repeat=10（60 サンプル）による歴史資料であり、
  現行実装の結果と直接比較しない。

### 一般化の限界

- 簡易評価は 6 ファイル／81 チャンクのサブセット・6 クエリで実施。
  本番の 88 ファイル／2200 チャンクや一般 RAG 方式の比較ではない。
  held-out 評価は 9 クエリの正解ラベル付きだがドメイン内のみで、
  一般化には別コーパスでの検証が必要。
- ドメイン内ベースラインは簡易 6 クエリ＋held-out 9 クエリの
  計 15 クエリで、いずれも `passkey-gateway/docs` のドメイン内コーパスと
  その中の実在ファイル名を正解ラベルに使う。
- 別ドメイン（openrustbooks の ADR 6 ファイル／50 チャンク）でも
  同一モードで再計測した。`keyword` が `recall@1` から 1.0 /
  `nDCG` も 1.0 と明確に最良で、`dense` は 0.8333 / 0.5774、
  `hybrid` は 1.0 / 0.8552、`hybrid-rerank` は 1.0 / 0.7936 だった。
  ファイル名・見出しの語が一致しやすい構造のため keyword が有利な点は
  ドメイン内でも共通している。
- 正解ラベルも人手で作成しているため完全な客観性は無く、
  作成者の選択バイアスが残る。数値の差は「ドメイン内 15 クエリでは
  見えなかった順位の入れ替わり」を示す仮説であり、
  一般の RAG 方式の優劣を確定させるものではない。

### 外部送信とコストの限界

警告の正本は [README の目的・外部送信に関する説明](../README.md#目的) に集約されている。
ここでは ARID（意図的な要約の重複）に従い要点のみ再掲する。

- クラウド有効化時は質問文・チャンク本文・ベクトルが外部 API へ送信され、
  Go 枠を消費する（Go 上限内では `usage.cost` が `0` になるという仕様資料）。
  usage の記録処理は実装済みだが、実 API レスポンスとの照合・実請求との照合は
  未実施である。現行 CLI は usage を出力に公開せず、キーの有効性・レート制限・
  Go 枠の実消費も未検証のため、長時間の連続評価は避ける。
- 共有 `dsh.env` 全体を `set -a; source ...; set +a` で export すると
  他サービスのキーまで子プロセスへ継承されるリスクがあるため、
  必要なキーだけを明示的に読み込む。
- `RAG_CLOUD_CHAT_ENABLED=1` は `RAG_CLOUD_ENABLED=1` が前提で、
  単独では設定検証（fail-closed）で停止する。
- 未知の埋め込みモデルは `RAG_CLOUD_EMBED_DIMENSION`
  （期待次元を明示。未指定なら fail-closed）が必要で、複数形
  `RAG_CLOUD_DIMENSIONS` は移行期互換。`encoding_format` は
  API 仕様上存在するが本クライアント未対応（リクエストへ渡さない）。

## 検証のヒント

再確認手順は次のとおり（`rag_poc` ディレクトリで実行）。

```bash
markdownlint-cli2 docs/*.md
rust-script "$HOME/.agents/skills/okf/scripts/okf_validate.rs" docs/explanation.md
```

あわせてフロントマターの `verified[0].at >= generated.at` と、
本文の最初の見出しが `##` であることを確認する。

## 参照

- [rag_poc/README.md](../README.md) — 現行 Rust CLI の入口
- [rag_poc/docs/index.md](index.md) — 詳細ドキュメントの索引
- `ragcore/src/main.rs` / `ragcore/src/config.rs`: CLI・環境変数・検証
- `ragcore/src/ingest.rs` / `ragcore/src/query.rs` / `ragcore/src/search.rs` /
  `ragcore/src/evaluate.rs`: 投入・検索・回答・評価の設計
- `ragcore/src/llama.rs` / `ragcore/src/cloud.rs` / `ragcore/src/qdrant.rs`:
  ローカル / クラウド API と Qdrant 接続
- 分割前 README スナップショット（`/tmp/README-full-backup.md`）と既存評価 JSON:
  旧 Python 実装の設計判断・実測値の出典
