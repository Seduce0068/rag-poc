---
type: Reference
title: "rag_poc — Rust のみのローカル RAG"
description: "Rust と llama-server / Qdrant によるローカル RAG のセットアップ、CLI、検証手順。"
tags: [rag, rust, cli]
generated:
  by: "team:rag-poc"
  at: "2026-11-29T14:38:11+09:00"
verified:
  - by: "agent:metadata-cleanup-impl"
    at: "2026-11-29T14:40:06+09:00"
status: "stable"
stale_after: "2027-02-28T00:00:00+09:00"
---

> - **何か**: llama.cpp (llama-server) または opencodeGO の埋め込み + Qdrant を使う RAG を Rust だけで実装したもの。
> - **前提**: 既定は llama-server / Qdrant がローカル起動済み、Rust toolchain。
> - **最初のコマンド**: `cargo build --manifest-path ragcore/Cargo.toml` → `ragcore/target/debug/ragcore ingest --corpus-dir <DIR>` → `ragcore/target/debug/ragcore query '質問' --json`
> - **検証**: `cargo test --manifest-path ragcore/Cargo.toml` と `cargo clippy --manifest-path ragcore/Cargo.toml --all-targets --locked -- -D warnings -D clippy::undocumented_unsafe_blocks`

## 初回の流れ（最短）

```bash
# 0. release バイナリをビルドする（以降のコマンドは release パスを参照します）
cargo build --release --manifest-path ragcore/Cargo.toml

# 1. 設定ファイルを作る（プリセット: local / gemini / nvidia / opencode-go）
ragcore/target/release/ragcore init --preset gemini --output .env

# 2. .env を現在のシェルへ読み込む（init はファイルを書くだけで自動読込しない）
set -a; source .env; set +a
# <SET_ME> が残っていないか確認する
grep -n '<SET_ME>' .env

# 3. 設定と接続先を確認する（error があれば hint に従って直し、再実行）
ragcore/target/release/ragcore doctor --format text

# 4. コーパスを投入する（何が投入されるか先に見たいときは --dry-run）
ragcore/target/release/ragcore ingest --dry-run
ragcore/target/release/ragcore ingest

# 5. 検索して確認する
ragcore/target/release/ragcore query "対象の質問" --format markdown

# 6. 評価する（qrels は雛形。`<FILL_QUERY>` / `<FILL_TERM>` を埋めるか --auto-fill の下書きを確認する）
ragcore/target/release/ragcore gen-qrels --corpus-dir corpus-subset --output qrels.json --auto-fill
ragcore/target/release/ragcore evaluate --qrels qrels.json --output eval.json
```

> **パスの基準に注意**: `--corpus-dir` は**リポジトリルート**基準、`--qrels` / `--output` は
> **実行ディレクトリ**基準で解決されます。別ディレクトリから実行するときは `--corpus-dir` に
> 絶対パスを渡してください（実行ディレクトリ基準と食い違う場合は警告が出ます）。

**doctor が error のとき**は、`--format text` の `hint:` 行を先に確認する。よくある原因は
Qdrant (`QDRANT_URL`) の未起動、`.env` の読み込み忘れ、埋め込みサーバ (`LLAMA_SERVER_URL`) の未起動、
クラウド利用時の API キーまたは `RAG_ALLOWED_ENDPOINT_HOSTS` の不足。直したら doctor を再実行し、
error が消えてから ingest へ進む。

### 生成物の置き場所

| 段階 | 出力先 |
| --- | --- |
| `init` | `.env`（`--output` で変更可） |
| `doctor` | 標準出力のレポート（`--format json` で JSON） |
| `ingest` | Qdrant コレクション（`RAG_COLLECTION`）。ローカルには `--summary PATH` を指定したときだけ JSON を書く |
| `query` | 標準出力（`--output PATH` で同一内容をファイルへ） |
| `evaluate` | `--output` の JSON（`--csv` でクエリ別 CSV） |
| `compare` | 標準出力（`--output` で ファイルへ） |
| `gen-qrels` | `--output` の JSON |

## まず動かす

前提: Qdrant（既定 `http://127.0.0.1:6333`）と、埋め込みを提供する llama-server
（または `RAG_CLOUD_ENABLED=1` のクラウド設定）が必要。`.env` は `ragcore init --preset ...`
で作れる。設定の確認は `ragcore doctor` で行う（`--format text` が読みやすい）。

リポジトリルートで実行する（Kubuntu 想定）。前提・最小 env・コマンド例・よくある失敗を
シナリオ別に示す。env 名は `docs/reference.md` を正とする。

### シナリオ 1: ローカル完結（llama-server が embed と chat の両方を提供）

