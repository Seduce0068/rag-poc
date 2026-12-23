---
type: Reference
title: "rag_poc 設定・検索モード・成果物リファレンス"
description: "rag_poc の検索モード、CLI オプション、hits スキーマ、全環境変数（既定値・単位）、埋め込み単価、評価成果物一覧と代表的な実測値を集約した参照ドキュメント"
tags:
  - rag
  - configuration
  - search-modes
  - artifacts
  - reference
generated:
  by: "dsh-subagent/jb-readme"
  at: "2026-11-26T22:47:35+09:00"
verified:
  - by: "dsh-subagent/jb-readme"
    at: "2026-11-26T22:47:35+09:00"
status: "stable"
stale_after: "2026-12-26T00:00:00+09:00"
---

## 目次（主要章）

- [検索モード](#検索モード) / [hits スキーマ](#hits-スキーマ) /
  [CLI オプション](#cli-オプション)
- [設定（環境変数）](#設定環境変数) /
  [qrels ファイルの使い分け](#qrels-ファイルの使い分け)
- [代表的な実測値](#代表的な実測値) /
  [比較表の指標定義と注記](#比較表の指標定義と注記) /
  [成果物一覧](#成果物一覧)
- [埋め込み単価](#埋め込み単価) /
  [コストと token 推定キー](#コストと-token-推定キー) / [検証](#検証)

> **位置づけ**: 本書は 2 つの役割を持つ。節ごとにどちらかを明記する。
>
> - **現行仕様**（`## 検索モード` 〜 `## 設定（環境変数）`、`## qrels`、`## 評価指標`、
>   `## CLI オプション` など）: 現行 Rust CLI の仕様。食い違う場合は `ragcore/src/` を正とする。
> - **実測・履歴資料**（`## 代表的な実測値`、`## 埋め込み単価`、`## コストと token 推定キー`、
>   `## 参照元`）: 計測時点のスナップショット。古い数値は当時の値であり、現在も同じとは限らない。
>
> 旧 Python 実装にのみ存在する挙動は、節内でその旨を明記した箇所にだけ残す。

## 概要

`ragcore/src/config.rs` が接続先・モデル・チャンク設定を一元管理し、各値は環境変数で
上書きできる。既定はローカル llama-server + Qdrant で、クラウドは
`RAG_CLOUD_ENABLED=1` の opt-in。埋め込みは OpenAI 互換 `/v1/embeddings`、chat は
`/v1/chat/completions` を使う。認証情報の値はログ・例外・成果物へ出力しない。

## 検索モード

| モード | 動作 |
| --- | --- |
| `dense` | 質問を埋め込み、Qdrant でコサイン類似度の意味検索 |
| `keyword` | 全ポイントを scroll し、語の中包含一致でスコア化 |
| `hybrid` | dense と keyword の順位を RRF (k=60) で統合 |
| `hybrid-rerank` | hybrid の上位 `RAG_RERANK_MAX_DOCS` 件（既定 5）を chat で再ランクし全件を返す |

`RAG_COLLECTION` は参照する Qdrant コレクションを切り替える。既定は `rag_poc_docs`。
投入時と検索・評価時で同じ値を指定すること。再ランク対象外の hit には
`reranked_by_llm=false` と元スコアが入り、返却件数は `--top-k` のまま変わらない。
chat は既定では `LLAMA_CHAT_URL`、`RAG_CLOUD_CHAT_ENABLED=1` のときだけ
opencodeGO を使う。失敗時は元順・元スコアを保ち、検索 `errors` に記録する。

## hits スキーマ

`ragcore query QUESTION --json` のトップレベルには `meta` / `mode` / `hits` / `errors` / `answer` /
`sources` / `answer_error` / `rerank_unchanged` / `truncated` / `usage` / `citations` / `degraded` が入る。
`meta` は `tool` / `version` / `collection` / `mode`、`citations` は回答の根拠として返した出典の配列、
`degraded` は一部経路の失敗を示す bool である。
`answer` は常に文字列（0 ヒット時は固定文）、`sources` は重複を除いた出典文字列の配列、
`answer_error` は文字列または `null`、`errors` は `stage` / `mode` / `type` /
`message` / `error_code` / `retryable` / `attempts` を持つ配列である。
`rerank_unchanged` は `unchanged` / `changed` / `N/A`、`truncated` は keyword 側の
scroll 打ち切りを示す bool、`usage` は cloud rerank 実行時のみ値を持ち、
ローカル llama 経路では `null` である。

`hits` の各要素は次のキーを持つ。全モードで必ず現れる共通キーと、
モードや実行状態によって欠落し得る optional キーを分けて記載する。

| キー | 種別 | 内容 | 現れる条件 |
| --- | --- | --- | --- |
| `id` | 共通 | Qdrant の point ID | 全モード |
| `score` | 共通 | 検索スコア。`dense` は Qdrant のスコア、`keyword` は一致語数、`hybrid` は RRF スコア。`hybrid-rerank` では `final_score` と同値 | 全モード |
| `source` | 共通 | 出典（ファイル名など。取得できない場合は `point:<id>`） | 全モード |
| `text` | 共通 | チャンク本文（空文字の可能性あり） | 全モード |
| `reranked_by_llm` | optional | 再ランク対象として LLM 評価したか（`true` / `false`） | `hybrid-rerank` のみ |
| `base_score` | optional | 再ランク前の元スコア | `hybrid-rerank` のみ |
| `llm_score` | optional | LLM が返した 0..1 のスコア（欠損時は `null`） | `hybrid-rerank` のみ |
| `final_score` | optional | 並び替え用の 0..1 スコア（対象外は `base_score` を 0..1 に clamp） | `hybrid-rerank` のみ |
| `truncated` | optional | scroll が上限ページ（既定 100 ページ × 256 points = **25,600 points**）に到達し、結果が不完全な可能性を示す `true`。stderr にも `[warn] … の走査が上限ページで打ち切られました` を出す | keyword 側 scroll が上限到達時の各 hit |

consumer は optional キーの存在を前提にしないこと。参照時は
`hit.get("reranked_by_llm")` のように既定値を与えるか、`"key" in hit` で
有無を確認する。また共通キーも `id` / `score` はソース次第で `null`
になり得るため、型を決め打ちしないこと。

## CLI オプション

現行 CLI は `ragcore/target/debug/ragcore` を直接実行する Rust のみの実装である。
各サブコマンドの `--help` / `-h` は設定読み込み前に Clap が処理する。
`ingest`:

| オプション | 動作 |
| --- | --- |
| `--corpus-dir DIR` | コーパスディレクトリ（既定 `RAG_CORPUS_DIR`。相対パスは `RAG_REPO_ROOT` 基準） |
| `--collection NAME` | Qdrant コレクション名（既定 `RAG_COLLECTION`）。`query` / `stats` / `evaluate` でも上書きできる |
| `--recreate` | staging コレクションへ全件投入し、読戻しとベクトル照合が成功したときだけ元コレクションへ昇格する。`--yes` が必須 |
| `--yes` | `--recreate` の明示確認。単独指定では再作成しない |
| `--allow-empty` | コーパスが 0 件でも `--recreate` を許可する（コレクションを空で置き換える明示操作） |
| `--summary PATH` | 実行結果（`collection` / `chunks` / `embedded` / `skipped` / `pruned` / `recreated` / `elapsed_ms`）を JSON で書き出す。増分投入では `skipped` が省けた件数。親ディレクトリが無ければ**走査前にエラー**（他コマンドと同じ）、書き込みは原子的置換 |
| `--dry-run` | 埋め込みも書き込みもせず、対象件数（chunk / to_embed / skipped / to_prune）だけを表示する |

`query`:

| オプション | 動作 |
| --- | --- |
| `QUESTION` | 必須の位置引数。`RAG_QUESTION_MAX_CHARS` 超過は CLI が拒否する |
| `--mode MODE` | `dense` / `keyword` / `hybrid` / `hybrid-rerank`（既定 `hybrid`）。カンマ区切りで複数指定するとモード比較出力になる（全 format 対応。`jsonl` は各 hit に `mode`、`csv`/`tsv` は先頭列に `mode` が付く（ヘッダー行は全体で 1 回だけ）） |
| `--collection NAME` | コレクションを一時的に上書きする（既定 `RAG_COLLECTION`） |
| `--top-k N` | 取得件数（既定 `RAG_TOP_K`、10）。**1〜1000** の範囲外はエラー（0 を既定値に読み替えない） |
| `--format FMT` | `text`（既定）/ `json` / `jsonl` / `markdown` / `csv` / `tsv`。`jsonl` は 1 hit 1 行、`markdown` は回答と引用一覧、`csv` は RFC 4180 準拠 |
| `--json` | `--format json` の別名（後方互換）。指定しなくても回答生成は実行される |

`--json` は `query` だけの後方互換別名である。`doctor` は `--format text|json`、`evaluate` は JSON 成果物と `--csv` を使う。新しいコマンドに `--json` は追加しない。

| オプション | 動作 |
| --- | --- |
| `--output PATH` | 結果を stdout と同一内容でファイルにも書き出す |
| `--questions-file PATH` | 1 行 1 質問（プレーンテキスト）のファイルをまとめて検索する。出力は **JSONL 固定**（`--format`/`--json` はエラー、未指定なら JSONL）。フィルタ・`--sort`・複数 `--mode` は適用され、各 hit に `question` と `mode` が付く。**質問・モード単位の失敗は他を止めない**（失敗は stderr に出し、成功分を JSONL に書いてから終了コード 1。全件失敗なら出力なしで 1） |
| `--input PATH` | 保存済みの query JSON を読み、検索し直さずに指定形式へ再整形する（`--format` と併用）。`hits` 配列を持たない JSON（評価成果物など）はエラー（取り違えを黙って通さない）。フィルタ（`--source-prefix` / `--source-exclude` / `--heading-contains` / `--modified-after` / `--modified-before` / `--min-score`）、`--top-k`、`--sort`/`--order` を保存済み hits に適用する |
| `--source-prefix P` | `source` が `P` で始まる hit だけを残す（検索後のクライアント側フィルタ。`--top-k` はフィルタ前の件数） |
| `--heading-contains S` | `heading`（投入時のセクション見出し）に `S` を含む hit だけを残す（大文字小文字を無視）。メタデータを持たない旧コレクションでは 0 件になり、stderr に再投入を促す警告が出る |
| `--source-exclude S` | `source` に `S` を含む hit を除外する |
| `--modified-after D` | `modified`（投入元ファイルの更新日時、RFC3339 UTC）が `D`（`YYYY-MM-DD`）以降の hit だけを残す。実在しない日付はエラー |
| `--min-score F` | この値未満のスコアの hit を捨てる。非有限値はエラー |
| `--ngram` | キーワード検索で文字 n-gram を使う（`RAG_KEYWORD_NGRAM=1` 相当） |
| `--no-ngram` | 文字 n-gram を使わない（環境変数より優先。`--ngram` との同時指定はエラー） |
| `--modified-before D` | `modified` が `D`（`YYYY-MM-DD`）以前の hit だけを残す（メタデータ欠損は残す） |
| `--sort K` | 結果の並べ替え: `score`（既定）/ `modified` / `source`。`modified` 欠損は末尾 |
| `--order O` | `desc`（既定）/ `asc` |
| `--no-answer` | 回答生成（chat）を呼ばず検索結果だけを返す。`answer` は `null`、`citations` は `[]` |

検索結果は `source` と `text` が同一の hit を 1 件に畳む（スコア最大を残す）。
コーパスの対象拡張子は `.md` と `.txt`。

各 hit には `score` に加えて `base_score` / `llm_score` / `final_score` / `reranked_by_llm` が入る。
`hybrid-rerank` 以外では `llm_score` は `null`、`reranked_by_llm` は `false`。

`csv` / `tsv` の列は `score, base_score, llm_score, final_score, reranked_by_llm, source, text`。
`csv` は RFC 4180 に従って引用・二重化し、`text` 内の改行はそのまま保持する（`tsv` は 1 行を保つため
改行を空白に畳む）。`markdown` は `source` をインラインコードで描くが、名前にバッククォートが
含まれる場合は `` `` `` で囲んで壊れないようにする。

`csv` / `tsv` / `jsonl` はヒット行だけを出す形式なので、`answer` と `answer_error` を含まない。
回答生成の成否は `text` / `json` / `markdown` で確認する。

複数モード（`--mode a,b`）の `--format json` は単一モードと形が異なる。

```json
{
  "question": "...",
  "modes": [
    {"mode": "dense", "hits": [ ... ], "errors": [], "degraded": false,
     "truncated": false, "usage": null},
    {"mode": "hybrid", "hits": [ ... ], "errors": [], "degraded": false,
     "truncated": false, "usage": null}
  ],
  "answer": "...",
  "answer_error": null,
  "any_truncated": false,
  "degraded": false,
  "meta": { ... }
}
```

`modes[]` のキーは `mode` / `hits` / `errors`（配列）/ `degraded` / `truncated` / `usage`。

**モード単位の失敗**は全体を止めない: 1 つのモードが失敗しても他が成功すれば終了コード 0 で、
失敗したモードは `hits: []` / `degraded: true` / `errors` に 1 件、トップレベル `degraded` が true になる
（`--mode keyword,dense` で埋め込みサーバが落ちている場合など）。**全モードが失敗**したときだけ
エラー JSON と終了コード 1 を返す。
トップレベルは 7 キーで、`any_truncated` は各モードの `truncated` の OR、`degraded` も同様。
`meta` は `collection` / `modes` / `tool` / `version` の 4 キー。
各 `modes[].hits` は単一モードと同じ hit 形式（`score` / `source` / `text` ほか）。

`--format json` は `answer` の `[n]` を `citations`（`index` / `source` / `id`、出現順・重複除去）へ
構造化する。範囲外の引用番号が 1 つでもあれば `null` を返し、`answer` 側の検証結果と揃える。

`evaluate`:

| オプション | 動作 |
| --- | --- |
| `--collection NAME` | コレクションを一時的に上書きする（既定 `RAG_COLLECTION`） |
| `--qrels PATH` | 必須の正解ラベルファイル（3 種類の使い分けは[qrels ファイルの使い分け](#qrels-ファイルの使い分け)を参照） |
| `--output PATH` | 必須の出力先。既存ファイルは上書きし、自動退避はしない |
| `--baseline PATH` | 比較対象の既存評価結果。モード別 recall 率を比較し、`--max-recall-drop` を超える低下があれば終了コード 1。評価成果物（`summary` / `results`）以外を渡すとエラー |
| `--max-recall-drop F` | 許容する recall 低下幅（既定 `0.05`、0.0〜1.0） |
| `--max-ndcg-drop F` | 許容する heldout nDCG@10 の低下幅（既定 `0.05`、0.0〜1.0） |
| `--csv PATH` | クエリ別の結果（`set,mode,query,hits,recall,error`）を CSV でも書き出す。上書き時は `[warn] overwriting existing file`、親ディレクトリが無ければ**検索前に**止まる（JSON も書かない） |
| `--repeat N` | 各クエリ・モードの計測回数（既定 `RAG_EVAL_REPEAT`（`evaluate.rs` の `eval_repeat()` が読む）、1〜100）。範囲外はエラー |

`--baseline` による回帰検出で失敗しても、`--output` の JSON と `--csv` の CSV は
先に書き出される（失敗を後から分析できるようにするため）。
chat を要する `hybrid-rerank` は chat 未設定・未起動だと `error` 列に理由が入り、
その他のモードの結果は失われない。

`summary` の `latency_stats` は**検索 1 回あたりの秒数**（`min` / `max` / `mean` ではなく `avg` /
`median` / `stdev` / `count`）で、`count` は「クエリ数 × `--repeat`」。`usage` は chat を使ったときだけ
値が入り、使わなければ `null`。

`summary` には `usage` / `latency_stats` に加えて `recall_rates`（simple クエリのモード別 recall 率）、
`heldout_recall_rates` / `heldout_ndcg_rates`（heldout クエリのモード別平均、k=10）を記録する。
`--baseline` の比較と `compare` は**同じ集計源**を使う（`summary` を優先し、無ければ per-query 行の平均で補う）。
片方だけ別の source を見ると、同じ 2 つの成果物で判定が食い違うため。

`evaluate` は simple と held-out の全クエリを 4 モードで 1 回ずつ検索する。
旧 Python 実装固有の評価オプションと回答生成の成果物保存には対応しない（計測回数は `--repeat` / `RAG_EVAL_REPEAT` で指定できる）。

`--version` / `-V` はバージョンを表示する。`--help` / `-h` はサブコマンド一覧を表示する。

`gen-qrels`:

既存コーパスから qrels のスケルトンを生成する。`relevant_sources` はコーパス内の
Markdown パスで埋め、`query`（と simple の `expected`）は `<FILL_QUERY>` / `<FILL_TERM>` の
プレースホルダを置く。heldout には `expected` を**書かない**（採点は `relevant_sources` だけを見るため、
併記すると効くと誤解させる）。

- 素の生成物は**プレースホルダを含むため `doctor --qrels` は error にする**（意図した fail-close）。
  `qrels_sources` はその場合 `skip`（同じ失敗を二重に報告しない）。
- `--auto-fill` を付けた生成物は下書きが入るため `doctor --qrels` を通過する（内容の正しさは別途確認）。

| オプション | 動作 |
| --- | --- |
| `--corpus-dir DIR` | 対象コーパス（既定 `RAG_CORPUS_DIR`） |
| `--output PATH` | 必須の出力先 |
| `--heldout-limit N` | 生成する heldout エントリの上限（既定 20） |
| `--force` | 既存ファイルを上書きする |
| `--auto-fill` | コーパスから query（見出し）と expected（本文の語）の下書きを埋める。既存の記入済み値は上書きせず、`filled` / `left as-is` を stderr に出す。人手確認前提 |

`init`:

`.env` をプリセットから生成する。`local` はキー不要なので何も書かない。クラウド系は
認証情報として `<SET_ME>` プレースホルダを**引用して**書き（`source` できるようにするため）、
実値は書かない。既存ファイルは `--force` なしでは上書きしない。

| オプション | 動作 |
| --- | --- |
| `--preset NAME` | `local` / `gemini` / `nvidia` / `opencode-go` |
| `--output PATH` | 出力先（既定 `./.env`） |
| `--force` | 既存ファイルを上書きする |

`compare`:

| オプション | 動作 |
| --- | --- |
| `--left PATH` | 比較元の評価結果 JSON |
| `--right PATH` | 比較先の評価結果 JSON |
| `--format FMT` | `text`（既定）/ `json` / `csv`。モード別の recall と nDCG@10 の差分を出す |

`compare --format json` の形:

```json
{"rows":[{"mode":"keyword","left_recall":1.0,"right_recall":0.8,
          "recall_delta":-0.2,"left_ndcg":0.769,"right_ndcg":0.700,"ndcg_delta":-0.069}]}
```

モードごとに 1 行。指標が計算できないモードは `null` になる。`csv` は同じ列を
`mode,left_recall,right_recall,recall_delta,left_ndcg,right_ndcg,ndcg_delta` の順で出す。

| オプション | 動作 |
| --- | --- |
| `--output PATH` | 結果をファイルにも書き出す |
| `--max-recall-drop F` | 許容する recall 低下幅（既定 `0.05`）。超えると終了コード 1 |
| `--max-ndcg-drop F` | 許容する nDCG@10 低下幅（既定 `0.05`）。超えると終了コード 1 |

入力が `query --output` の成果物（`hits` を持つ JSON）の場合は、指標ではなくヒット差分
（`added` / `removed` / `moved` / `scored`）を出す。このモードで回帰のしきい値を指定するとエラーになる。
同一キー（point id、無ければ source）が重複する成果物は比較不能としてエラーにする。

`config`:

| オプション | 動作 |
| --- | --- |
| `--format FMT` | `text`（既定）/ `json`。`json` は構造化オブジェクトで、`collection` / `corpus_dir` / `vector_size` / `chunk_size` / `chunk_overlap` / `top_k` / `keyword_ngram` / `checkpoint` / `prune` / `rerank_max_docs` / `rerank_prompt_style` / `embed_model` / `chat_model` / `question_max_chars` / `llama_timeout_secs` / `qdrant_timeout_secs` / `answer_timeout_secs` / `allow_external_corpus` / `allow_remote_endpoints` / `allowed_endpoint_hosts` / `chat_session_id` / `cloud{enabled,chat_enabled,base_url,embed_model,model,timeout_secs,encoding_format}` を含む。秘密値は含まない |
| `--output PATH` | 結果をファイルにも書き出す |

`stats`:

| オプション | 動作 |
| --- | --- |
| `--collection NAME` | コレクションを一時的に上書きする（既定 `RAG_COLLECTION`） |
| `--format FMT` | `text`（既定）/ `json`。`json` は `collection` / `points_count` / `status` / `vector_size`（実コレクション）/ `configured_vector_size`（`RAG_VECTOR_SIZE`）/ `matches_configured`（両者の一致）を返す |
| `--output PATH` | 結果をファイルにも書き出す |

`doctor`（`--format` の既定は **`json`**。他コマンドは `text` 既定なので注意）:

| オプション | 動作 |
| --- | --- |
| `--qrels PATH` | qrels の検証も行う |
| `--format FMT` | `json`（既定）/ `text`。`text` は `[status] name: message` の 1 行形式 |
| `--output PATH` | 同じ内容をファイルにも書き出す（上書き時は `[warn] overwriting existing file`）|

設定・コーパス・Qdrant・コレクション・クラウド設定を読み取り専用で検査し、
JSON（`{"checks": [{"name", "status", "message", "suggestion"}]}`）を標準出力へ返す。`--qrels PATH` を渡すと qrels の検証も追加する。

| 検査 | 内容 |
| --- | --- |
| `config` | `Config::from_env()` と `validate()` が通るか |
| `corpus` | 解決後のコーパスディレクトリが存在するか（表示はリポジトリ相対、外部はファイル名のみ） |
| `qdrant` | Qdrant へ接続しコレクション一覧が取れるか |
| `collection` | 設定コレクションの存在とベクトル次元の一致。`points_count` と `status` も併記する |
| `collections` | 設定中のコレクションが一覧に存在するか。存在する場合は未使用コレクション名も返す（先頭 10 件まで。残りは `(+N more)` と件数だけ示す）。`{collection}__staging` は `--recreate` の残骸として区別して表示する |
| `embedding` | 埋め込み接続先（local は `LLAMA_SERVER_URL/v1/models`、cloud は `RAG_CLOUD_BASE_URL/models`）へ 1 回だけ問い合わせる |
| `cloud` | クラウド有効時のみ、埋め込み次元と `RAG_VECTOR_SIZE` の一致 |
| `checkpoint` | `RAG_INGEST_CHECKPOINT` 有効時、既定パスの checkpoint が読めるか（キー数も表示）。壊れていると全量再取り込みになるため error |
| `qrels` | `--qrels` 指定時のみ。スキーマ（`simple_queries` / `heldout_queries`）と各クエリの型を検証。両方が空なら error。simple に `expected`、heldout に `relevant_sources` が無い行があれば warn（該当行の指標は必ず 0 になるため。両方あれば 1 行にまとめて報告） |
| `qrels_sources` | `--qrels` 指定時のみ。`relevant_sources` が**解決後のコーパス**に実在するか（先頭 5 件まで表示）。どのコーパスを見たかをメッセージに含めるので、`RAG_CORPUS_DIR` の取り違えに気づける |

`status` は `ok` / `warn` / `error` / `skip`。`warn` は「失敗ではないが知っておくべき状態」
（例: 点数が keyword の走査上限を超えている）で、**終了コードには影響しない**。
1 つでも `error` があれば終了コード 1 を返す。
`suggestion` には次に何をすれば直るかだけを書き、秘密値・URL 全体・レスポンス本文は含めない。

## 安全性

`ragcore` は `#![forbid(unsafe_code)]` を lib と bin の両方に置いており、
`unsafe` ブロック・関数・トレイトを書くとコンパイルが通らない。
CI では加えて `-D clippy::undocumented_unsafe_blocks` を指定している。

## `--input`（保存済み成果物の再整形）

`query --input PATH` は検索し直さず、保存済みの `hits` を出力し直します。この経路でも
**フィルタ（`--source-prefix` / `--source-exclude` / `--heading-contains` /
`--modified-after` / `--modified-before` / `--min-score`）と `--top-k`、`--sort` は適用**されます。

```bash
# 保存済み結果から docs/ 配下だけを抜き出して並べ替える
ragcore query --input saved.json --source-prefix docs/ --sort modified --order desc --format jsonl
```

## 終了コード

| コード | 意味 |
| --- | --- |
| `0` | 成功 |
| `1` | 実行時エラー。`{"error": ...}` を stderr に出して終了する。`doctor` は 1 つでも `error` があれば 1 |
| `2` | 引数エラー（clap による usage 表示） |

`query` / `evaluate` / `doctor` も同じ規則に従う。エラー本文には秘密値を含めない。

## 設定（環境変数）

`ragcore/src/config.rs` の既定値は次のとおり。必要なら環境変数で上書きする。
全変数を 6 グループに整理した。フラグの扱いは 2 種類ある。

- opt-in フラグ（`RAG_CLOUD_ENABLED` など）: 値が文字列 `"1"` のときだけ有効。
- opt-out フラグ（`RAG_INGEST_CHECKPOINT` / `RAG_INGEST_PRUNE`）: 既定で有効。
  `0` / `false` / `no` / `off` で無効、`1` / `true` / `yes` / `on` で有効。
  それ以外の非空値は設定エラーにする。

### 接続先

| 環境変数 | 既定値 | 単位・備考 |
| --- | --- | --- |
| `LLAMA_SERVER_URL` | `http://127.0.0.1:8090` | 埋め込み用 llama-server URL |
| `LLAMA_CHAT_URL`（別名 `RAG_LLAMA_CHAT_URL`） | 未設定時は `LLAMA_SERVER_URL` と同値 | chat / 回答生成用 llama-server URL |
| `QDRANT_URL` | `http://127.0.0.1:6333` | Qdrant URL |
| `RAG_COLLECTION` | `rag_poc_docs` | コレクション名。`__staging` で終わる名前は `--recreate` 用に予約されており拒否する |
| `RAG_CORPUS_DIR` | `corpus-subset` | ディレクトリパス（相対パスは `RAG_REPO_ROOT` 基準）。旧既定は `passkey-gateway/docs` |
| `RAG_ALLOW_EXTERNAL_CORPUS` | `0` | `1` でリポジトリ外のコーパスを許可 |
| `RAG_ALLOW_REMOTE_ENDPOINTS` | `0` | `1` でリモート endpoint をオプトイン |
| `RAG_ALLOWED_ENDPOINT_HOSTS` | 空 | カンマ区切りの許可ホスト。`host:port` 形式も可 |
| `RAG_CLOUD_BASE_URL` | `https://opencode.ai/inference/go/openai/v1` | opencodeGO URL |

### モデル

| 環境変数 | 既定値 | 単位・備考 |
| --- | --- | --- |
| `EMBED_MODEL`（別名 `RAG_EMBED_MODEL`） | `qwen2.5:3b` | ローカル埋め込みモデル ID |
| `CHAT_MODEL`（別名 `RAG_CHAT_MODEL`） | `qwen2.5:3b` | ローカル生成モデル ID |
| `RAG_VECTOR_SIZE` | `2048` | 次元。Ruri 系は 768 が必須 |
| `RAG_CLOUD_EMBED_MODEL` | 空 | クラウド埋め込みモデル ID。有効時は必須 |
| `RAG_CLOUD_MODEL` | `deepseek-v4.1-flash` | クラウド生成モデル ID |
| `RAG_CLOUD_EMBED_DIMENSION` | 未設定 | 期待次元。明示値 > 既知モデル表 > 未解決の順。未知モデルは必須 |
| `RAG_CLOUD_DIMENSIONS` | 未設定 | 移行期互換の複数形。単数形が未設定のときだけ読む |

### 接頭辞なしの変数と別名

設定の大半は `RAG_` つきだが、次の 7 つは歴史的に接頭辞なしが正:
`CHUNK_SIZE` / `CHUNK_OVERLAP` / `CHAT_MODEL` / `EMBED_MODEL` / `LLAMA_CHAT_URL` /
`LLAMA_TIMEOUT` / `QDRANT_TIMEOUT`。
これらは **`RAG_` つきの別名も受け付ける**（例: `RAG_CHAT_MODEL`、`RAG_QDRANT_TIMEOUT`）ので、
他と揃えた書き方でも設定できる。両方ある場合は接頭辞つきを優先する。
`OPENCODE_API_KEY` / `OPENCODE_GO_API_KEY`（認証）と `QDRANT_URL` / `LLAMA_SERVER_URL`（接続先）は
外部契約の名前なので別名を持たない。

### チャンク・評価

| 環境変数 | 既定値 | 単位・備考 |
| --- | --- | --- |
| `CHUNK_SIZE` | `800` | 文字。Ruri 系は 512 以下。別名 `RAG_CHUNK_SIZE` も可 |
| `CHUNK_OVERLAP` | `100` | 文字。`CHUNK_SIZE` より小さい値が必要。別名 `RAG_CHUNK_OVERLAP` も可 |
| `RAG_TOP_K` | `10` | 件。上限 1000。`evaluate` は `max(RAG_TOP_K, 10)` を取得深度に使う |
| `RAG_RERANK_MAX_DOCS` | `5` | 件。`0` も整数として許容される |
| `RAG_RERANK_PROMPT_STYLE` | `strict` | `strict` / `legacy` のみ受理。未知値・空文字は検証エラー |
| `RAG_QUESTION_MAX_CHARS` | `2000` | 文字。`query` CLI が超過を拒否する |
| `RAG_KEYWORD_NGRAM` | `0` | `1` で日本語の 2-gram を keyword term に追加（opt-in）。既定は現行契約 |
| `RAG_INGEST_CHECKPOINT` | 有効 | 既定で有効（opt-out）。`0`/`false`/`no`/`off` で無効化。payload スキーマ版が変わると自動で全量再投入に切り替わる。壊れたチェックポイントは無視して全量再投入する（fail-open） |
| `RAG_INGEST_PRUNE` | 有効 | 既定で有効（opt-out）。`0`/`false`/`no`/`off` で無効化。コーパスから消えたファイルの chunk を削除する。コレクション一覧が上限で打ち切られた場合、および**コーパスが 0 件でコレクションにデータが残っている場合**は削除せずエラーにする（fail-close） |
| `RAG_EVAL_REPEAT` | `1` | `evaluate` の計測回数。範囲外は 1〜100 にクランプ、空文字は未設定、解釈できない値はエラー（他の数値系 env と同じ規則）。読むのは `config.rs` ではなく `evaluate.rs` の `eval_repeat()` |
| `RAG_CLOUD_ENCODING_FORMAT` | 未設定 | 埋め込み要求の `encoding_format`（`base64` / `float`）。未設定ならキーを送らない |
| `RAG_CHAT_SESSION_ID` | `ragcore-session` | chat 呼び出しの `x-opencode-session`。1〜64 文字の `[A-Za-z0-9._-]` |
| `RAG_PRESET` | 未設定 | `gemini` / `opencode-go` / `nvidia`。クラウド接続先と `input_type` の既定を埋める（個別 env が優先） |
| `RAG_CLOUD_INPUT_TYPE_QUERY` | 未設定 | 埋め込み要求の `input_type`（検索クエリ側）。未設定ならキーを送らない |
| `RAG_CLOUD_INPUT_TYPE_PASSAGE` | 未設定 | 埋め込み要求の `input_type`（投入文書側）。未設定ならキーを送らない |
| `RAG_EMBED_PREFIX_QUERY` | Ruri 系は `クエリ:` の末尾に半角空白1つ、それ以外は空 | 質問への prefix |
| `RAG_EMBED_PREFIX_PASSAGE` | Ruri 系は `文章:` の末尾に半角空白1つ、それ以外は空 | 文章への prefix |
| `LLAMA_TIMEOUT`（別名 `RAG_LLAMA_TIMEOUT`） | `300 秒` | llama-server HTTP タイムアウト |
| `QDRANT_TIMEOUT`（別名 `RAG_QDRANT_TIMEOUT`） | `300 秒` | Qdrant HTTP タイムアウト |
| `RAG_ANSWER_TIMEOUT` | `60 秒` | 回答生成 1 回のタイムアウト |

### Rust

| 環境変数 | 既定値 | 単位・備考 |
| --- | --- | --- |
| `RAG_REPO_ROOT` | 未設定 | 未設定時はビルド時のリポジトリルート。相対パス・コーパス範囲の基準を変更するため、信頼できる運用者のみ設定する |
| `XDG_RUNTIME_DIR` | 未設定 | ingest ロックの置き場（`$XDG_RUNTIME_DIR/ragcore`）。未設定時は `$HOME/.cache/ragcore`、次に一時ディレクトリ + uid。XDG 標準の変数で `RAG_` 別名は持たない |

現行実装は Rust のみで、Python bridge 用のバイナリパス・タイムアウト・必須ゲートの
環境変数は読まない。stdin JSON の op モードは後方互換として残っている。

### クラウド・セキュリティ

| 環境変数 | 既定値 | 単位・備考 |
| --- | --- | --- |
| `RAG_CLOUD_ENABLED` | `0` | `1` で埋め込みをクラウドへ切り替える |
| `RAG_CLOUD_CHAT_ENABLED` | `0` | `1` で再ランク / 回答生成もクラウド。`RAG_CLOUD_ENABLED=1` が前提 |
| `RAG_CLOUD_TIMEOUT` | `60 秒` | クラウド HTTP タイムアウト（`0 < n <= 86400` 秒） |
| `OPENCODE_GO_API_KEY` | 未設定 | 正規の認証キー名。クラウド有効時は必須 |
| `OPENCODE_API_KEY` | 未設定 | 後方互換のキー名。正規キーが空の場合だけ使う |

### 優先順位と検証ルール

- 接続先は既定で loopback（`127.0.0.1` / `::1` / `localhost`）のみ許可する。リモートは **オプトイン＋許可ホスト＋https** の 3 条件が必須で、URL 内の認証情報も拒否する。
- 設定例: `RAG_ALLOW_REMOTE_ENDPOINTS=1 RAG_ALLOWED_ENDPOINT_HOSTS=llama.example.test` ＋ `LLAMA_SERVER_URL=https://llama.example.test:8090`。chat を別ホストにする場合は `LLAMA_CHAT_URL` も同じ条件で検証される。
- `RAG_CLOUD_BASE_URL` は loopback を含めて https が必須。クラウド有効時はモデル・期待次元・認証キーが未解決なら fail-closed で停止する。
- クラウド埋め込みの期待次元は `RAG_CLOUD_EMBED_DIMENSION`、複数形、既知モデル表の順に解決する。既知値は `text-embedding-3-small=1536` / `qwen3-embedding-8b=4096` / `gemini-embedding-2=3072`。解決値と `RAG_VECTOR_SIZE` が一致しない場合は停止する。
- ローカルの Ruri 系モデルは `RAG_VECTOR_SIZE=768` かつ `CHUNK_SIZE<=512` が必須。ローカルモデルの次元を既知モデル表で自動上書きすることはない。
- `RAG_EMBED_PREFIX_QUERY` / `RAG_EMBED_PREFIX_PASSAGE` を明示すると、モデル名から決まる既定 prefix より優先される。クラウド経路では旧 Python 契約に合わせて prefix を付与しない。
- 数値系 env は空文字を未設定として扱い、解釈できない値はエラーにする。
- タイムアウトは有限かつ `(0, 86400]` 秒。数値として読めない値・範囲外の値は設定検証で拒否する（既定への暗黙フォールバックはしない。空文字は未設定扱い）。
- 認証キーは `OPENCODE_GO_API_KEY` が空の場合だけ `OPENCODE_API_KEY` を使う。値はログ・例外・成果物へ出力しない。
- 現行 `evaluate` の成果物（トップレベル 22 キー）は `schema_version` / `tool_version` / `generated_at` / `collection` / `embed_model` / `chat_model` / `vector_size` / `chunk_size` / `chunk_overlap` / `top_k` / `rerank_max_docs` / `rerank_prompt_style` / `qrels_label` / `qrels_schema_version` / `modes` / `repeat` / `summary` / `results` / `heldout` / `truncated_queries` / `degraded_queries` / `latency_stats` を記録する。
  `truncated_queries` は走査打ち切りの行数、`degraded_queries` は**検索経路の一部が失敗した行数**
  （その行の指標は残った経路だけで計算されている。0 より大きいときは stderr にも警告が出る）。
  `summary` は `recall_rates` / `heldout_recall_rates` / `heldout_ndcg_rates` / `latency_stats` / `usage`。
  `corpus_sha256` と回答本文は記録しない（回答は `query` 側の成果物に含まれる）。

## qrels ファイルの使い分け

評価ラベルは 3 種類の qrels ファイルで切り替える。現行 `evaluate` は
`--qrels` と `--output` が必須で、省略時の既定出力や自動退避はない。
投入時と評価時でコーパスと `RAG_COLLECTION` を対応させること。

| qrels ファイル | 対応コーパス | コレクション | クエリ数 |
| --- | --- | --- | --- |
| `rag_poc/qrels.json` | `passkey-gateway/docs`（旧 Python 時代の全量コーパス） | `rag_poc_full` | 簡易 6 + held-out 9 |
| `rag_poc/qrels-subset.json` | `rag_poc/corpus-subset` | `rag_poc_docs` | 簡易 6 + held-out 6 |
| `rag_poc/qrels-alt.json` | `rag_poc/corpus-alt` | `rag_poc_other_domain` | 簡易 6 + held-out 6 |

次の例は `rag_poc` ディレクトリで実行する。`--corpus-dir` はリポジトリルート基準、
`--qrels` / `--output` は実行ディレクトリ基準で解決される。

```bash
# サブセットを投入してから、対応する qrels で評価する。
ragcore/target/debug/ragcore ingest \
  --corpus-dir corpus-subset --collection rag_poc_docs
ragcore/target/debug/ragcore evaluate \
  --qrels qrels-subset.json \
  --output eval-results-subset.json

# 別ドメインも専用コレクションへ投入する。
ragcore/target/debug/ragcore ingest \
  --corpus-dir corpus-alt --collection rag_poc_other_domain
ragcore/target/debug/ragcore evaluate \
  --qrels qrels-alt.json \
  --output eval-results-other-domain.json

# 全量 qrels は、対応するコレクションがすでに投入されている場合に評価する。
RAG_COLLECTION=rag_poc_full ragcore/target/debug/ragcore evaluate \
  --qrels qrels.json --output eval-results.json
```

`passkey-gateway/docs` は現行リポジトリ内に存在しない旧 Python 時代のパスである。現在の既定は実在する `corpus-subset`。
全量コーパスを再投入する場合は、実在するコーパスを `--corpus-dir` で明示し、
リポジトリ外なら `RAG_ALLOW_EXTERNAL_CORPUS=1` も設定する。
現行 `evaluate` はコーパスを走査・事前検証しないため、投入済みコレクションと
qrels の対応は利用者が確認する。出力 JSON の `qrels_label` / `collection` /
`embed_model` / `vector_size` を照合すること。

## 評価指標の計算定義

現行 `evaluate` は simple と held-out の全クエリを 4 モードで検索し、
取得深度を `max(RAG_TOP_K, 10)` とする。主な指標は次のとおり。

- simple の `recall`: 取得した `source` のいずれかに `expected` の語が含まれるかを
  大文字小文字を区別せず判定する any-match（JSON では bool）。`recall@k` や集合 recall とは異なる。
- held-out の `recall@1/3/5/10`: 上位 k 件の `source` に正解が 1 件でもあれば `true`、
  なければ `false` の query-level hit@k。正解ファイル全体の回収割合を測る集合 recall ではない。
- held-out の `nDCG@3/10`: gain=1 / discount=log2(rank+1) の DCG を IDCG で割り、
  6 桁で丸める。同一正解ファイルは最上位の 1 回だけ計上する。

held-out の正解は `relevant_sources` に列挙したファイル名。完全一致・相対パス
suffix・basename で照合する。現行実装は出力時に集約平均を計算せず、各クエリの
`recall_at` / `ndcg_at` を `heldout.results` に記録する。`summary` には集約値
（`recall_rates` / `heldout_recall_rates` / `heldout_ndcg_rates` / `latency_stats` / `usage`）が入る。

## 公開成果物の answer 除外理由

`eval-results-cloud-full.json` は旧 Python 実装が生成した公開資料で、`answer` /
`rerank_candidates` / `rerank_reply` を保持しない。生成テキストにはコーパス由来の
内部識別子が混入し得て、マスクを通しても完全なサニタイズを保証できないためである。
指標と `metric_definition` は再現可能である。

現行 Rust の `evaluate` は回答を生成・保存しない。生成テキストを確認したい場合は、
`ragcore query QUESTION --json` を別途実行し、その出力を追跡外の成果物として扱う。

## 規模と性能の実測（Rust 実装）

stub embedder（8 次元）とローカル Qdrant で測った実測値。マシン依存なので絶対値ではなく
**傾向**（どのモードが規模に比例するか）を見るために使う。

| 項目 | 条件 | 実測 |
| --- | --- | --- |
| 走査 + チャンク化 | `~/references` / `--dry-run --skip-unreadable` / `RAG_SCAN_MAX_FILES=30000` `RAG_SCAN_MAX_DEPTH=64` | 27.5 秒、最大 RSS 167 MB |
| チャンク数 | 同上 | 432,139 チャンク（`est_time~540s..8103s`） |
| 投入 | 1,423 ファイル → 41,311 チャンク | 14.0 秒（約 2,950 チャンク/秒） |
| 再投入（差分） | 同上・変更なし | 0.70 秒（`embedded=0, skipped=41311`） |
| `query --mode dense` | 41,311 points | 10 ms |
| `query --mode keyword` | 41,311 points | 810 ms |
| `query --mode hybrid` | 41,311 points | 390 ms |

### `~/references` 全体（432,139 points）での実測

`--skip-unreadable` と上限引き上げ（`RAG_SCAN_MAX_FILES=30000` / `RAG_SCAN_MAX_DEPTH=64`）で
432,139 チャンクを投入したときの実測。

| 項目 | 実測 |
| --- | --- |
| 投入（stub embedder 8 次元 → ローカル Qdrant） | **151 秒**（約 2,860 チャンク/秒）、最大 RSS 92 MB |
| `query --mode dense` | 10 ms 未満（打ち切りなし） |
| `query --mode keyword`（既定の走査上限） | 0.46 秒、**打ち切りあり**（25,600 points で停止） |
| `query --mode hybrid`（既定の走査上限） | 0.43 秒、**打ち切りあり** |
| `query --mode keyword`（`RAG_QDRANT_MAX_SCROLL_PAGES=10000`） | **7.1 秒**、打ち切りなし |
| `query --mode keyword`（全件走査・432,139 points）の**最大 RSS** | **約 1.04 GB**（打ち切り時は 69 MB） |
| `query --mode dense` の最大 RSS | 7 MB |

全件走査のメモリは**ほぼ線形**（41,311 points で 113 MB / 432,139 points で 1.04 GB、
およそ 2.5 KB/point）。100 万 point を全件走査すると 2.5 GB 前後を見込むことになる。
keyword / hybrid を大規模コレクションで完全一致させたい場合は、メモリも含めて見積もるか、
コレクションを分割するか、dense（メモリは点数の影響を受けない）を選ぶ。

つまり 43 万 point 規模では、keyword / hybrid は「**速いが不完全**（0.46 秒）」か
「**完全だが遅い**（7.1 秒）」のどちらかになる。打ち切り時は stderr に警告が出て、JSON では
`truncated: true` が返る。`evaluate` では成果物の `truncated_queries` に件数が入り、
標準出力の要約にも「走査打ち切りの行が N 件あります。この指標は不完全な候補集合に基づきます」と出る。

実例（同じ qrels・同じ 43 万 point のコレクション）:

| モード | recall | `truncated_queries` |
| --- | --- | --- |
| `dense` | 1.000 | 0 |
| `keyword` | **0.000** | **1** |

keyword の 0.000 は「検索能力が無い」のではなく「25,600 point で走査を打ち切ったため正解に
到達していない」。この違いを人間が読み取れるようにするのが `truncated_queries` と上記の警告。大規模コレクションで厳密な結果が要るなら dense（または分割）を選ぶ。

走査は**既定の上限（10,000 ファイル / 深さ 16）を超える**ため、`~/references` 全体を測るときは
上限を上げる。また `doc-specs/asciidoctor/test/fixtures/iso-8859-1.txt` のような非 UTF-8 ファイルが
混じるので、`--skip-unreadable` を付けるか `RAG_SCAN_EXCLUDE` で除外する（既定は fail-close）。

`--recreate`（staging → promote）と prune は**全件の一覧が必要**なので、この上限を課さず
終端まで読み切る（空ページまたは offset 終端で自然に停止）。検索だけが既定の上限に従う。
したがって 25,600 件を超えるコレクションでも `--recreate` は動く。

`doctor` は点数がこの上限を超えると `warn` で知らせる（終了コードは 0 のまま。失敗ではなく
「結果が不完全になり得る」注意）。`RAG_QDRANT_MAX_SCROLL_PAGES` を上げれば `ok` に戻る（1〜10000。解釈できない値・範囲外は
他の数値系 env と同じくエラー）。`suggestion` には「少なくとも何ページ必要か」
（`points_count / 256` の切り上げ）が入る。43 万 point なら 1689 で足り、1688 では打ち切られる
ことを実測で確認している。

評価では、走査が打ち切られたクエリの件数を成果物の `truncated_queries` に記録し、
0 より大きければ stderr に警告する。0 でない成果物の指標は候補集合が不完全なので比較に使わない。

`keyword` は**全ポイントを scroll する**が、走査できるのは既定で 100 ページ × 256 points =
**25,600 points** まで。それを超えるコレクションでは結果が不完全になるため、`truncated: true` と
stderr の警告（`RAG_QDRANT_MAX_SCROLL_PAGES` を上げるかコレクションを分割する案内）が出る。
上限を上げるとその分遅くなるので、点数と相談して決める。

コストは点数の線形に増える（`dense` は Qdrant の
ベクトルインデックスが効くのでほぼ一定）。大規模コーパスで `keyword` / `hybrid` が遅い場合は
`RAG_SCAN_*` ではなくコレクションの分割か `dense` の利用を検討する。

深いディレクトリツリーでは `RAG_SCAN_MAX_DEPTH`（既定 16）に到達して止まることがある
（`Markdown 走査の上限深さに到達しました（16 階層）`）。その場合は値を上げる。
非 UTF-8 のファイルが混じる場合は `--skip-unreadable` で警告して飛ばせる。

## 代表的な実測値

以下は旧 Python 実装が生成した成果物から代表的な値を抽出した歴史資料である
（全値の網羅を意図しない）。現行 Rust の `evaluate` はこれらの出力形式・repeat・
レイテンシ集計をそのまま再現しない。比較条件が表だけで完結するよう definition /
コーパス / チャンク / クエリ / repeat の列を付けた。出典に値が無い場合は `—` とする。
レイテンシは計測対象が異なる（クラウドは埋め込み平均、ローカルは
`hybrid-rerank` 検索平均）ため、definition 列と併せて読むこと。

| 指標 | 値 | definition | コーパス | チャンク | クエリ | repeat | 出典 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 全量 qwen `hybrid-rerank` の nDCG@10 | 0.6243 | evaluate query-level hit@k | `rag_poc_full`（88 ファイル） | 2200 | 9 | 10 | `eval-results-baseline.json` |
| 全量 Ruri `hybrid-rerank` の nDCG@10 | 0.7542 | evaluate query-level hit@k | `rag_poc_ruri_full`（88 ファイル） | 2200 | 9 | `—` | `eval-results-ruri-full.json` |
| クラウド Qdrant 正式パイプライン hybrid の nDCG@10 | 0.8681 | evaluate query-level hit@k | `rag_poc_cloud_full`（88 ファイル） | 214 | 9 | 1 | `eval-results-cloud-pipeline.json` |
| クラウド全量 `text-embedding-3-small` の nDCG@10 | 0.8597 | cloud_bench top10 + hit@k | 91 ファイル | 1380 | 9 | 1 | `eval-results-cloud-full.json` |
| rerank nDCG@5 | 0.8819 | cloud_bench top10 + hit@k | 91 ファイル | 1380 | 9（`rerank_query_count=9`） | 1 | `eval-results-cloud-full.json` |
| `qwen3-embedding-8b` の nDCG@10 | 0.8978 | cloud_bench top10 + hit@k | 6 ファイルのサブセット | 81 | 6 | 1 | `eval-results-cloud-qwen3-subset.json` |
| 全量 qwen `hybrid-rerank` のレイテンシ平均 | 6.22 秒 | evaluate query-level hit@k | `rag_poc_full`（88 ファイル） | 2200 | 9 | 10 | `eval-results-baseline.json`（ウォームアップ 1 回＋10 回計測＝60 サンプル） |
| qwen サブセット `hybrid` の hit@1 | 0.1667 | evaluate query-level hit@k | 6 ファイルのサブセット | 81 | 6 | 1 | 親提示値（R2-B 指示。6 クエリ中 1 件が rank1、[モデル比較の背景](explanation.md#なぜ-ruri-を比較したか)と整合） |
| qwen サブセット `hybrid` の nDCG@10 | 0.5384 | evaluate query-level hit@k | 6 ファイルのサブセット | 81 | 6 | 1 | 親提示値（R2-B 指示。同上条件） |
| `gemini-embedding-2` の hit@1 | 1.0 | cloud_bench top10 + hit@k | 6 ファイルのサブセット | 81 | 6 | 1 | `eval-results-cloud-gemini-subset.json` |
| `gemini-embedding-2` の nDCG@10 | 1.0 | cloud_bench top10 + hit@k | 6 ファイルのサブセット | 81 | 6 | 1 | `eval-results-cloud-gemini-subset.json` |

### レイテンシ実測値

`todo.md` のレイテンシ欠落項目（8.03 / 10.04 / 42.3 / 3.32 秒）を条件列
付きで追記する。値は既存記録の転記であり、新たな実計測は行っていない。

| レイテンシ | definition | コーパス | チャンク | クエリ | repeat | 出典・照合状況 |
| --- | --- | --- | --- | --- | --- | --- |
| 8.03 秒 | cloud_bench top10 + hit@k | 6 ファイルのサブセット | 81 | 6 | 1 | 親提示値（`todo.md` GC-DOCS）。ローカル JSON の `avg` とは計測範囲が異なる可能性があり要照合 |
| 10.04 秒 | evaluate query-level hit@k | `rag_poc_cloud_full`（88 ファイル） | 214 | 9 | 1 | 親提示値（`todo.md` GC-DOCS）。ローカル JSON の `avg` とは計測範囲が異なる可能性があり要照合 |
| 42.3 秒 | cloud_bench top10 + hit@k | 91 ファイル | 1380 | 9 | 1 | `eval-results-cloud-full.json` の埋め込み平均 42.259882 秒を丸めた値（一致確認済み） |
| 3.32 秒 | evaluate query-level hit@k | `rag_poc_ruri_full`（88 ファイル） | 2200 | 9 | `—` | `eval-results-ruri-full.json` の `hybrid-rerank` 検索平均 3.322006 秒を丸めた値（一致確認済み） |

8.03 / 10.04 秒は旧 Python 実装の転記値で、成果物単位の照合は未実施である。
比較用スクリプトは現行リポジトリに無いため、同一条件の再計測は現行 Rust の
検索・評価処理を使って別途行う必要がある。

### 比較表の指標定義と注記

[代表的な実測値](#代表的な実測値)の定義列と併せて読む。`—` は未計測を表す。

- `hit@1` は query-level、`set_recall@1` は集合 recall。ローカルの `recall@1` は
  `hit@1` に相当する（[評価指標の計算定義](#評価指標の計算定義)も参照）。
- 定義は 3 種。`evaluate query-level`（旧 Python の `evaluate.py`: query-level hit@1 と
  集合 set_recall@1、nDCG@10 は上位 10 件・ファイル 1 回）、`cloud_bench top10`
  （旧 Python の `cloud_bench.py`: nDCG@10 は上位 10 件・ファイル 1 回）、
  `legacy 全順位`（旧 `ndcg_at_10`、全順位ベースで現行定義と直接比較不可）。
- 旧 `ndcg_at_10=0.9034` は `legacy 全順位` の値で、現行定義（上位 10 件・
  ファイル 1 回）とは直接比較できない。成果物の
  `metric_definition.legacy_ndcg_at_10` にも記録がある
  （例: `eval-results-cloud-gemini-subset.json`）。
- レイテンシは計測対象が異なるため単純比較しない（詳細は
  [代表的な実測値](#代表的な実測値)の冒頭を参照）。
- 計測回数はクラウド `repeat=1`、ローカル全量は旧 Python 実装の repeat=10
  （ウォームアップ 1 回＋10 回計測＝60 サンプル）で混在する。rerank nDCG@5 は
  9 クエリ（`rerank_query_count=9`、n=9）の値。
- 全量ファイル数は成果物ごとに異なる。`passkey-gateway/docs` の実体は 91 ファイル、
  `eval-results-cloud-pipeline.json` は 88 ファイル／214 チャンク
  （旧比較表の 87 ファイル／214 チャンクは旧値）。
- 全量クラウドは 91 ファイル／1380 チャンク（`ingest.iter_chunks` 委譲後）、
  全量 Ruri は 88 ファイル／2200 チャンクでコーパスとチャンク条件が異なるため、
  両者の nDCG に優劣は付けられない。

## 簡易計測と正式パイプラインの使い分け

次の表は旧 Python 実装の比較である。現行 Rust CLI に同じオプションはない。

| 観点 | 旧 Python 簡易: `cloud_bench.py` | 旧 Python 正式: `cloud_ingest.py` → `evaluate.py` |
| --- | --- | --- |
| 検索 | 埋め込みコサイン類似度のみ（Qdrant を使わない） | Qdrant 投入後に `dense` / `keyword` / `hybrid` / `hybrid-rerank` の 4 モード |
| コーパス | 既定 `corpus-subset`（CLI で変更可） | `RAG_CORPUS_DIR` / `RAG_COLLECTION`（全量は `rag_poc_cloud_full`） |
| 成果物 | `eval-results-cloud-*.json`（`schema_version` なし） | `eval-results-cloud-pipeline.json`（`schema_version` あり） |
| 生成 | 生成オプションで rerank / 回答。既定は全件、件数制限オプションあり | 回答生成オプションを指定（`RAG_ANSWER_TIMEOUT` が適用） |
| 用途 | 埋め込みモデルの簡易比較。Token 消費を抑えて確認する | 本番相当の 4 モード評価と退避済み成果物の更新 |

現行 Rust は `ragcore ingest` → `ragcore evaluate --qrels PATH --output PATH` が
正式経路である。`query` は回答生成を常に試みるが、`evaluate` は回答を保存しない。
旧 Python の生成オプションは全量 9 クエリを計測した。実測値は
[代表的な実測値](#代表的な実測値)を参照。成果物の詳細は
[成果物一覧](#成果物一覧)を参照。

## 成果物一覧

現行 Rust の評価出力は `ragcore evaluate --qrels PATH --output PATH` で明示した
パスへ書き込む。既存ファイルは上書きし、自動退避はしない。以下の既存 JSON の
多くは旧 Python 実装が生成した歴史資料であり、現行 Rust のスキーマとは異なる。

| ファイル名 | 分類 | 備考 |
| --- | --- | --- |
| `eval-results.json` | 現行 Rust の出力先として使用可能 | `--output` で明示指定。上書き・退避は利用者が管理 |
| `eval-results-<UTC>.json` | 旧 Python の自動退避パターン | 現行 Rust は自動生成しない |
| `eval-results-<collection>.json` | 旧 Python の複数コレクション評価パターン | 現行 Rust は 1 回の評価で 1 ファイルを出力する |
| `eval-results-baseline.json` | 旧 Python の全量 qwen ベースライン | 88 ファイル／2200 チャンク、旧実装の repeat=10 |
| `eval-results-alt.json` | 旧 Python の別ドメイン評価 | 歴史資料として保存 |
| `eval-results-other-domain.json` | 旧 Python の別ドメイン評価 | ADR 6 ファイル／50 チャンク |
| `eval-results-ruri-subset.json` | 旧 Python の Ruri サブセット評価 | 歴史資料として保存 |
| `eval-results-ruri-full.json` | 旧 Python の Ruri 全量評価 | 88 ファイル／2200 チャンク |
| `eval-results-cloud-full.json` | 旧 Python のクラウド簡易ベンチマーク | 91 ファイル／1380 チャンク。回答本文は保存しない |
| `eval-results-cloud-pipeline.json` | 旧 Python のクラウド正式パイプライン | 88 ファイル／214 チャンクの 4 モード評価 |
| `eval-results-cloud-subset.json` | 旧 Python のクラウドサブセット評価 | 当時のチャンク条件は 300 文字 |
| `eval-results-cloud-small-subset.json` | 旧 Python の `text-embedding-3-small` 評価 | サブセット結果 |
| `eval-results-cloud-qwen3-subset.json` | 旧 Python の `qwen3-embedding-8b` 評価 | サブセット結果 |
| `eval-results-cloud-gemini-subset.json` | 旧 Python の `gemini-embedding-2` 評価 | 3072 次元、repeat=1 のサブセット結果 |
| `embedding-comparison.json` | 旧 Python の埋め込み比較 | 現行リポジトリに生成スクリプトはない |
| `cloud-local-comparison.json` | 旧 Python のクラウド / ローカル比較 | 現行リポジトリに生成スクリプトはない |
| `qrels.json` / `qrels-subset.json` / `qrels-alt.json` | 現行 Rust の評価入力 | 人手で作成・管理。`evaluate` は読み取り専用で上書きしない |

### `evaluate` 成果物のスキーマ

`--output` が書く JSON のキー。CI のゲートや可視化から読むときの契約になる。

トップレベル（21 キー）:

| キー | 型 | 内容 |
| --- | --- | --- |
| `schema_version` / `qrels_schema_version` | 数値 | 成果物・qrels のスキーマ版 |
| `tool_version` | 文字列 | 生成した `ragcore` のバージョン |
| `generated_at` | RFC 3339 | 生成時刻（UTC） |
| `qrels_label` | 文字列 | 入力 qrels のファイル名。成果物の比較条件 |
| `collection` / `vector_size` / `embed_model` / `chat_model` | — | 測定条件 |
| `chunk_size` / `chunk_overlap` / `top_k` / `rerank_max_docs` / `rerank_prompt_style` | — | 測定条件 |
| `repeat` | 数値 | クエリごとの反復回数 |
| `modes` | 配列 | 実際に評価したモード |
| `summary` | オブジェクト | モード別の `recall_rates` / `heldout_recall_rates` / `heldout_ndcg_rates` / `latency_stats` |
| `results` | 配列 | `simple_queries` の行。1 クエリ × 1 モードが 1 要素 |
| `heldout` | オブジェクト | `{"results": [...]}`。heldout の行 |
| `truncated_queries` | 数値 | 走査が打ち切られた行数。0 以外は指標が不完全 |
| `latency_stats` | オブジェクト | 全体のレイテンシ統計 |

`results` の行（12 キー）:

| キー | 内容 |
| --- | --- |
| `query` / `expected` / `mode` | 入力と評価モード |
| `hits` | 取得件数 |
| `recall` | `expected` がヒットの `source` に部分一致したか（bool） |
| `matched_sources` | 一致した `source` の配列 |
| `sources` | 取得した `source` の配列（順位順） |
| `error` / `truncated` / `rerank_unchanged` | 部分失敗・打ち切り・順位不変 |
| `latency_stats` / `usage` | レイテンシ統計とクラウド消費（ローカルは `null`） |

heldout の行（14 キー）は `expected` の代わりに `relevant_sources` / `id` / `recall_at` /
`ndcg_at` / `retrieval_k` を持つ（`expected` は採点に使わない）。

### 退避ファイルの比較条件

現行 Rust の出力では `qrels_label` / `collection` / `embed_model` / `chat_model` /
`vector_size` / `top_k` / `modes` を照合する。`corpus_sha256`・`repeat`・回答・
レイテンシ・usage は現行出力にないため、旧 Python 成果物と比較する場合は
スキーマと計測条件の差異を明示する。

現行 Rust は `generated_at` を UTC の RFC 3339 で出力する。旧 Python 資料には
公開時に日付精度へ丸めた運用があるが、現行の公開ゲートは
`check_eval_results` の実装を正とし、値の直接編集や自動丸めは前提にしない。

## Rust op の配線状況

`ragcore` の stdin JSON op は 11 件（`chunk` / `cosine` / `cosine_batch` /
`distribution` / `recall` / `ndcg` / `latency` / `fingerprint` /
`point_id` / `check_eval_results` / `rrf_fuse`）である。現行実装は Rust のみで、
Python bridge や Python へのフォールバックはない。

本番経路は Rust 関数を直接呼ぶ。`ingest` は `chunk_text` / `point_id`、
`query` は `rrf_fuse`、`evaluate` は `recall_at` / `ndcg_at` を使う。
`cosine` / `cosine_batch` / `distribution` / `latency` / `fingerprint` は
stdin JSON op として利用できるが、現行の検索・評価 CLI からは呼ばれない。
`check_eval_results` も検索・評価経路ではなく、成果物検査用の独立 op である。

```bash
# rag_poc ディレクトリで実行する。
printf '%s\n' '{"op":"check_eval_results","paths":["eval-results.json"]}' \
  | ragcore/target/debug/ragcore
```

各 op の入力フィールドは次のとおり（すべて stdin の 1 行 JSON）。

| op | 必須フィールド | 出力 |
| --- | --- | --- |
| `chunk` | `text`, `chunk_size`, `overlap` | チャンク文字列の配列 |
| `cosine` | `a`, `b`（数値配列） | コサイン類似度 |
| `cosine_batch` | `pairs`（`[a, b]` の配列） | 類似度の配列 |
| `distribution` | `scores`（数値配列） | 分布の統計 |
| `recall` | `relevant`, `retrieved`, `k` | recall@k |
| `ndcg` | `relevant`, `retrieved`, `k` | nDCG@k |
| `latency` | `samples`（数値配列） | レイテンシ統計 |
| `fingerprint` | `paths`（`{"path": "...", "content": "..."}` の配列。`content` は `text` でも可） | コーパスの fingerprint |
| `point_id` | `source`, `chunk_index` | Qdrant の point ID |
| `check_eval_results` | `paths`（成果物パス配列） | 検査結果と診断 |
| `rrf_fuse` | `rankings`（順位配列の配列。要素は `{"id": ...}` か ID そのもの）, `top_k` | 融合後の `{id, score}` 配列 |

`op` が無い場合は `missing "op" field` を、未知の op は `unknown op: <名前>` を stderr に
`{"error": ...}` の形で出して終了コード 1 を返す。`paths` の要素の形が違う場合も、黙って空文字で
埋めずにエラーを返す（意味の無い fingerprint を返さない）。

## 埋め込み単価

以下は 2026-11-26 時点の旧 Python 資料に記載された opencodeGO の埋め込みモデルの
1M 入力トークン単価である（[公式 Go ドキュメント](https://opencode.ai/docs/console/go/)）。
現行価格は再確認を要する。Go 上限内の要求では `usage.cost` が `0` になり、
消費は `opencode.allowance` 側に報告されるという資料である。

usage の蓄積・ホワイトリスト化は実装済みだが、実 API レスポンスとの照合・
実請求との照合は未実施である。現行 Rust は `CloudClient` 内に usage を保持し、
cloud rerank 実行時のみ `query --json` の `usage` に公開する。
`evaluate` の成果物には公開していない。

| モデル ID | 1M 入力トークン単価 |
| --- | --- |
| `text-embedding-3-small` | $0.02 |
| `qwen3-embedding-8b` | $0.01 |
| `gemini-embedding-2` | $0.20 |

単価は `qwen3-embedding-8b` の方が安いが、日本語コーパスでは
`text-embedding-3-small` が精度・レイテンシともに上回った
（`eval-results-cloud-small-subset.json` / `eval-results-cloud-qwen3-subset.json`）。
`gemini-embedding-2` は 3072 次元で、`eval-results-cloud-gemini-subset.json`
に計測値がある（**hit@1=1.0 / nDCG@10=1.0**、6 ファイルのサブセット・
6 クエリ・repeat=1）。値は[代表的な実測値](#代表的な実測値)にも追記した。
エンドポイントは `https://opencode.ai/inference/go/openai/v1/embeddings` で、
`dimensions` 指定が可能。`encoding_format` は `RAG_CLOUD_ENCODING_FORMAT`
（`base64` / `float`、未指定時は従来どおりキーを送らない）で指定できる。
埋め込みリクエストには `x-opencode-session` が不要で、RAG ライブラリから直接呼べる
（chat 呼び出しには `x-opencode-session` を付与する。session ID は
`RAG_CHAT_SESSION_ID` で変更可能、既定 `ragcore-session`）。

本章はモデルごとの公表単価であり、成果物に記録される実コストの出所とは別である。
後者は[コストと token 推定キー](#コストと-token-推定キー)を参照。

## コストと token 推定キー

usage の記録処理は実装済みだが、実 API レスポンスとの照合・実請求との照合は
未実施である。現行 Rust の `CloudClient` はレスポンスから有限数値と既知の
`billing_source` だけを蓄積し、直近 1 リクエスト分のホワイトリストを保持する。
`RAG_CLOUD_CHAT_ENABLED=1` で rerank を実行した場合のみ `SearchResult.usage` と
`query --json` の `usage` に公開する（ローカル llama 経路では `null`）。
`evaluate` の成果物には公開していない。

現行 Rust の内部キーは次のとおり。

| アクセサ | 主なキー | 内容 |
| --- | --- | --- |
| `Usage::safe()` / `CloudClient::usage_snapshot()` | `prompt_tokens` / `completion_tokens` / `total_tokens` / `cost` / `cost_usd` / `allowance` / `list_cost` / `billing_source` | 呼び出し内で蓄積した有限数値。既知の課金ソースだけを保持 |
| `CloudClient::usage().last_raw()` | 同じホワイトリスト | 直近 1 リクエスト分。秘密値は含めない |

旧 Python の `eval-results-cloud-*.json` は、内部実装とは異なる次のキーで
usage / summary を記録していた。すべての成果物に全キーが存在するとは限らない。

| キー | 値 | 旧 Python 実装での意味 |
| --- | --- | --- |
| `usage.cost_source` | `api` / `go-allowance-zero` / `api-zero` / `estimated` / `None` | API 実値／Go 上限内／cost 0.0（手掛かりなし）／単価推定／判定不能 |
| `usage.allowance_usd` | 小数 | Go の上限に対する要求単位の消費ドル（API の `opencode.allowance`） |
| `usage.list_cost_usd` | 小数 | モデルの定価ドル（API の `opencode.list_cost`） |
| `usage.billing_source` | `free` / `balance` / `go` / `go-plus` / `byok` | 課金ソース。列挙外は破棄 |
| `usage_raw_sample` | リスト（最大2件） | 直近リクエストの生 usage ホワイトリスト。全バッチ代表ではない |
| `summary.estimated_cost_usd` | 小数または `None` | API cost を 6 桁で保持。cost が無ければ単価 × total_tokens の 6 桁推定 |
| `summary.estimated_cost_from_tokens_usd` | 小数（12 桁） | 6 桁丸めで 0.0 に潰れる場合のトークン由来見込み |
| `usage.estimated_cost_from_tokens_usd` | 小数（12 桁） | 同上（`usage` 側にも記録） |

[Inference API / Cost](https://opencode.ai/docs/console/api/inference/#cost) の
資料では `usage.cost` は残高請求額で、Go の上限内利用では `0` になる。
`allowance` / `billing_source` / `list_cost` は実質消費の手掛かりであり、
`cost=0.0` は課金ゼロを意味しない。ただし本 PoC では実 API レスポンスとの
照合・実請求との照合は未実施である。

`estimated_cost_from_tokens_usd` は埋め込み単価（0.02 / 0.01 / 0.20 USD
per 1M）を `total_tokens` に掛けた旧 Python 実装の概算である。生成トークンが
混在する評価では請求額との照合に使えない。単価の資料は
[Go / embedding models](https://opencode.ai/docs/console/go/#embedding-models) を参照する。
実請求との照合には [Usage export API](https://opencode.ai/docs/console/api/usage-export/)
（モデル別 `cost_usd` / トークン）と Go の usage percent が必要だが、未実施である。

## 検証

再確認手順は次のとおり（`rag_poc` ディレクトリで実行）。

```bash
markdownlint-cli2 docs/*.md
rust-script "$HOME/.agents/skills/okf/scripts/okf_validate.rs" docs/reference.md
```

転記漏れの確認には次を用いる。

```bash
grep -nE "0\.6243|0\.7542|0\.8681|0\.8597|0\.8819|0\.8978|6\.22|0\.1667|0\.5384|0\.9034" docs/reference.md
grep -nE '^#{2,3} (hits スキーマ|CLI オプション|埋め込み単価|比較表の指標定義と注記|簡易計測と正式パイプラインの使い分け)' docs/reference.md
```

## 参照元

- [rag_poc/README.md](../README.md): 現行 CLI の入口
- [rag_poc/docs/index.md](index.md): 詳細ドキュメントの索引
- `ragcore/src/main.rs`: サブコマンドと引数
- `ragcore/src/config.rs`: 環境変数、既定値、接続先・クラウド検証
- `ragcore/src/query.rs` / `ragcore/src/search.rs`: 検索・再ランク・回答・hits スキーマ
- `ragcore/src/ingest.rs` / `ragcore/src/evaluate.rs`: 投入・評価・出力形式
- `ragcore/src/cloud.rs`: クラウド API、リトライ、usage の内部蓄積
- 分割前 README スナップショット（`/tmp/README-full-backup.md`）と既存評価 JSON:
  旧 Python 実装の歴史資料・実測値の出典

## 出力ファイルと入力の扱い

- `--output` / `--csv` / `--summary` で既存ファイルを指定すると `[warn] overwriting existing file: <path>` を stderr に出してから上書きする。重要なファイルを誤って指さないよう注意する。
- ファイル出力は**原子的**（一時ファイル → flush → fsync → rename）。途中で落ちても半端なファイルを残さない。
- 出力先のディレクトリが存在しない場合は、書き込み前に
  `output directory does not exist: <path>` で止まる（`evaluate` は検索を始める前に検査する）。
  書き込みに失敗した場合は OS の理由（`No such file or directory (os error 2)` など）を添える。
- 読み込み系（`--input` / `--left` / `--right` / `--qrels`）の失敗メッセージには対象パスを含める。
- コーパス内のシンボリックリンクは読み取り前に拒否する（コーパス外のファイルを読ませない）。
- `RAG_ALLOWED_ENDPOINT_HOSTS` にホスト名だけを書いた場合、そのホストの**既定ポート**（https は 443、http は 80）だけを許可する。非既定ポートを使うときは `host:port` 形式で明示する。

## 評価指標の定義

- `recall` / `recall_rates`: **query-level hit@k**。上位 k 件に正解が 1 件でも含まれれば 1.0、無ければ 0.0。標準的な recall@k（`|正解∩取得| / |正解|`）ではない。

- `ndcg_at`: gain=1、discount=log2(rank+1)。同じ正解は最初の 1 回だけ計上し、理想値（IDCG）も正解の重複を除いた件数で計算する。

- 正解が 0 件のクエリは 0.0 になる。qrels の `expected` は空にしないこと。
  heldout の `relevant_sources` が空の行があると
  `[warn] N 件の heldout 行で relevant_sources が空です（nDCG は必ず 0 になります）` を出す。

  `expected` が空の行があると `evaluate` は
  `[warn] N 件の行で expected が空です（recall は必ず 0 になります）` を stderr に出す
  （0.000 を「実測の低スコア」と誤読しないため）。

- RRF の同点は `str(id)` の辞書順で決める（文字列 ID に引用符は付けない）。

### `query` の 3 つの動作モード

`query` は引数の組み合わせで動作が変わる。同時指定できないものは明示的にエラーになる。

| モード | 指定 | 動作 |
| --- | --- | --- |
| 通常検索 | `query "<質問>"` | 検索して結果（と既定では回答）を返す |
| 再描画 | `query --input PATH` | 保存済み JSON を読み、検索し直さずに再整形する（フィルタ・`--top-k`・`--sort` を適用） |
| バッチ | `query --questions-file PATH` | 1 行 1 質問（プレーンテキスト）をまとめて検索し JSONL で返す（`--format`/`--json` はエラー、未指定なら JSONL） |

`--input` と `--questions-file` の同時指定はエラー。両モードでは位置引数 `<質問>` を省略できる。
`--json` と矛盾する `--format`（例: `--json --format csv`）はエラー。バッチはフィルタと `--sort` を適用し、各 hit に `question` と `mode` を付ける。

## ingest の状態と復旧

ingest は checkpoint / staging / recreate の状態遷移を `ragcore/src/ingest.rs` が所有する。

| 状態 | 意味 | 復旧 |
| --- | --- | --- |
| checkpoint なし / `Outdated` | 未投入、または payload スキーマ版が古い | そのまま `ingest`（1 回だけ全量再投入） |
| `--recreate` が途中で落ちた | `{collection}__staging` が残る | そのまま再実行すると staging を消して作り直す。通常の `ingest` は staging に触らないので無害 |
| checkpoint の書き込みに失敗 | ディスク容量・権限など | `[ingest] checkpoint write skipped: ...` を出して **ingest は成功**する（次回は全量再取り込み） |
| checkpoint の版が古い | `version` / `payload_schema_version` が現行と違う | 全量再投入になる（自動）。`doctor` では `skip`（`チェックポイントは旧形式`）で、**error にしない** |
| checkpoint が壊れている | JSON 不正・権限なし | ファイルを削除して `ingest`（`doctor` が検出） |
| `__staging` が残っている | `--recreate` が途中で失敗 | `ingest --recreate --yes` を再実行（成功時に staging は消える） |
| ロックが残っている | 別の ingest が実行中、または異常終了 | ロックには PID・プロセス開始時刻・ホスト名を記録している。PID が消えている、または開始時刻が一致しない（PID 再利用）場合は次回起動時に自動で奪う。`kill -9` 後も再実行するだけで回復する |

`doctor` はこれらを読み取って表示するだけで、遷移は行わない。

### checkpoint のキー

`source` + `chunk_index` + 本文 SHA-256 の 3 要素（`\0` 区切り）。本文だけをキーにすると、
**同一ファイル内に同じ本文のチャンクが複数ある**場合（空チャンクや定型文）に 1 つへ潰れ、
中断 → 再実行で書き込み済みと誤判定されて点が欠落する。キー形式を変えたので
`CHECKPOINT_VERSION=2` より古い checkpoint は全量再投入になる。

## qrels のフィールドの役割

`simple_queries` と `heldout_queries` は同じ名前のフィールドを持ちますが、採点での使われ方が違います。

| フィールド | simple_queries | heldout_queries |
| --- | --- | --- |
| `query` | 検索文 | 検索文 |
| `expected` | ヒットした `source` に**部分一致**させる語 | **採点に使わない**（下書き用） |
| `relevant_sources` | 使わない | ヒットした `source` と照合する正解パス（**唯一の採点入力**） |
| 指標 | `recall`（bool） | `recall@k` / `nDCG@k` |

`relevant_sources` は **コーパス root からの相対パスを `/` 区切り**で書きます（`gen-qrels` が出す形式）。
`source_matches` は完全一致、または `/` を含む期待値の suffix 一致だけを認めるため、**basename 単体（例: `doc.md`）は suffix 照合されません**。`docs/doc.md` のように `/` を含めてください。

`<FILL_QUERY>` / `<FILL_TERM>` などのプレースホルダが残っている qrels は `evaluate` がエラーにします。
`--auto-fill` は `simple_queries` の `query` / `expected` と、`heldout_queries` の `query` を下書きします
（heldout に `expected` は作りません）
（既にプレースホルダでない値が入っている項目はそのまま残します）。生成された下書きは必ず目視で確認してください。

### 評価するモードを限定する

埋め込みが使えない環境（llama-server 停止・クラウド鍵なし）では `evaluate` が dense で失敗します。
`--mode` で評価対象を絞れます（カンマ区切り）。

```bash
ragcore evaluate --qrels qrels.json --output eval.json --mode keyword
```

## 依存サービスに繋がらないとき

| 状況 | メッセージ（先頭） | `error_code` / `retryable` |
| --- | --- | --- |
| Qdrant が起動していない | `Qdrant への接続に失敗しました (connection error: …); QDRANT_URL と起動状態を確認してください` | `connection` / true |
| llama-server が起動していない | `llama-server への接続に失敗しました (connection error: …); LLAMA_SERVER_URL と起動状態を確認してください` | `connection` / true |
| コーパスが無い | `corpus directory not found; set --corpus-dir or RAG_CORPUS_DIR to an existing directory` | `unknown` / false |

`error_code: connection` は再試行してよい失敗です。URL に資格情報を含めると設定検証で拒否されるため、
メッセージに出る URL に秘密は入りません（`QDRANT_URL must not contain credentials`）。

## コレクションが無いとき

`query` / `stats` / `doctor` は、指定したコレクションが無い場合に
`collection '<名前>' does not exist; run ingest first` を返します（Qdrant の生の `HTTP 404` は出しません）。
`RAG_COLLECTION` の指定ミスか ingest 忘れを切り分けられます。

`hybrid` / `hybrid-rerank` では dense 側と keyword 側の両方が同じ文言で `errors` に記録され、
`degraded: true` になります。

## 部分失敗（degraded）の扱い

`hybrid` / `hybrid-rerank` は片側の検索が失敗しても、成功した側の結果を返します。
その場合 JSON に `"degraded": true` と `errors`（`stage` / `mode` / `type` / `message` /
`error_code` / `retryable` / `attempts`）が入ります。
text 形式では末尾に `> degraded: some search paths failed (see errors in --format json)` を出します
（単一モード・複数モードのどちらでも。`markdown` / `jsonl` など他の形式では出しません）。

`hits` が空でも `degraded` が true なら「該当なし」ではなく「一部経路が失敗」です。
複数モード（`--mode a,b`）の JSON には、セクションごとの値に加えてトップレベルにも
`degraded` と `any_truncated` を出します（全体を 1 箇所で判定できるようにするため）。

`dense` を明示指定して埋め込みが使えない場合（llama-server 停止・クラウド鍵なし）はエラーになります。
そのメッセージには `--mode keyword` への切り替え案内が含まれます（keyword は Qdrant だけで動くため）。

## JSON 出力の共通メタ

`query`（単一・複数モード）の JSON には `meta` が入ります（追加フィールドなので既存の消費側は無視できます）。

```json
{"meta": {"tool": "ragcore", "version": "0.2.0", "collection": "rag_poc_docs", "mode": "dense"}}
```

`evaluate` の成果物は従来どおり `generated_at` / `schema_version` / `collection` / `embed_model` を持ち、
`--mode` で絞った場合は `modes` に**実際に評価したモードだけ**が入ります（`tool_version` も追加）。

致命的エラーは stderr に次の形で出ます（`error` は従来どおり）。

```json
{"error": "...", "error_code": "timeout|connection|auth|busy|invalid_response|validation|unknown", "retryable": true}
```

## compare の回帰ゲート

`compare` は評価成果物どうしなら指標の差分を、query 成果物どうしならヒットの差分を表示します。
**比較できない組み合わせ**では stderr に警告を出します:

- `qrels_label` / `collection` / `corpus_sha256` が違う
- `degraded_queries`（検索経路の一部が失敗した行数）が違う
- `truncated_queries`（走査打ち切りの行数）が違う

劣化・打ち切りがある成果物は指標が不完全な候補集合に基づくため、正常な成果物との差分を能力差と
誤読しないよう比較不能として扱います（片方に情報が無い古い成果物は咎めません）。

```bash
# 指標の劣化を許容幅つきで検査する（超えたら終了コード 1）
ragcore compare --left before.json --right after.json --max-recall-drop 0.05 --max-ndcg-drop 0.05

# ヒット差分（同一なら明示行が出る）
ragcore compare --left q1.json --right q2.json
# → no hit differences (10 hits compared)
```

- しきい値は評価成果物にだけ適用できます（query 成果物に付けるとエラー）
- `evaluate --baseline` でも同じ判定を行い、条件が違えば同じ警告を出す
- 左右で `qrels_label` / `collection` / `corpus_sha256` が違う場合は
  `[warn] 比較対象の条件が揃っていません: qrels (a.json vs b.json)…` を stderr に出す。
  別条件の指標差は意味を持たないため、警告が出た比較結果を回帰判定に使わない
- ヒット差分が無いときは `no hit differences (N hits compared)` を出します（CSV は `# no hit differences` 行）
- 同じ成果物を左右に渡しても「比較は成功した」と分かる出力になります

## フィルタと件数の関係

メタデータフィルタ（`--source-prefix` / `--source-exclude` / `--heading-contains` /
`--modified-after` / `--modified-before` / `--min-score`）は検索後に適用します。そのままだと
上位 `--top-k` 件に該当が少ないとき結果が目減りするため、**フィルタ指定時は候補を
`top_k × 8`（上限 500 件）取得**し、フィルタと並べ替えの後に `--top-k` 件へ絞ります。

```console
# フィルタ無し（上位 3 件に rag/corpus が 1 件だけ）
ragcore query "Rustonomicon" --mode keyword --top-k 3 --no-answer
# フィルタあり（候補を増やしてから絞るので 3 件揃う）
ragcore query "Rustonomicon" --mode keyword --top-k 3 --source-prefix rag/corpus --no-answer
```

候補の上限（500 件）は安全弁です。該当が極端に少ないコーパスでは `--top-k` より少ない件数が返ります。

## 大規模コーパスの扱い

外部の大きなコーパス（数千ファイル）を索引化するときの設定。

| 変数 / フラグ | 既定 | 意味 |
| --- | --- | --- |
| `--allow-external-corpus` / `RAG_ALLOW_EXTERNAL_CORPUS=1` | 無効 | リポジトリ外のコーパスを許可する |
| `RAG_SCAN_MAX_FILES` | `10000` | 走査するファイル数の上限（1〜200000）。上限到達時のエラーにも最大値を併記する |
| `RAG_SCAN_MAX_DEPTH` | `16` | 走査する深さの上限（1〜64）。上限到達時のエラーにも最大値を併記する |
| `RAG_SCAN_EXCLUDE` | なし | 追加で除外するディレクトリ名（カンマ区切り） |
| `--checkpoint PATH` / `RAG_CHECKPOINT_PATH` | コレクション別 | チェックポイントの保存先 |
| `--skip-unreadable` | 無効（fail-close） | 読めないファイル（非 UTF-8 等）を警告して飛ばす |

`gen-qrels` も `--allow-external-corpus` を受け付けます。

既定の除外ディレクトリは `.git` / `target` / `node_modules` / `__pycache__` / `.venv` / `venv` /
`dist` / `build` / `.cache` / `vendor` / `.idea` / `.vscode`。`RAG_SCAN_EXCLUDE` はこれに**追加**する。

走査中は 1000 件ごとに `[ingest] scanned N files...` を stderr に出す。
`--dry-run` は `embed_batches`（チャンク数 ÷ 16）と概算時間（1 バッチ 300ms 仮定）も表示する。
実測ではないため、目安として使う。

読めないファイルがあると既定では全体が失敗する（どのファイルかをエラーに含む）。`--skip-unreadable` を
付けると警告して続行し、末尾に `skipped N unreadable files` を出す。上限に達した場合は
どの上限かと引き上げ方（環境変数名）をエラーに含める。

通常の ingest も `--recreate` も「16 チャンク埋め込み → そのまま投入」を繰り返す（全件を先に埋めない）。
数十万チャンクでもベクトルでメモリを圧迫せず、中断時の損失も 1 バッチ分に抑えられる。

ただし **`--recreate` の昇格段階だけは全件をメモリに載せる**（staging から読み戻して検証してから
元コレクションを上書きするため）。41,311 チャンク・8 次元で実測 206 MB（通常の ingest は 29 MB）。
`scrolled.points` の clone をやめて 420 MB から半減させたが、コーパス規模に比例する点は残る。
数百万チャンク規模で `--recreate` を使う場合はメモリを見積もること。

大量コーパスでは 1 回の ingest に数時間かかる。upsert が成功したチャンクは
`<checkpoint>.journal` に 1 行ずつ追記され（先頭行に payload スキーマを記録し、スキーマが変わったジャーナルは無視する）、**中断しても次回はその続きから再開**する
（`[ingest] journal: N chunks from a previous run` と表示）。正常完了時にチェックポイントへ
畳み込まれ、ジャーナルは削除される。

チェックポイントは既定でコレクションごとに分かれる（`target/ingest-checkpoint-<collection>.json`）。
既定コレクション `rag_poc_docs` だけは従来の `target/ingest-checkpoint.json` を使う。

## qrels の下書き生成

```console
$ ragcore gen-qrels --corpus-dir ~/knowledge --allow-external-corpus \
    --output qrels.json --auto-fill
[gen-qrels] auto-fill: filled 1 simple_queries
[gen-qrels] auto-fill: filled 11, left as-is 0
wrote qrels.json with 11 heldout entries; auto-fill drafted query/expected for simple and heldout
```

`--auto-fill` はコーパスの見出しとファイル名から下書きを作ります（検索は使いません）。

- `simple_queries` の `expected` は**ファイル名（拡張子なし）**。`expected` はヒットの source への部分一致なので、
  本文の語ではなくファイル名を使う
- `heldout_queries` の `id` は**相対パス**由来（`a/one.md` → `a-one`）。ベース名だけだと同名ファイルで衝突する
- 生成した下書きは必ず目視で直すこと。そのままのスコアを成果として扱わない

## クラウド経路のエラー分類

致命的エラーの `error_code` / `retryable` は次のように決まります（`gate::classify_error_message`）。

| 状況 | `error_code` | `retryable` |
| --- | --- | --- |
| `HTTP 401` / `HTTP 403` | `auth` | false |
| `HTTP 408` / `HTTP 429` | `connection` | true |
| `HTTP 500` / `502` / `503` / `504` | `connection` | true |
| その他の `HTTP 4xx`（400 など） | `unknown` | false |
| タイムアウト | `timeout` | true |
| 接続失敗（`connection error: could not connect`） | `connection` | true |
| 応答の形が不正（`failed to parse` / `解析できませんでした` / `レスポンスに data がありません` / `content を取得できませんでした`） | `invalid_response` | true |
| 同じコレクションを別プロセスが処理中（`another ingest seems to be running`） | `busy` | **true**（待てば通る） |
| 利用者が直せる入力・設定の誤り（`unknown --mode` / `unknown op` / `--top-k must be between` / `must be set` / `is required` / `not found` / `does not exist` / `already exists; pass --force` / `missing …` / `is not valid JSON` / `invalid JSON` / `has no queries` / `unknown preset` / `cannot be used together` / `expects a saved query artifact` / `expects an evaluation artifact` / `requires RAG_…`（必要な設定が未指定） / 埋め込み次元の不一致 / 走査の上限件数・上限深さ / `クライアントを構築できません`（URL 不正）/ `…が必要です` など） | `validation` | false |

`RAG_CLOUD_CHAT_ENABLED=1` のときは `RAG_CLOUD_MODEL` が必須です（空文字は設定エラーとして拒否）。