**前提**: Rust toolchain、llama-server（埋め込み + chat 両対応の GGUF）、Qdrant が
ローカル起動済み。

**最小 env**:

```bash
export RAG_CORPUS_DIR=corpus-subset
export LLAMA_SERVER_URL=http://127.0.0.1:8090
export LLAMA_CHAT_URL=http://127.0.0.1:8090
export QDRANT_URL=http://127.0.0.1:6333
export EMBED_MODEL=kun432/cl-nagoya-ruri-base
export CHAT_MODEL=qwen2.5:3b
export RAG_VECTOR_SIZE=768
export CHUNK_SIZE=300
export CHUNK_OVERLAP=50
export RAG_EMBED_PREFIX_QUERY='クエリ: '
export RAG_EMBED_PREFIX_PASSAGE='文章: '
```

**コマンド例**:

```bash
llama-server -m ~/models/ruri-F16.gguf --embedding --port 8090 --host 127.0.0.1 -ngl 0 -c 512
cargo build --manifest-path ragcore/Cargo.toml
ragcore/target/debug/ragcore ingest \
  --corpus-dir "$RAG_CORPUS_DIR" \
  --collection knowledge_rust
ragcore/target/debug/ragcore query 'Pin<&mut Self> が必要な理由は？' \
  --mode hybrid --json
```

**よくある失敗**:

- `answer_error` → chat 未設定（`LLAMA_CHAT_URL` / `LLAMA_SERVER_URL` が chat 非対応）
- 次元不一致 → `RAG_VECTOR_SIZE` を埋め込みモデルの次元に合わせる

**大きなコーパス（例: `~/references` 全体）を入れるとき**は、既定の走査上限と非 UTF-8
ファイルで止まる。次の 3 つを付けると通る（詳細は
[docs/reference.md](docs/reference.md) の「規模と性能の実測」）。

```bash
RAG_SCAN_MAX_FILES=30000 RAG_SCAN_MAX_DEPTH=64 \
  ragcore ingest --skip-unreadable --corpus-dir "$HOME/references"
```

- 上限は 10,000 ファイル / 深さ 16 が既定（エラー文に最大値が出る）
- `--skip-unreadable` を付けないと、非 UTF-8 ファイル 1 つで走査全体が止まる（fail-close）

### シナリオ 2: フルクラウド（`RAG_CLOUD_ENABLED=1`、OpenAI 互換エンドポイント）

**前提**: Rust toolchain、Qdrant（ローカルまたは許可済みリモート）、クラウドの API キー。
埋め込みと chat の両方がクラウド経路になる。

**重要な制約**: `RAG_CLOUD_CHAT_ENABLED=1` は `RAG_CLOUD_ENABLED=1` を要求し、
`RAG_CLOUD_ENABLED=1` は埋め込みもクラウドへ切り替える。したがって
「ローカル埋め込み + クラウド chat」の構成は未対応である。
また OpenCode Go は埋め込みモデルを収録していないため、埋め込みは
Gemini / NVIDIA NIM / その他の OpenAI 互換 API を使う。

**最小 env**（Gemini の例。`RAG_PRESET=gemini` で接続先と input_type を省略できる）:

```bash
export RAG_CORPUS_DIR=corpus-subset
export QDRANT_URL=http://127.0.0.1:6333
export RAG_VECTOR_SIZE=3072
export CHUNK_SIZE=800
export CHUNK_OVERLAP=100
export RAG_CLOUD_ENABLED=1
export RAG_CLOUD_CHAT_ENABLED=1
export RAG_PRESET=gemini
export RAG_CLOUD_EMBED_MODEL=gemini-embedding-2
export RAG_CLOUD_EMBED_DIMENSION=3072
export RAG_CLOUD_MODEL=deepseek-v4.1-flash
export OPENCODE_GO_API_KEY="ここに実際のキーを入れる"   # 山かっこ（<...>）はシェルのリダイレクト記号になるため引用する
export RAG_ALLOW_REMOTE_ENDPOINTS=1
export RAG_ALLOWED_ENDPOINT_HOSTS=generativelanguage.googleapis.com
```

**コマンド例**:

```bash
cargo build --manifest-path ragcore/Cargo.toml
ragcore/target/debug/ragcore ingest \
  --corpus-dir "$RAG_CORPUS_DIR" \
  --collection knowledge_rust
ragcore/target/debug/ragcore query 'Pin<&mut Self> が必要な理由は？' \
  --mode hybrid --json
```

**よくある失敗**:

- `answer_error` → `RAG_CLOUD_CHAT_ENABLED=1` 未設定、または API キー未設定
- 次元不一致 → `RAG_VECTOR_SIZE` と `RAG_CLOUD_EMBED_DIMENSION` を実次元に揃える
- 429 → 無料枠のレート制限。時間を置くか、入力チャンクを分割して再実行する

### シナリオ 3: 埋め込みだけクラウド（検索専用・chat は使わない）

**前提**: Rust toolchain、Qdrant、クラウドの API キー。回答生成はせず、検索結果だけを使う
（`query --no-answer` や `evaluate` の指標測定、パイプラインへの組み込み向け）。埋め込み単価だけが
かかるため、chat 込みのシナリオ 2 より安い。

**最小 env**（`RAG_CLOUD_CHAT_ENABLED` を**設定しない**のがポイント）:

```bash
export RAG_CORPUS_DIR=corpus-subset
export QDRANT_URL=http://127.0.0.1:6333
export RAG_VECTOR_SIZE=3072
export RAG_CLOUD_ENABLED=1
export RAG_PRESET=gemini
export RAG_CLOUD_EMBED_MODEL=gemini-embedding-2
export RAG_CLOUD_EMBED_DIMENSION=3072
export OPENCODE_GO_API_KEY="ここに実際のキーを入れる"
export RAG_ALLOW_REMOTE_ENDPOINTS=1
export RAG_ALLOWED_ENDPOINT_HOSTS=generativelanguage.googleapis.com
```

**コマンド例**:

```bash
ragcore/target/release/ragcore ingest --corpus-dir "$RAG_CORPUS_DIR"
ragcore/target/release/ragcore query '対象の質問' --no-answer --format json
ragcore/target/release/ragcore evaluate --qrels qrels.json --output eval.json
```

**よくある失敗**:

- `RAG_CLOUD_EMBED_MODEL must be set explicitly` → `RAG_CLOUD_ENABLED=1` では埋め込みモデルを
  明示する必要がある（プリセットだけでは決まらない）
- `answer_error` が出る → この構成では chat が無効なので、`--no-answer` を付ける
- 次元不一致 → `RAG_VECTOR_SIZE` と `RAG_CLOUD_EMBED_DIMENSION` を実次元に揃える

## 目的

Markdown の知識源を llama-server（既定）または opencodeGO（opt-in）でベクトル化して
Qdrant に保存し、質問に対して関連する文章と回答を返す。Python は使わない。検索モードは
`dense` / `keyword` / `hybrid` / `hybrid-rerank` の 4 種が実装済み。

埋め込みの切り替えは `RAG_CLOUD_ENABLED=1` で行う。既定 `0` では外部送信・課金は
一切発生しない。クラウドを使う場合は `RAG_CLOUD_EMBED_MODEL` と
`OPENCODE_GO_API_KEY` が必須で、埋め込み次元と `RAG_VECTOR_SIZE` が一致しないと
起動前に拒否される。API キー値はログ・エラー・成果物へ出力しない。

`hybrid-rerank` では chat で上位 `RAG_RERANK_MAX_DOCS` 件を再スコアし、
`query --json` の `answer` / `sources` に回答と出典を返す。
chat / 回答生成は既定ではローカル llama.cpp（`LLAMA_CHAT_URL`、既定
`http://127.0.0.1:8090`）、`RAG_CLOUD_CHAT_ENABLED=1` のときだけ opencodeGO を使う。
rerank の chat 失敗時は元順・元スコアへフォールバックし、検索 `errors` に
`stage: rerank` のエラーを記録する。回答生成の失敗は別経路で、検索 `errors` には
混在せず `answer` / `answer_error` に分離して返す（空応答は `answer_error` なし）。
回答中の出典番号 `[n]` が hits 範囲外なら `answer_error` を設定する。

コーパスは既定でリポジトリ配下のみ。外部ディレクトリを投入する場合は
`RAG_ALLOW_EXTERNAL_CORPUS=1` を明示する。`RAG_REPO_ROOT` は信頼境界の基準を
変更するため、信頼できる運用者が明示したときだけ設定する。
`check_eval_results` は走査上限（深さ 8 / 配列 1000）到達時に fail-close する。

接続先は loopback のみ既定許可。リモートを使う場合は
`RAG_ALLOW_REMOTE_ENDPOINTS=1` かつ `RAG_ALLOWED_ENDPOINT_HOSTS` に host または
host:port を指定し、https であることが必須。
ハイブリッド検索の部分失敗は `query --json` の `errors` 配列に
`stage` / `mode` / `type` / `message` で記録される。
クラウド埋め込みは 429 / 500 / 502 / 503 / 504 を最大 3 回リトライする。

## CLI

```bash
B=ragcore/target/debug/ragcore

# 初期化（プリセットから .env を作る。local / gemini / nvidia / opencode-go）
$B init --preset gemini --output .env

# 診断（設定・コーパス・Qdrant・コレクション・埋め込み・qrels）
$B doctor                          # JSON
$B doctor --format text            # 人が読む形式
$B doctor --qrels qrels.json       # qrels とコーパスの突き合わせも行う

# 投入（--recreate は --yes 必須。空コーパスでの recreate は --allow-empty が必要）
$B ingest --corpus-dir DIR --collection NAME [--recreate --yes]

# 検索（既定は hybrid。回答生成は --no-answer で省略できる）
$B query '質問' --mode hybrid --top-k 10 --json
$B query '質問' --format markdown --no-answer
$B query '質問' --format csv --min-score 0.5 --output hits.csv
$B query '質問' --mode dense,hybrid --json      # モード比較

# 評価（--baseline で回帰検出。qrels の雛形は gen-qrels で作れる）
$B gen-qrels --corpus-dir DIR --output qrels.json
$B evaluate --qrels qrels.json --output eval-results.json
$B evaluate --qrels qrels.json --output now.json --baseline eval-results.json
$B compare --left eval-results.json --right now.json   # モード別の差分

# 運用（件数・状態・実行サマリ）
$B stats
$B ingest --summary run.json
```

出力形式は `text` / `json` / `jsonl` / `markdown` / `csv` / `tsv`。詳細は
[docs/reference.md](docs/reference.md) を参照。

stdin JSON の op モード（`{"op":"cosine","a":[1.0],"b":[1.0]}`）も後方互換で残している。

## 主要な環境変数

| 変数 | 既定値 |
| --- | --- |
| `LLAMA_SERVER_URL` | `http://127.0.0.1:8090`（埋め込み専用） |
| `LLAMA_CHAT_URL` | 未設定時は `LLAMA_SERVER_URL` と同値 |
| `QDRANT_URL` | `http://127.0.0.1:6333` |
| `RAG_ALLOW_REMOTE_ENDPOINTS` | `0`（`"1"` のみ有効） |
| `RAG_ALLOWED_ENDPOINT_HOSTS` | 空（カンマ区切り） |
| `RAG_ALLOW_EXTERNAL_CORPUS` | `0`（`"1"` のみ有効） |
| `RAG_REPO_ROOT` | 未設定（ビルド時のリポジトリルート） |
| `EMBED_MODEL` | `qwen2.5:3b` |
| `CHAT_MODEL` | `qwen2.5:3b` |
| `RAG_COLLECTION` | `rag_poc_docs` |
| `RAG_VECTOR_SIZE` | `2048` |
| `CHUNK_SIZE` / `CHUNK_OVERLAP` | `800` / `100` |
| `RAG_TOP_K` | `10` |
| `RAG_RERANK_MAX_DOCS` | `5` |
| `RAG_RERANK_PROMPT_STYLE` | `strict`（`legacy` も可） |
| `RAG_EMBED_PREFIX_QUERY` / `PASSAGE` | 空 |
| `RAG_CLOUD_ENABLED` | `0`（`"1"` のみ有効） |
| `RAG_CLOUD_EMBED_MODEL` | 空（有効時は必須） |
| `RAG_CLOUD_EMBED_DIMENSION` | 未設定（モデル表から解決） |
| `RAG_CLOUD_BASE_URL` | `https://opencode.ai/inference/go/openai/v1` |
| `RAG_CLOUD_CHAT_ENABLED` | `0`（`RAG_CLOUD_ENABLED=1` が必須） |
| `RAG_CLOUD_MODEL` | `deepseek-v4.1-flash` |
| `RAG_ANSWER_TIMEOUT` | `60` |
| `OPENCODE_GO_API_KEY` | 未設定（クラウド時に必須） |

Ruri 系モデルを使う場合は `RAG_VECTOR_SIZE=768` かつ `CHUNK_SIZE<=512` が必須。

## テスト

```bash
cargo fmt --manifest-path ragcore/Cargo.toml -- --check
cargo test --manifest-path ragcore/Cargo.toml
cargo clippy --manifest-path ragcore/Cargo.toml -- -D warnings -D clippy::undocumented_unsafe_blocks
betterleaks git
```

## ドキュメント

- `docs/` 配下は旧 Python 実装の設計・実測資料。現行 CLI の仕様は本 README と
  `ragcore/src/` のコードを正とする。
- `ragcore/src/` — `config` / `llama` / `cloud` / `qdrant` / `search` / `ingest` / `query` / `evaluate`

## ライセンス

[AGPL-3.0-or-later](LICENSE)。ネットワーク経由で提供する場合は AGPL のソース提供義務に注意する。
変更履歴は [CHANGELOG.md](CHANGELOG.md) を参照。
