---
type: Index
title: "rag_poc 承認待ち3件の完了記録インデックス"
description: "ユーザー承認が必要だった rag_poc タスク3件の完了記録と、公開済みリポジトリの継続運用を一覧化"
tags:
  - rag
  - pending
  - approval
generated:
  by: "lead/swarm-coding"
  at: "2026-11-26T21:25:00+09:00"
verified:
  - by: "agent:metadata-cleanup-impl"
    at: "2026-11-29T14:40:06+09:00"
status: "stable"
stale_after: "2026-12-26T00:00:00+09:00"
---

## 目的

`todo.md` の RAG バックログのうち、**ユーザー承認が必要だった**項目を
1 箇所に集約する。3件はすべて完了しており、今後は公開済みリポジトリの
継続運用を記録するインデックスである。承認を求める依頼ではない。

> 2026-11-26 21:25 更新: メタデータ時刻（`generated.at` / `verified.at`）を
> 本文更新時刻へ同期した。ユーザー承認により下記3件はすべて完了。
> 詳細は `todo.md` の完了項目と git 履歴（4 コミット）を参照。
> リポジトリは public 化済み。公開前スキャン（Betterleaks 全履歴 hit zero /
> 画像0件 / 追跡対象・スキャン対象は実識別子なし）は完了している。
> 次アクションは公開後の継続運用（変更時の再スキャンと CI ゲート維持）。

## 完了した3件

| # | 項目 | 必要な承認 | 実施したコマンド / 手順 | 現状 |
| --- | --- | --- | --- | --- |
| 1 | `rag_poc` の git 管理と `.gitignore` 追加 | 版管理方針（成果物をコミットするか、最新コピーのみとするか）の決定 | `git init` → `.gitignore`（`__pycache__/` / `*.pyc` / `ragcore/target/` / `.recreate-audit.json` / `.ingest-checkpoint.json`）→ 成果物の選別 → 初回コミット | 完了。git 管理と `.gitignore` 追加済み（public リポジトリで運用中） |
| 2 | クラウド埋め込みの実計測経路 | API キー（シークレット管理）と外部送信の明示承認 | 旧実装で `cloud_bench.py` / `cloud_ingest.py` を追加し、API キーを `dsh.env` から読み込む専用計測経路を実装。端点オプトインは既定拒否を維持（`RAG_ALLOW_REMOTE_ENDPOINTS=1` + `RAG_ALLOWED_ENDPOINT_HOSTS` + https） | 完了（旧実装の履歴）。これらの Python スクリプトは削除済みで、現行は Rust 実装へ移行 |
| 3 | CI ゲートの追加（#1 に依存） | #1 の git 化方針が前提 | `.github/workflows/ci.yml` に `Seduce0068/workflows` の `rust-gates.yml@v1` と `secret-gates.yml@v1` を追加。`rust-gates` の `extra_gates` は `cargo build --locked`、CLI スモーク、`check_eval_results`（`eval-results-baseline.json` / `eval-results-ruri-subset.json` の2件）を実行 | 完了。現行 CI は Rust ゲートとシークレットゲートの2系統。旧実装の `python3 test_rag.py` は削除済み |

`cloud_bench.py` / `cloud_ingest.py` / `test_rag.py` は 2026-11-28 の Rust 再実装で削除された
旧実装の履歴であり、現行 CI の実行経路ではない。

## 他ドキュメントとの対応

件数や状態が文書ごとに異なるため、本インデックスを完了記録の入口とする。
差分は参照先の更新待ちであり、ここでは事実のみを記録する。

- [pending-root-actions.md](https://github.com/Seduce0068/passkey-gateway/blob/master/docs/pending-root-actions.md) — API キーローテーション残り1件（全体スコープ）。#2 のシークレット管理と間接的に関連。
- [STATUS.md](https://github.com/Seduce0068/passkey-gateway/blob/master/docs/STATUS.md) — 状況ダッシュボード。rag_poc 固有の承認待ちは載らない。
- [FINAL-SUMMARY.md](https://github.com/Seduce0068/passkey-gateway/blob/master/docs/FINAL-SUMMARY.md) — 環境全体の権限拡大保留の記録。
- `todo.md` — RAG セクションの完了項目が正本。本インデックスはその抄録。

## 次アクション（公開済みリポジトリの継続運用）

リポジトリは public のため、変更のたびに以下を順に実行する。Betterleaks は
HEAD だけでなく全コミットを対象にし、画像を含む場合は OCR も併用する。
履歴改変後は `.betterleaksignore` の fingerprint を再生成してから再走査する。

`scripts/ci-smoke.sh` と `scripts/audit.sh` が正規のローカルゲートである。
手動で並べるのではなく、次の順で実行する（重複実行を避け、CI と同じ条件にする）。

```bash
# 1. 秘密情報スキャン（全履歴）
betterleaks git

# 2. ローカルゲート（fmt / build / test / help / init / op 値検証を内包）
bash scripts/ci-smoke.sh

# 3. 依存の既知脆弱性（未導入なら exit 2 で「未実施」を示す）
bash scripts/audit.sh

# 4. ドキュメント lint
npx -y markdownlint-cli2@0.18.1 README.md CONTRIBUTING.md SECURITY.md PENDING.md todo.md ragcore/README.md docs/*.md

# 5. 空白・差分の確認
git diff --check

# 6. push 後の CI 通過確認
gh run watch "$(gh run list --limit 1 --json databaseId --jq '.[0].databaseId')"
```

手動で追加確認するのは、スクリプトに入らない経路（Qdrant 実接続、クラウド実 API）だけにする。
依存更新 PR の受け入れ、失敗時の切り分け、計測の再実行は `CONTRIBUTING.md` を参照する。

`gh run watch` が成功するまでマージしない。CI は `rust-gates.yml@v1` の Rust ゲート
（ローカル 2 相当）と `secret-gates.yml@v1` のシークレットゲートを別ジョブで実行する。
markdownlint は `rust-gates.yml@v1` の `extra_gates` に
`npx -y markdownlint-cli2 README.md CONTRIBUTING.md SECURITY.md PENDING.md ragcore/README.md docs/*.md`
として追加済み。OKF 検証はランナーに `rust-script` とスクリプトが無いため CI から外し、
ローカル検証として残す。ローカルの `markdownlint-cli2` 検証は開発時の早期検出として
引き続き必須とする。

## 完了記録（クラウド cost の実測記録 / 2026-11-27）

2026-11-27 の調査で、Go 上限内の要求では API の `usage.cost` が `0` になる
仕様（[公式 Cost 定義](https://opencode.ai/docs/console/api/inference/#cost)）が
確定した。実消費は `usage.opencode.allowance`（要求単位の貢献ドル）と
`opencode.billing_source` / `opencode.list_cost` で別途報告される。
swarm-coding（完全無制限プロファイル）の R1〜R6 で次の対応を完了した。

1. ✅ `cloud_client._accumulate_usage` / `_normalize_usage` に `opencode.allowance`
   / `billing_source` / `list_cost` を通し、成果物へ記録する実装を追加。
   `billing_source` は既知列挙値のみ「最後の値」として保持し、数値は
   per-request 値として加算する（公式定義に準拠）。
2. ✅ `cost_source` に `go-allowance-zero` を追加。notes の「理由は未確認」を
   公式仕様ベースの記述へ置き換えた。既存の `api` / `api-zero` / `estimated`
   / `None` は後方互換のため維持。
3. ✅ 生 usage のホワイトリストを `usage_raw_sample`（最大 2 件）へ保存。
   実レスポンスの確認材料として残す。テスト 290 件（旧 270 + 新 20）が
   外部サービス接続なしで通過。クラウド実 RUN は未実施のため、
   実レスポンスでの `opencode` フィールドの実在は依然として未確認。
4. ⬜ 実請求との突き合わせは Console の Usage export API
   （`/console/api/v2/usage/export`）を使う。権限あるキーが必要なため
   ユーザー確認後に実施する（未完了）。

## 完了記録（markdownlint の CI ゲート化）

`rust-gates.yml@v1` にはネイティブの doc ゲートが無いため、呼び出し側の
`extra_gates` に markdownlint を追加して対応した
（共有ワークフロー側へは変更を加えていない）。

- markdownlint: `npx -y markdownlint-cli2 README.md CONTRIBUTING.md SECURITY.md PENDING.md ragcore/README.md docs/*.md`
- ローカル pre-commit にも同コマンドの markdownlint-cli2 フックを追加した
  （CI と二重管理にならないよう同一ファイル集合を使用）。
- OKF 検証は CI から外した。GitHub ランナーに `rust-script` と
  `~/.agents/skills/okf/scripts/okf_validate.rs` が無く実行不能なため。
  ローカル検証として残し、共有ワークフロー側にネイティブな doc ゲートが
  追加された時点で CI に組み込む。
- 提供側 `Seduce0068/workflows` への推奨: ネイティブな `doc-gates.yml` /
  `markdown_gates` 入力の追加。現状は呼び出し側 `extra_gates` での暫定対応。

## 実測記録: クラウド実 API の usage 照合（2026-12-01）

認証は API キーではなく OpenCode Console のキーレス認証（device OAuth）を使う。
`opencode-console token` が Bearer トークンを返し、console 接続先
`https://opencode.ai/inference/custom/<conn_id>/chat/completions` をそのまま呼べる。
キー値・トークンは成果物に書かない。

### 実測したこと

1. キーレス認証で推論 API を 1 回呼び、`usage` の形を確認した（`x-opencode-plugin`
   ヘッダ無しでも 200）。
2. Console 側の利用量は Console MCP の `get_usage`（範囲 24h）でキー無しに取得できた。
3. `/console/api/v2/usage/export` は Bearer トークンのみでは 400（認証は通るが
   クエリパラメータ不足）。`/console/api/v2/usage` は 404。

### 判明した usage 形状

`usage` のキーは `prompt_tokens` / `completion_tokens` / `prompt_tokens_details` /
`completion_tokens_details` / `total_tokens` / `opencode`。`cost` と `allowance` は
**存在しない**。`opencode` は `billing_source` / `list_cost` / `tokens` を返す
（実測値は `billing_source="byok"`, `list_cost=0`）。

この結果は「Go 上限内では `usage.cost` が 0」という従来前提を補う。console 接続先の
BYOK 経路では `cost` 自体が省略されるため、欠落を 0 として扱う現行実装が正しい。
`billing_source` の許可値に `byok` が既に含まれていたことも確認した。

実測形状は `cloud.rs` の `measured_console_usage_shape_is_tolerated` で回帰テスト化した。

### 無料埋め込みモデルの実測（2026-12-01）

OpenCode Console のキーレス認証は、Console に登録したプロバイダもまとめて使える。
`opencode-console token` の Bearer トークンで console 接続先
`https://opencode.ai/inference/custom/<conn_id>` の `/embeddings` を呼べる。

実測で成功した無料埋め込みは 2 経路。

- NVIDIA NIM（console 接続 / ネイティブ双方）: `nvidia/nemotron-3.5-embed-1b`（2048 次元）、
  `nvidia/nemotron-3.5-embed-8b`（4096 次元）。`input_type` 必須。
- Gemini API（OpenAI 互換 `v1beta/openai`）: `gemini-embedding-2` と `gemini-embedding-001`。
  既定は 3072 次元で、`dimensions` 指定により 768 次元でも動作した。`input_type` 不要。
  `text-embedding-004` は 404（提供終了）。Gemini は応答の先頭だけ `index` を省略する。
  無料枠は 429 に当たることがあり、待機後の再実行で成功した（実測）。

いずれも `RAG_CLOUD_EMBED_DIMENSION` と `RAG_VECTOR_SIZE` を実次元に揃える必要がある。
end-to-end 実測は両経路とも 5 ファイル 66 チャンクの投入と `hybrid-rerank` 検索まで成功した。

### 実測で見つけた不具合の修正

1. 空入力: クラウド埋め込み API は空入力を 400（`input[i] must not be blank or empty`）で
   拒否する。旧 Python 契約で見出しのみのセクションは空チャンクを保持するため、
   クラウド経路だけ空チャンクを投入対象から外す `drop_blank_points` を追加した
   （ローカル経路は不変）。
2. 部分 index: Gemini は embeddings 応答の先頭だけ `index` を省略する。省略位置は
   配列順で補い、補完後に重複する場合は曖昧として拒否するよう `parse_embeddings` を
   変更した。NVIDIA など index を返す実装は従来どおり順序を尊重する。

### 残る制約

- NVIDIA NIM の埋め込みは内容安全性フィルタがある。2026-12-01 には
  `corpus-subset/dsh-token-rd-fix-2026-11-25.md` が 422
  `input rejected by content safety screening` で拒否されたが、2026-12-02 の再実行では
  同じファイルが 10 チャンクとも通過した（フィルタは内容・分割に依存し再現性が無い）。
  422 は `embed_failure_message` で分類し、対処（該当チャンクの除外か別モデル）を案内する。
- `console-google/gemini-2.5-flash-lite` と `console-nvidia/` の 2 モデルの
  課金上の無料性は依然として未検証（モデルレジストリに明記済み）。

## 完了記録

1. 3件はいずれも完了（`todo.md` の完了項目と git 履歴を参照）。
2. 破壊的操作（git 履歴改変 / force push）は今後も事前確認が必要。
3. 次アクションは公開済みリポジトリの継続運用。変更時に Betterleaks 全履歴
   スキャンと CI ゲート（Rust gates + secret gates）の通過を確認する。
   ローカル検証用の eval-results-cloud-answer.json は追跡対象外のため、
   公開スキャンの対象外とする（生成 answer にローカル識別子が残り得る）。
   具体コマンドは「次アクション（公開済みリポジトリの継続運用）」を参照。
4. 進捗は `todo.md` と本インデックスの「現状」列を合わせて更新する。

## CI: rust-cache がリポジトリ直下で cargo metadata を呼ぶ

`Seduce0068/workflows` の `rust-gates.yml@v1` は `Swatinem/rust-cache` を入力なしで
呼ぶため、リポジトリ直下で `cargo metadata` を実行する。本リポジトリの Cargo.toml は
`ragcore/` 配下にあり、rust のバージョン更新でキャッシュキーが変わると
`could not find Cargo.toml` で失敗する（2026-12-02 に rustc 1.100.1 で発生）。

回避としてリポジトリ直下に空の workspace（`members = []`, `exclude = ["ragcore"]`）を置いた。
`ragcore` は独立パッケージのままなので `ragcore/Cargo.lock` と cargo-audit の対象は変わらない。
代償としてビルド成果物のキャッシュは効かず、依存クレートの取得キャッシュのみが効く。

## テスト外の panic 候補（2026-12-02 点検）

`unsafe` は無いが `expect` は残っている。いずれも直前の検査か不変条件で保証済み。

- `qdrant.rs` / `llama.rs` の `Client::builder().build().expect(...)` は
  TLS バックエンド初期化失敗時のみ panic し得る。設定ミスでは到達しない。
- `cloud.rs` の 4 バイト変換、`evaluate.rs` の `repeat`、`llama.rs` の `index` は
  直前で長さ・範囲を検査済み。
- `main.rs` の `unreachable!` 2 箇所は `Err` を返す形へ変更した（配線退行時に
  panic させない）。

## CI 構成（2026-12-02 時点）

呼び出し側 `.github/workflows/ci.yml` は `Seduce0068/workflows` の
`rust-gates.yml@v1`（`audit: true`）と `secret-gates.yml@v1` に委譲し、
`extra_gates` で次を実行する。

- `bash scripts/ci-smoke.sh`（fmt / build / cargo test / 全 --help / init / op 値検証）
- `npx -y markdownlint-cli2@0.18.1`（README・CONTRIBUTING・SECURITY・PENDING・todo・docs）

ローカルでは `bash scripts/ci-smoke.sh` と `bash scripts/audit.sh` を回す。

## 計測記録: キーワード検索（2026-12-02）

`query --mode keyword` は Qdrant の全 point を scroll してから本文を小文字化して照合する。
改善要否を判断するため、release ビルドで実測した（コレクション `rag_poc_docs`、81 points）。

| 条件 | 10 回の実測 |
| --- | --- |
| `query "セキュリティ" --mode keyword --no-answer` | 0.00〜0.02 秒（中央値 0.01 秒） |

**判断**: 現状の規模では全件走査がボトルネックになっていない。改善（Qdrant の全文検索や
正規化済みフィールドの利用）は、ポイント数が数千を超えて遅延が観測されてから着手する。
dense / hybrid は llama-server かクラウド埋め込みが必要なため、この環境では未測定。

## 評価スナップショットの位置づけ（2026-12-03 時点）

リポジトリ直下の `eval-results-*.json` は、どの評価が「正」かを明示するため次のように扱う。

| 区分 | ファイル | 用途 |
| --- | --- | --- |
| 正（CI が参照） | `eval-results-baseline.json`、`eval-results-ruri-subset.json` | `check_eval_results` の対象。更新時は理由をコミットメッセージに書く |
| 比較用 | `eval-results-other-domain.json`、`eval-results-alt.json` | ドメイン違い・設定違いの比較 |
| 記録（cloud/ruri 系） | `eval-results-cloud-*.json`、`eval-results-ruri-full.json` | 過去の計測記録。再生成は `evaluate` で行う |

新しいスナップショットを増やすときは、(1) 命名を `eval-results-<目的>.json` に揃える、(2) 何を測ったかをコミットメッセージに書く、(3) CI の正は増やさない、を守る。

## MSRV の実測（2026-12-03）

`rust-version` は以前 `1.85` と宣言していたが、実際には依存（`icu_*` は 1.88、`ctutils` は 1.87）が
それ以上を要求しており、**1.85 ではビルドできなかった**。`rust-toolchain.toml` を追加して検証した結果、
1.88 で `cargo build` / `cargo test` / `cargo clippy -D warnings` が通ることを確認したため、
`rust-version` と `rust-toolchain.toml` を 1.88 に揃えた。CI の `msrv` ジョブで継続検証する。

## 実コーパスでの検証（2026-12-03）

`~/knowledge`（186 ファイル / md 11 件）と `~/references`（246,911 ファイル / md 21,070 件 / 8.4 GB）で
`ingest --dry-run` を実行した記録。

| 対象 | 結果 |
| --- | --- |
| `~/knowledge` | 11 ファイル → 88 チャンク。実 Qdrant（スタブ埋め込み）へ投入し、2 回目は `embed=0 skipped=88` で差分が効くことを確認 |
| `~/references` | 上限を `RAG_SCAN_MAX_FILES=30000` / `RAG_SCAN_MAX_DEPTH=32` に上げて **25,308 ファイル → 432,139 チャンク**。読めない 21 件は `--skip-unreadable` でスキップ |

この検証で見つけて直したもの:

- `--dry-run` が新規コレクションで 404 になっていた（初回投入前の確認ができない）
- 1 件の非 UTF-8 ファイルで全体が失敗し、どのファイルか分からなかった（パス表示 + `--skip-unreadable`）
- `run_with_options` 経由だと checkpoint が常に無効になっていた（差分投入が効かない）

深さ 16 では `~/references` 内の `tools/playwright/...`（17 階層）に届かないため、`RAG_SCAN_MAX_DEPTH` が必要。

### チャンク数の内訳（同じ検証）

25,308 ファイルで 432,139 チャンク（約 17.1/ファイル）という結果について、実データを測った。

| 指標 | 実測（`knowledge_probe` の 88 チャンク） |
| --- | --- |
| チャンク長 | 最小 0 / 中央値 316 / 最大 817 文字 |

`chunk_size=800` に対して最大 817 文字（見出し行の前置き分）なので、**設定どおりに分割されている**。
チャンク数が多いのは 1 ファイルあたりの本文が長いためで、分割方針の不具合ではない。
コストを下げたい場合は `CHUNK_SIZE` を上げる（例: 1200）か、`RAG_SCAN_EXCLUDE` / 対象ディレクトリの絞り込みで
ファイル数を減らすのが先。`--dry-run` は `embed_batches` と概算時間（300ms/バッチ仮定）を表示する。

### 中断再開の検証

`~/knowledge`（88 チャンク）で実際に中断状態を作って確認した。

1. ingest 完了 → checkpoint に 88 キー
2. checkpoint を削除し、40 キーだけをジャーナルへ残す（中断を模擬）
3. 再実行 → `[ingest] journal: 40 chunks from a previous run` / `embed=48 skipped=40`
4. 完了後、ジャーナルは削除され checkpoint 88 キーに畳み込まれる

432,139 チャンクのコーパスでは 27,009 バッチ（概算 2.3 時間）かかるため、この再開機構が効く。

## `--recreate` の実地検証（2026-12-03）

壊して困る経路なので、実 Qdrant で 4 パターンを通した。

| 手順 | 結果 |
| --- | --- |
| `~/knowledge`（88 チャンク）を投入 → `--recreate --yes` | 88 points のまま、**staging は残らない** |
| 読めないファイルを含むコーパスで `--recreate --yes` | 走査段階で失敗し、**元コレクションは 88 points のまま無傷**（staging も未作成） |
| 1 チャンクの小さいコーパスで `--recreate --yes` | 88 → **1 point に置き換わる**（古い point が prune される） |
| `~/knowledge` で再度 `--recreate --yes` | 1 → 88 points に戻る |

この過程で完了メッセージが 2 回出る不具合（`promote_staging` とその呼び出し側の両方）を見つけて修正した。
`scripts/e2e-local.sh` に recreate ステップを追加し、CI で毎回確認する。

### クラッシュからの再開（実プロセスで検証）

`~/references/browsers`（201,228 チャンク）の ingest を実行中に `kill -9` し、再開を確認した。

1. 30 秒時点で強制終了 → `embedded+upserted 24000/201228`、ジャーナルに 24,000 行
2. 再実行 → `removed stale lock`（PID 不在を検出）→ `journal: 23136 chunks from a previous run` →
   `embed=177228 skipped=24000`

この検証で見つけて直したもの:

- **stale ロックが実際には削除されていなかった**（「removing」と表示するだけで `remove_file` が無く、
  1 時間経過後もブロックされ続けた）。PID 生存確認 + 実削除に修正
- **埋め込みと upsert が分離していた**ため、埋め込み中の中断で全結果が失われていた。
  16 チャンクごとに embed → upsert → ジャーナル追記へ変更（メモリ使用も削減）

### `--recreate` のストリーム化（2026-12-03）

以前は「全件埋め込み → staging へ投入」だったため、数十万チャンク×2048 次元で数 GB をメモリに保持していた。
埋め込みながら staging へ入れる方式に変え、昇格時の検証は「staging から読み戻したベクトルの次元・有限性・件数」
だけを見るようにした（メモリ上のベクトルとの突き合わせは廃止）。

実測: `~/knowledge`（88 チャンク）で recreate → 88 points、1 チャンクのコーパスで recreate → 1 point、
再度 `~/knowledge` で recreate → 88 points。staging 残骸なし。

### ジャーナル/ロックの敵対的レビュー結果（2026-12-03）

指摘のうち 2 件を実測で再現して修正した。

| 指摘 | 検証 | 対応 |
| --- | --- | --- |
| 古いスキーマの checkpoint + journal で差分スキップされる | 再現（schema=1 の checkpoint + 40 行 journal → `embed=48 skipped=40`） | ジャーナル先頭に payload スキーマを記録し、不一致は無視。現行スキーマなら従来どおり再開に使う |
| `--recreate` 後にジャーナルが残る | 再現（ジャーナルが残存） | 昇格成功時に削除。チェックポイント無効時も掃除 |

ロックは PID に加えてプロセス開始時刻（`/proc/<pid>/stat` の 22 番目）とホスト名を記録するようにした。
PID 再利用時に「生存」と誤判定しないこと、別ホストのロックは `/proc` で判断せず経過時間に委ねることを確認。

採否:

- 採用: 上記 2 件 + ロック強化 + 追記時 flush と形式検証
- 却下: 「recreate は保存ベクトルの内容検証を失った」— `attach_vectors`（payload とベクトルを ID で突き合わせる処理）を
  廃止し staging の point をそのまま昇格するため、ID とベクトルの取り違え自体が起こらない構造になった。
  残るのは Qdrant 側の保存異常だが、それは scroll の件数・次元・有限性で検出可能な範囲に留まる

### docs と実装の不一致（ドキュメント検証の指摘）

3 件とも実測で再現し、ドキュメント側を実装に合わせて修正した。

- `query --format json` のトップレベル一覧が古く、`meta` / `citations` / `degraded` が欠けていた
  （実測キー: 12 個）
- degraded 節の `errors` フィールド一覧に `error_code` が無かった
- text 形式の degraded 文言が実装と違っていた（`(see errors in --format json)` が抜けていた）

再発防止として `scripts/e2e-local.sh` にキー一致検証を追加し、CI で毎回比較する。

## 性能測定（2026-12-03）

`bash scripts/bench-scale.sh <corpus>` で再現できる（release ビルド・`--dry-run`・`/usr/bin/time -v`）。

| コーパス | ファイル | チャンク | 所要時間 | 最大 RSS |
| --- | --- | --- | --- | --- |
| `~/knowledge` | 11 | 88 | 0.00 秒 | 7.0 MB |
| 合成 500 ファイル | 500 | 1,000 | 0.01 秒 | 8.7 MB |
| `~/references`（上限引き上げ） | 25,308 | 432,139 | **10.2 秒** | **1.07 GB** |

読み取れること:

- 走査とチャンク化は 25,000 ファイルでも 10 秒程度で、ボトルネックは埋め込み（概算 2.3 時間）
- メモリは 432,139 チャンクで約 1.07 GB（1 チャンクあたり約 2.6 KB）。
  チャンクを全件メモリに持つ設計のため、100 万チャンク規模では 2.5 GB 程度を見込む必要がある。
  さらに削るなら「チャンク生成をストリーム化してバッチ単位で投入する」変更が要るが、
  差分判定（checkpoint）と stale 判定（現在の id 集合）が全件を前提にしているため、
  設計変更として扱う

### チャンク生成のストリーム化（2026-12-03）

`ingest` はこれまで全チャンクをメモリに保持してから埋め込みへ進んでいた（432,139 チャンクで最大 RSS 1.07 GB）。
2 パス構成に変更した。

1. **pass 1**: 件数・point id・チェックポイントキーだけを集める（本文はその場で捨てる）
2. **pass 2**: ファイルを読み直し、16 チャンクずつ「埋め込み → 投入 → ジャーナル追記」してバッチを捨てる

`--recreate` も staging へ同様にストリーム投入する。

| 指標 | 変更前 | 変更後 |
| --- | --- | --- |
| dry-run 時間（`~/references` 25,308 ファイル） | 10.2 秒 | **3.4 秒** |
| dry-run 最大 RSS | 1.07 GB | **90 MB** |
| 通常 ingest のメモリ | 全チャンク保持 | id + キー + 16 チャンク分のみ |

検証は実 Qdrant で通した:

- `~/knowledge`: 88 チャンク投入 → 2 回目 `embed=0 skipped=88` → recreate 88
- 合成 500 ファイル: 1,000 points 投入 → 1 ファイル削除で `pruned 2 stale points` → 998
- `~/references/browsers`（201,228 チャンク）: 25 秒時点で `kill -9` → ジャーナル 15,889 行 →
  再開で `journal: 15049 chunks` / `embed=186179 skipped=15049`
- `scripts/e2e-local.sh`（ingest → query → evaluate → recreate → compare）成功

副作用として、投入件数が期待値と一致しない場合（実行中にコーパスが変わった等）は
`ingest inserted N chunks but expected M` で失敗するようにした（黙って欠けた状態を作らない）。

### リファクタの差分検証（新旧バイナリ比較）

2 パス化の前後で挙動が変わっていないことを、変更前のバイナリ（`/tmp/oldragcore`）と突き合わせて確認した。

| 検証 | 結果 |
| --- | --- |
| 3 / 17 / 64 ファイルのコーパスを投入 | チャンク数・point 数が一致（6 / 51 / 320） |
| point の id + payload ハッシュ（64 ファイル） | **完全一致**（`29f8a302…`） |
| 3 ファイル削除後の再投入 | 両者 `embed=0 skipped=305` / `pruned 15 stale points` |
| `--recreate` | 両者 51 points |
| 見出しなし・空セクションのエッジコーパス | 両者 chunks=3 |

この差分検証で **dry-run の `skipped` が常に 0 になる退行**を発見した（キー収集を dry-run で省いたため）。
チェックポイントが有効なら dry-run でもキーを集めるよう修正し、回帰テストを追加した。

### 差分検証ハーネス（`scripts/diff-behavior.sh`）

前ラウンドの手作業の差分検証を再利用可能なスクリプトにした。2 つのバイナリに同じ CLI を実行させ、
`config` / `doctor` / `stats` / `query`（json・jsonl・markdown・csv）/ `evaluate` の出力を比較する。
時刻・レイテンシは正規化し、`RAG_REPO_ROOT` / `RAG_CHECKPOINT_PATH` / `RAG_CORPUS_DIR` は隔離する。

初回実行で `doctor` に差分が出たが、原因は**リポジトリルートが実行ファイルの位置から解決される**こと
（`/tmp/oldragcore` 配下のバイナリは `./corpus-subset` を見つけられない）。`RAG_REPO_ROOT` を明示すると
全項目一致した。ハーネスのコメントに理由を残した。

### 増分投入の誤検知と、スクリプト群の堅牢化（サイクル 14）

敵対的レビューの指摘を実測で確かめ、2 件を修正した。

### 1. 同一本文のチャンクがあると 2 回目以降の ingest が必ず失敗する

```console
# 1 ファイルに同じ本文の節を 2 つ置いたコーパス
$ ragcore ingest --corpus-dir /tmp/dupcorpus   # 1 回目: 2 points
$ ragcore ingest --corpus-dir /tmp/dupcorpus   # 2 回目
{"error":"ingest inserted 0 chunks but expected 1; the corpus changed during the run (re-run to converge)"}
```

スキップ数を「チェックポイントキーのユニーク数」で数えていたのが原因。同じ本文のチャンクはキーが 1 つに
潰れるため `to_embed=1` になる一方、実際には 2 チャンクともスキップされ `done=0` になり誤検知していた。
チャンク単位で数えるよう修正し、`embed=0 skipped=2` で正常終了することを確認。

### 2. スクリプトの失敗診断

- `scripts/audit.sh`: `cargo` 自体が無い場合も「cargo-audit 未導入」と案内していた → 先に `command -v cargo`
- `scripts/e2e-local.sh`: スタブ埋め込みサーバを固定 `sleep 2` で待っていた → 実際に応答するまでポーリングし、
  起動失敗時はポート番号とログ先頭を出す（ポート衝突を再現して確認）
- `scripts/e2e-local.sh`: Qdrant 到達不可メッセージが既定値のとき空になっていた → 実際に検査した URL を表示
- `scripts/bench-scale.sh`: `/usr/bin/time` が無い環境で不親切に失敗 → 導入方法を案内
- `scripts/diff-behavior.sh`: バイナリの存在確認を追加し、JSON はキー順を無視して構造比較するようにした

採用しなかった指摘:

- 「prune 失敗時は checkpoint 未更新のままジャーナルが前進する」— 再開時に再埋め込みを避けつつ prune を
  やり直す設計どおりの挙動で、stale point は次回 prune で消える。挙動は reference に記載済み
- 「ジャーナル削除失敗を無視している」— checkpoint が正であれば論理的に無害（重複キーは集合で吸収）

### フィルタ意味論の独立検証（`scripts/verify-filters.py`）

`query` のフィルタと並べ替えが正しいことを、Qdrant を直接読む Python 実装と突き合わせた。
keyword 検索を「大文字小文字を無視した部分一致」として独立に再現し、件数と並び順を比較する。

| 検証 | `knowledge_probe` | `e2e_stub_check` |
| --- | --- | --- |
| フィルタ無し | 12 = 12 | 2 = 2 |
| `--source-prefix rag/corpus` | 4 = 4 | 0 = 0 |
| `--source-exclude skills` | 9 = 9 | 2 = 2 |
| `--heading-contains Overview` | 4 = 4 | 0 = 0 |
| `--sort modified asc` / `desc` | 一致 | 一致 |
| `--sort score desc`（単調非増加） | 一致 | 一致 |

境界の確認: `--modified-after` / `--modified-before` はともに**当日を含む**（`2026-11-27` 指定で
`2026-11-27T15:57:58Z` のヒットが残ることを実測）。

### 評価指標の独立検証（`scripts/verify-metrics.py`）

recall / nDCG@10 を、Qdrant と `query` を使った Python 実装で再計算して突き合わせた。

| qrels | recall (simple) | recall (heldout) | nDCG@10 |
| --- | --- | --- | --- |
| 正解 1 件が当たる | 1.0 = 1.0 | 1.0 = 1.0 | 1.0 = 1.0 |
| 2 クエリ・片方外れ | 0.5 = 0.5 | — | — |
| 順位差あり（2 正解） | — | 1.0 = 1.0 | 0.421773 = 0.421773 |
| 同（別 qrels） | — | 1.0 = 1.0 | 0.3614015 = 0.3614015 |
| 全く当たらない | 0.0 = 0.0 | 0.0 = 0.0 | 0.0 = 0.0 |

最初は simple と heldout を混ぜて平均していたため不一致になったが、これは**スクリプト側の誤り**で、
`evaluate` は両者を別々に集計する（`recall_rates` / `heldout_recall_rates` / `heldout_ndcg_rates`）。
実装ではなく検証側を直して一致を確認した。

副産物: heldout の `id` が重複していると `heldout_queries[1].id is duplicated` で明確に拒否されることを確認。

### 検索パイプラインのレビューで見つけた 2 件

### 1. rerank 失敗時に元スコアが 0 になる（ドキュメント違反）

```console
# LLM が rerank 形式の JSON を返さない場合
score=0.0  base=0.0  final=0.0  reranked_by_llm=false   # 修正前
score=0.0164 base=0.0164 final=0.0164                   # 修正後
```

docs/reference.md は「rerank 失敗時は元順・元スコアを保つ」と書いているのに、`apply_default_layers` が
`final_score=0.0` を入れていた。`base_score` を clamp01 して `score`/`final_score` に入れるよう修正。
並び順は元から保たれていたので、スコアだけが壊れていた。

### 2. フィルタが top-k 適用後だったため結果が目減りする

```console
$ ragcore query "Rustonomicon" --mode keyword --top-k 3 --source-prefix rag/corpus
hits: 0        # 修正前（該当は 4 件あるのに、上位 3 件に無いので 0）
hits: 3        # 修正後
```

フィルタ指定時は候補を `top_k × 8`（上限 500）取得し、フィルタ・並べ替え後に `--top-k` へ絞るようにした。
フィルタ無しの挙動は変えていない（上位 3 件は従来どおり）。

採用しなかった指摘:

- 「keyword の truncation が全ヒットに伝播する」— hit 単位の `truncated` は「その検索で打ち切りが起きた」
  という意味で、現仕様どおり。reference に意味を明記済み
- 「dedupe で件数が減る」— 同一 source+text の重複を除くのは意図した挙動。件数より重複排除を優先する

### クラウド経路の静的レビュー結果

実地検証できない（API キーが無い）ため静的レビューと分類器のユニットテストで確認した。

| 指摘 | 検証 | 対応 |
| --- | --- | --- |
| `HTTP 401/429/5xx` の分類が Unknown になる | 分類器に `classify_error_message("cloud embeddings HTTP 429")` を渡すと Unknown だった | ステータスを先に見て 401/403 → `auth`、408/429/5xx → `connection`（再試行可）に分類。テスト追加 |
| 接続失敗 `could not connect` が Unknown | 文言一致の対象外だった | メッセージを `connection error: could not connect` に寄せ、実測で `error_code: connection, retryable: true` を確認 |
| `RAG_CLOUD_CHAT_ENABLED=1` で `RAG_CLOUD_MODEL` が空でも通る | 設定検証に欠けていた | 空文字を `RAG_CLOUD_MODEL must be set when RAG_CLOUD_CHAT_ENABLED=1` で拒否（doctor で実測） |

採用しなかった指摘:

- 「埋め込み入力のバッチ分割が無い」— 呼び出し側（ingest）が 16 件ずつ `embed_points` に渡しており、
  1 リクエストの入力は最大 16 件。`embed_inner` は単一責任で、余分な分割は持たない
- 「Retry-After とタイムアウトで総待機が長い」— 再試行は最大 4 試行・Retry-After 上限 60 秒で有界。
  対話用途では `RAG_CLOUD_TIMEOUT_SECS` で調整できる。reference に分類表と合わせて明記した

### gen-qrels → evaluate の通し検証で見つけた 3 件

新規ユーザーの主要経路（qrels を作って評価する）を実データで通した。

| 問題 | 症状 | 対応 |
| --- | --- | --- |
| `gen-qrels` に `--allow-external-corpus` が無い | `ingest` では指定できるのに `gen-qrels` だけ環境変数必須で失敗 | フラグを追加（他サブコマンドと揃える） |
| `--auto-fill` が simple_queries を埋めない | 生成直後の qrels で `evaluate` が必ず `placeholder` エラー | simple も下書きする（`expected` はファイル名＝source の部分一致） |
| 生成された heldout の `id` が重複 | 同名ファイルがあると `heldout_queries[6].id is duplicated` で拒否 | `id` を相対パス由来（`a/one.md` → `a-one`）にし、衝突時は連番を付与 |

修正後は `gen-qrels --auto-fill` → `evaluate` がそのまま通り、`keyword: recall 1.000, nDCG@10 0.769` を確認。

### README クイックスタートの通し実行

README の手順を記載どおりに実行し、最後まで通ることを確認した（`init --preset local` →
`source .env` → `doctor` → `ingest --dry-run` → `ingest` → `query` → `gen-qrels --auto-fill` → `evaluate`）。

最終結果:

```console
$ ragcore gen-qrels --corpus-dir /tmp/qs/corpus-subset --output qrels2.json --auto-fill
$ ragcore evaluate --qrels qrels2.json --output eval2.json --mode keyword
keyword: recall 1.000, nDCG@10 1.000
```

途中で踏んだ罠と対応:

| 事象 | 原因 | 対応 |
| --- | --- | --- |
| `--corpus-dir corpus-subset` が別コーパス（リポジトリ側）を指した | `--corpus-dir` はリポジトリルート基準、`--qrels` は実行ディレクトリ基準で**基準が違う** | 食い違う場合に `[warn] --corpus-dir is resolved from the repository root: ...` を出すようにし、README にも注意書きを追加 |
| `evaluate` が recall 0.000 | 上記の取り違えで、投入したコレクションと qrels が別コーパスだった | 絶対パス指定で解消（1.000） |
| 古いバイナリで検証してしまった | `cargo build --release` 前の実行ファイルを使った | 検証前にリリースビルドを作り直す（手順に明記） |

### クリーンクローン検証とリリース準備（`scripts/release-check.sh`）

リポジトリを一時ディレクトリへ clone し、そこで build / test / clippy / fmt / ci-smoke を通した。

```console
$ bash scripts/release-check.sh
[ok] working tree is clean
[ok] CHANGELOG has an entry for 0.2.0
[ok] MSRV matches rust-toolchain.toml (1.88)
[ok] clean clone: build
[ok] clean clone: test
[ok] clean clone: clippy
[ok] clean clone: fmt
[ok] clean clone: ci-smoke
release-check: ok
```

**追跡漏れは無し**（ローカルにしか無いファイルに依存していない）。クリーンクローンのテストは
lib 251 / bin 36 / CLI 37 で、作業ツリーと同数。

この確認を経て `0.1.0` → `0.2.0` に上げ、CHANGELOG の `Unreleased` を `[0.2.0] - 2026-12-03` として確定した
（`meta.version` も `0.2.0` になることを実測）。

### rustdoc の検証と公開 API の文書化

`cargo doc` を `-D warnings` で通し、公開 API の未文書化（`missing_docs`）を 93 件 → 0 件にした。

- `#![deny(missing_docs)]` を `lib.rs` に追加（今後は未文書化の公開項目でビルドが落ちる）
- `scripts/ci-smoke.sh` に `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` を追加（CI でも実行）

あわせてドキュメントのリンク切れを 1 件修正（`docs/reference.md` の `../explanation.md` は存在せず、
正しくは同ディレクトリの `explanation.md`）。`docs/index.md` に未掲載だった
`design-generalization.md` を追加した。

### stdin JSON op モードの検証

11 種類の op をすべて実行し、応答を確認した（`chunk` / `cosine` / `cosine_batch` / `distribution` /
`recall` / `ndcg` / `latency` / `fingerprint` / `point_id` / `rrf_fuse` / `check_eval_results`）。

見つけて直したもの:

| 問題 | 症状 | 対応 |
| --- | --- | --- |
| `fingerprint` op が不正な要素を黙って空文字にしていた | `{"paths":["a.md"]}` や `[["a.md","hi"]]` が `("","")` として扱われ、**内容に関係なく同じハッシュ**を返していた | 要素は `{"path": ..., "content": ...}` を必須にし、形が違えばエラー。本文の違いがハッシュに反映されることをテストで固定 |
| `op` 欠落時のメッセージが `unknown op:`（op 名が空） | 原因が分からない | `missing "op" field; see docs/reference.md for the available ops` |

再発防止として `scripts/ci-smoke.sh` に **全 11 op のスモーク**を追加（`ci-smoke: op mode ok`）。
reference の op 表も `fingerprint` の正しい入力を記載するよう修正した。

### 回帰ゲート（compare）の実成果物検証

`compare` の指標差分・ヒット差分を、実際の成果物で確認した。

| 操作 | 結果 |
| --- | --- |
| 同一の評価成果物 | 全モード `+0.000`、exit 0 |
| 1 クエリの recall を落とした成果物 | `keyword: recall -0.167 (0.667 -> 0.500)` |
| 同上 + `--max-recall-drop 0.1` | `regression detected: worst recall -0.167 (limit -0.100)` / **exit 1** |
| 同上 + `--max-recall-drop 0.2` | exit 0（許容内） |
| `--max-ndcg-drop 0.01` | nDCG の劣化 +0.000 でも recall 側で exit 1 |
| 評価成果物と query 成果物を混ぜる | `--left has no hits array; not a query artifact` |
| query 成果物どうし（差分なし） | 修正前は**無出力**、修正後は `no hit differences (10 hits compared)` |

無出力は自動化で「実行できたのか／差分が無いのか」を区別できないため、明示行を足した
（CSV は `# no hit differences` 行）。回帰テスト `compare_reports_no_hit_differences_explicitly` を追加。

### 一括検索（`--questions-file`）の検証

| 症状 | 原因 | 対応 |
| --- | --- | --- |
| `--format` を**付けない**と `--questions-file always writes JSONL; do not pass --format/--json` で失敗し、`--format jsonl` を付けると通る | 形式ガードが「実効形式が jsonl でなければエラー」になっていた（既定は `text` なので常にエラー） | 「`--json` か `--format` を明示したときだけエラー」に修正。未指定なら JSONL を出す |
| 既存テスト `questions_file_requires_jsonl` が plain text を拒否する前提だった | テストが**出力形式の制約を入力形式の制約と取り違えていた**（ガードのバグで偶然通っていた） | `questions_file_output_is_jsonl_only`（`--format json` / `--json` はエラー）と `questions_file_runs_without_format_flag`（未指定で動く）に分割 |

実測（プレーンな 1 行 1 質問ファイル）:

```console
$ printf 'Rustonomicon\ntokio\n' > q.txt
$ ragcore query --questions-file q.txt --mode keyword --no-answer
# 14 行の JSONL。question フィールドで内訳が分かる
{'Rustonomicon': 10, 'tokio': 4}
```

### `--input` のフィルタ無視とマルチバイト日付（サイクル 37）

| 症状 | 原因 | 対応 |
| --- | --- | --- |
| `query --input saved.json --source-prefix docs/` が**フィルタを黙って無視**し、全ヒットを返す | `--input` 経路は `--sort` だけを適用し、`HitFilters` と `--top-k` を通していなかった | 保存済み hits にもフィルタと top-k を適用（並べ替えは従来どおり） |
| `modified` がマルチバイトだと `&modified[..10]` で panic しうる | バイト位置でスライスしていた | 先頭 10 **文字**を取る方式に変更 |

実測（`--input` + フィルタ）:

```console
$ ragcore query --input /tmp/inp.json --source-prefix docs/ --no-answer --format jsonl
['docs/a.md', 'docs/c.md']      # 修正後は docs/ 配下だけ
$ ragcore query --input /tmp/inp.json --top-k 2 --no-answer --format jsonl | wc -l
2
```

マルチバイトの `modified`（`"日本語の日付"`）でも panic せず、`--modified-before` で 0 件、
`--modified-after` で 2 件と、文字列比較として妥当に振る舞うことを確認。

### 出力経路のエラー診断（サイクル 38）

`--output` / `--csv` の失敗時メッセージを全経路で点検した。

| 経路 | 修正前 | 修正後 |
| --- | --- | --- |
| `stats` / `config` | `failed to write <path>`（理由なし） | `failed to write <path>: No such file or directory (os error 2)` |
| `gen-qrels` / `query --output` / `evaluate --csv` | 同上 | OS の理由を添える |
| `evaluate --output` | `temp output create failed`（パスも理由もなし） | `output directory does not exist: <dir>`（検索前に検査）／書き込み失敗時はパスと OS 理由 |
| `compare --output` | 既にパス + 理由あり | 変更なし |

`evaluate` は**検索を全部実行した後に**書き込み不能と分かる作りだったので、入口（`run` /
`run_with_search`）で出力先を検査するようにした。無駄な計算を避け、CI のように Qdrant が無い
環境でも同じエラーで止まる。

### ファイル出力の原子性を統一（サイクル 39）

これまで `evaluate` だけが一時ファイル → rename で書いており、他の経路は `fs::write`（途中で落ちると
半端なファイルが残る）だった。`ragcore::fsutil::write_file_atomic` に一本化し、全経路が同じ実装を使う。

- `fsutil::write_file_atomic`（lib）: 親ディレクトリ検査 → 一時ファイル → flush → **fsync** → rename
- `render::emit` / `doctor::run_stats` / `gen-qrels` / `query --output` / `evaluate`（JSON・CSV）が利用
- 一時ファイル名は `.<name>.<pid>.<counter>.tmp`（並列呼び出しでも衝突しない）
- 失敗時はパスと OS の理由を添える（`failed to replace … : Permission denied (os error 13)`）

実測: `stats` / `config` / `query` / `gen-qrels` / `compare` / `evaluate`（JSON + CSV）のすべてで
書き込み成功を確認し、`/tmp` に一時ファイルが残らないことを確認。

### 異常系の一斉テストと config 表示の不足（サイクル 40）

15 種類の不正な環境変数を `config` に与え、**panic（exit 101）が起きない**ことを確認した。
すべて exit 1 で、`RAG_VECTOR_SIZE=abc` → `must be a non-negative integer`、
`CHUNK_SIZE=0` → `must be positive`、`RAG_TOP_K=999999` → `must be at most 1000` のように理由が返る。
`RAG_RERANK_MAX_DOCS=0` は「再ランクなし」を表す旧 Python 互換として意図的に許可（reference に明記済み）。

一方 `config --format json/text` が**効いている設定の一部を出していなかった**（`rerank_max_docs` /
タイムアウト / モデル名など）。実際に効く値を確認できないと切り分けが難しいので追加した。

```console
$ ragcore config --format text | head -6
collection: rag_poc_docs
corpus_dir: corpus-subset
vector_size: 2048
chunk_size: 800 (overlap 100)
top_k: 10
keyword_ngram: false
```

JSON 側も 18 キーになり、秘密値（`api_key`）が含まれないことを確認している。

### コレクション不在時の診断（サイクル 41）

`stats` / `doctor` は「コレクションが無い」と分かるメッセージを出していたが、`query` だけは
生の `Qdrant points scroll に失敗: HTTP 404` を返していた。`RAG_COLLECTION` の指定ミスや ingest 忘れで
最初に踏む経路なので、同じ文言に揃えた。

```console
# 修正前
{"error":"Qdrant points scroll に失敗: HTTP 404"}

# 修正後
{"error":"collection 'does_not_exist' does not exist; run ingest first (or set RAG_COLLECTION to an existing collection)"}
```

`hybrid` では両経路が同じ文言で `errors` に入り `degraded: true` になることも確認:

```console
dense   | collection 'does_not_exist' does not exist; run ingest first ...
keyword | collection 'does_not_exist' does not exist; run ingest first ...
```

404 以外のエラーは素通しする（原因を隠さない）。回帰テスト
`missing_collection_message_is_explained` を追加。

### 接続失敗の診断（サイクル 42）

`ingest` の代表的な失敗モードを点検し、メッセージを改善した。

| 状況 | 修正前 | 修正後 |
| --- | --- | --- |
| Qdrant 停止 | `Qdrant への接続に失敗しました` / `error_code: unknown, retryable: false` | 失敗理由・確認すべき設定名つき / `connection, retryable: true` |
| llama-server 停止 | `llama-server への接続に失敗しました` / `unknown, false` | 同上（`LLAMA_SERVER_URL`） |
| コーパス不在 | `corpus dir not found` | `corpus directory not found; set --corpus-dir or RAG_CORPUS_DIR to an existing directory` |

分類器（`gate::classify_error_message`）が日本語の固定文言も認識するようにした（`接続に失敗` /
`タイムアウト` → Connection / Timeout）。コーパス不在のような設定誤りは `unknown`（非 retryable）のまま。

URL をメッセージに含めるにあたり、資格情報つきの URL が設定検証で拒否されることを確認した
（`QDRANT_URL must not contain credentials`）。秘密がメッセージに出ることはない。

### ドキュメント記載フローの回帰確認と `--summary` の拡張（サイクル 43）

リリースバイナリで README の一連フローを再実行し、直近の変更で壊れていないことを確認した
（`doctor` 6 項目 ok → `ingest --dry-run` → `ingest --summary` → `query`（回答＋引用 2 件）→
`gen-qrels --auto-fill` → `evaluate` 1.000 / 1.000）。

その過程で `--summary` に増分投入の実効値が無いことに気づき、`embedded` と `skipped` を追加した。

```console
$ ragcore ingest --summary s1.json     # 初回
{"chunks":2,"collection":"summary_probe","elapsed_ms":183,"embedded":2,"pruned":0,"recreated":false,"skipped":0}
$ ragcore ingest --summary s2.json     # 2 回目（差分）
{"chunks":2,"collection":"summary_probe","elapsed_ms":4,"embedded":0,"pruned":0,"recreated":false,"skipped":2}
$ ragcore ingest --recreate --yes --summary s3.json
{"chunks":2,"collection":"summary_probe","elapsed_ms":218,"embedded":2,"pruned":0,"recreated":true,"skipped":0}
```

CI で `skipped == chunks` を検査するような使い方ができる。回帰テスト
`ingest_summary_reports_embedded_and_skipped` を追加（Qdrant に触らないよう prune とチェックポイントを切る）。

### Rust CLI のレイテンシ基準値（サイクル 44）

release バイナリ + stub embedder（8 次元）+ ローカル Qdrant、`knowledge_probe`（88 points）で
`query --no-answer` を各モード 10 回実行した実測（プロセス起動込み）。

| モード | min | median | max |
| --- | --- | --- | --- |
| `keyword` | 4.5 ms | 4.9 ms | 5.4 ms |
| `dense` | 4.0 ms | 4.8 ms | 5.4 ms |
| `hybrid` | 6.2 ms | 6.5 ms | 7.1 ms |

stub のため埋め込み計算と LLM 回答は含まない（ローカル処理と HTTP 往復のみ）。
旧 Python 実装の資料にある秒オーダーの値とは条件が違うので直接比較しない。
再測定は同じ条件（release / stub / 88 points）で行うこと。

### テストの実効性レビュー（サイクル 44 / cy16-a の指摘を検証して反映）

子エージェントの「このテストはバグを検出できるのか」という指摘を、親が実コードで再確認したうえで
6 件中 5 件を採用した（1 件は重複統合として処理）。

| テスト | 問題（実コードで確認） | 対応 |
| --- | --- | --- |
| `query_json_includes_meta` | 名前は query の meta だが、実体は `config --format json` の `cloud` キーだけを見ていた | `config_json_reports_effective_settings_without_secrets` に統合し、query の meta は e2e が担当することをコメントで明示 |
| `ingest_dry_run_reports_skipped_from_checkpoint` | 1 回しか実行せず checkpoint を作らないので「checkpoint による skip」を検証していない | `ingest_dry_run_prints_skip_summary` に改名し、`skipped=` と `embed=` の集計行を検証。実スキップは e2e が担当 |
| `ingest_dry_run_does_not_require_existing_collection` | `!stderr.contains("HTTP 404")` だけで、終了コードも分類も見ていない | 終了コード 1、`error_code == connection`、`retryable == true` まで検証 |
| `error_paths_exit_with_code_one` の stdin ケース | 終了コードだけを見ていた | `unknown op` の文言まで検証（stdout/stderr を捕捉） |
| `fatal_errors_include_code_and_retryable` | キーの存在だけ | `error_code == unknown`、`retryable == false`、`question is required` の文言まで検証 |
| config の 3 テスト | 同じ `config --format json` を 3 回実行してキー存在だけを見る重複 | 1 本に統合し、既定値（chunk_size 800 / overlap 100 / top_k 10 / rerank 5）と型、秘密非漏えいを検証 |

CLI テストは 42 → 40 件に減ったが、検証している契約は増えている。

### ドキュメント整合レビュー（サイクル 44 / cy16-b の指摘を検証して反映）

子エージェントの指摘 4 件を、文書と実装の両方を読んで確認したうえで全件採用した。

| 文書 | 記述（修正前） | 実装（実測） | 対応 |
| --- | --- | --- | --- |
| `docs/reference.md:127` | `--input` は「`--sort` は適用、検索系オプションは無視」 | フィルタ・`--top-k`・`--sort` を適用（サイクル 37 で修正済み） | 適用範囲を明記 |
| `docs/reference.md:755` | 「`--sort` は適用」のみ | 同上 | 同上 |
| `docs/reference.md:789` | 「`--auto-fill` は heldout のみ」 | `simple` と `heldout` の両方を下書き | 両方と明記 |
| `CONTRIBUTING.md:137` | 期待結果 `llama-server への接続に失敗しました` | `… (connection error: …); LLAMA_SERVER_URL と起動状態を確認してください` | 現在の文言に更新 |
| `ragcore/README.md` | サブコマンド一覧に `config` が無い | `Command::Config` が存在 | 一覧に追加 |

実測での裏取り:

```console
$ ragcore query --input /tmp/inp.json --source-prefix docs/ --min-score 0.85 --no-answer --format jsonl
['docs/a.md']                      # フィルタが効いている（無視されていない）

$ ragcore gen-qrels --corpus-dir corpus-subset --output qf.json --auto-fill
[gen-qrels] auto-fill: filled 1 simple_queries      # simple も埋まる
[gen-qrels] auto-fill: filled 6, left as-is 0
```

### 実コーパス規模での性能実測（サイクル 45）

release バイナリ + stub embedder（8 次元）+ ローカル Qdrant で、実コーパス規模の挙動を測った。
結果は `docs/reference.md` の「規模と性能の実測」節に反映した。

| 項目 | 条件 | 実測 |
| --- | --- | --- |
| 走査 | `~/references` 21,070 ファイル / 深さ 48 / `--dry-run` | 4.9 秒、最大 RSS 164 MB |
| チャンク数 | 同上 | 432,139 |
| 実投入 | 1,423 ファイル → 41,311 チャンク | 14.0 秒（約 2,950 チャンク/秒） |
| 差分再投入 | 同上・変更なし | 0.70 秒（`embedded=0, skipped=41311`） |
| `dense` | 41,311 points | 4 ms |
| `keyword` | 41,311 points | 450 ms |
| `hybrid` | 41,311 points | 432 ms |

分かったこと:

- **`keyword` は全ポイント scroll のため O(n)**。`dense` はインデックスが効いてほぼ一定。
  41k でも 450 ms かかるので、大規模コーパスでは `hybrid` の所要時間は keyword 側が支配する。
- 2 パス・ストリーミング投入は 432k チャンクの dry-run で **RSS 164 MB** に収まる
  （チャンク本文を保持せず、キーと ID だけを持つ設計どおり）。
- 深さ上限 16 は実在のツリー（`~/references`）で到達する。メッセージは
  `Markdown 走査の上限深さに到達しました（16 階層）: RAG_SCAN_MAX_DEPTH で引き上げられます` で
  対処法まで示しており、そのまま `RAG_SCAN_MAX_DEPTH=48` で再実行できた。
- `--skip-unreadable` は実コーパスで 1 件（`iso-8859-1.txt`）を警告して飛ばし、完走した。

### keyword 走査の打ち切りが text 出力で不可視だった（サイクル 46）

`keyword` の scroll は既定で **100 ページ × 256 points = 25,600 points** までしか見ない。
41,311 points のコレクションで実測すると `truncated: true` が JSON にだけ出て、text 出力では
**何の警告も無く不完全な結果**が返っていた。

```console
# 修正前（text）: 何も言わずに 25,600 points 分の結果だけ返す
$ ragcore query "middleware" --mode keyword --no-answer --format text   # stderr 0 バイト

# 修正後
$ ragcore query "middleware" --mode keyword --no-answer --format text
[warn] keyword の走査が上限ページで打ち切られました（結果は不完全な可能性があります）。
RAG_QDRANT_MAX_SCROLL_PAGES を上げるか、コレクションを分割してください
```

- 単一モード・複数モード・`--questions-file` の全経路で警告する
- `RAG_QDRANT_MAX_SCROLL_PAGES=200`（51,200 points）に上げると 41k のコレクションは全件走査になり、
  警告が消えることを確認
- 小さいコレクション（88 points）では警告が出ないことも確認
- reference に「既定 25,600 points、超えると不完全になる」と具体的な点数を明記

### evaluate の指標が不完全な候補集合で計算されていた（サイクル 47）

`keyword` の走査打ち切り（既定 25,600 points）は `evaluate` にも影響する。行ごとの `truncated` は
記録されていたが、**警告も集計も無く**、`recall 1.000` のような数値だけが表示されていた。

```console
# 修正前（41,311 points、打ち切りあり）: 数値だけ出て、不完全だとは分からない
[evaluate] wrote eval.json
keyword: recall 1.000, nDCG@10 -

# 修正後
[evaluate] wrote eval.json
[warn] 1 件のクエリで走査が打ち切られました（指標は不完全な候補集合に基づきます）。
RAG_QDRANT_MAX_SCROLL_PAGES を上げるか、コレクションを分割してから再評価してください
keyword: recall 1.000, nDCG@10 -
```

成果物のトップレベルに `truncated_queries` を追加した（CI で `== 0` を検査できる）。

```console
$ ragcore evaluate --qrels ... --mode keyword        # 41,311 points
{"truncated_queries": 1, ...}
$ RAG_QDRANT_MAX_SCROLL_PAGES=200 ragcore evaluate …  # 全件走査
{"truncated_queries": 0, ...}
```

小規模コレクション（88 points）では `truncated_queries: 0` で警告なしを確認。
単体テスト `artifact_counts_truncated_queries` を追加。

### doctor が「点数 > keyword 走査上限」を事前に知らせていなかった（サイクル 48）

打ち切りは query（サイクル 46）と evaluate（サイクル 47）で警告するようにしたが、`doctor` は
`[ok] collection: collection exists with vector size 8, points_count=41311` と**問題なく緑**を返していた。

```console
# 修正前
[ok] collection: collection exists with vector size 8, points_count=41311, status=green

# 修正後（41,311 points、上限 25,600）
[warn] collection: collection has 41311 points, above the keyword scan limit 25600, points_count=41311, status=green
  hint: keyword/hybrid results may be incomplete. Raise RAG_QDRANT_MAX_SCROLL_PAGES above 162 or split the collection.

# RAG_QDRANT_MAX_SCROLL_PAGES=200 を渡すと
[ok] collection: collection exists with vector size 8, points_count=41311, status=green
```

- 新しいステータス `warn` を導入（`error` ではないので**終了コードは 0 のまま**）。
  失敗と注意を混ぜると CI が常時赤くなるため。
- 必要な `RAG_QDRANT_MAX_SCROLL_PAGES` の値（`ceil(points / 256)`）を hint に出す。
- 単体テスト `keyword_scan_limit_follows_env` を追加。

### qrels の `expected` が空でも無警告だった（サイクル 49）

不正な qrels 8 パターンを試したところ、メッセージは概ね明快だったが、`expected: []` だけは
**警告なしで `recall 0.000`** を返していた。docs には「空にしないこと」と書いてあるが、
出てくる数値は「実測の低スコア」と区別が付かない。

```console
# 修正前
$ ragcore evaluate --qrels empty_expected.json --output eo.json --mode keyword
[evaluate] wrote eo.json
keyword: recall 0.000, nDCG@10 -

# 修正後
[evaluate] wrote eo.json
[warn] 1 件の行で expected が空です（recall は必ず 0 になります）。qrels の expected を埋めてから再評価してください
keyword: recall 0.000, nDCG@10 -
```

不正 qrels のメッセージ一覧（すべて exit 1、`unknown` / 非 retryable）:

| 入力 | メッセージ |
| --- | --- |
| `{}` / `[]` | `simple_queries must be an array` |
| `{"simple_queries":[]}` | `heldout_queries must be an array` |
| 両方空 | `qrels has no queries: simple_queries and heldout_queries are both empty` |
| `[{}]` | `simple_queries[0].query is required` |
| `<FILL_QUERY>` 残り | `… still contains a placeholder (<FILL_QUERY>)…` |
| `expected: []` | **（修正前は無警告）** → 修正後は警告 |

単体テスト `empty_expected_rows_are_visible_in_artifact` を追加。

### heldout の採点入力 `relevant_sources` が空でも無警告だった（サイクル 50）

qrels のフィールドの役割を実装で確認した:

| フィールド | simple_queries | heldout_queries |
| --- | --- | --- |
| `expected` | ヒットの source への部分一致語 | 採点に使わない（下書き用） |
| `relevant_sources` | 使わない | **唯一の採点入力**（`source_matches` で照合） |

`gen-qrels` はこの両方を正しく埋めるが、手書き qrels で `relevant_sources` を空にすると
**無警告で `nDCG@10 0.000`**、`recall` は `None`（表示は `-`）になっていた。heldout は
未知データへの汎化を測る主要指標なので、これも「0 点の実測」と誤読されると厄介である。

```console
# 修正後
[evaluate] wrote eval.json
[warn] 1 件の heldout 行で relevant_sources が空です（nDCG は必ず 0 になります）。
qrels の relevant_sources を埋めてから再評価してください
keyword: recall -, nDCG@10 0.000
```

単体テスト `heldout_without_relevant_sources_is_flagged` を追加。docs のフィールド表も
「唯一の採点入力」と明記した。

### compare が条件の違う成果物を無警告で比較していた（サイクル 51）

別 qrels で評価した 2 つの成果物を `compare` に渡すと、**何も言わずに**「regression detected」を
返していた。条件が違えば差分に意味は無く、CI では誤った失敗になる。

```console
# 修正前
keyword: recall -1.000 (1.000 -> 0.000), nDCG@10 n/a (0.769 -> -)
{"error":"regression detected: worst recall -1.000 (limit -0.050), ..."}

# 修正後
[warn] 比較対象の条件が揃っていません: qrels (qrels_filled4.json vs qrels_other.json)。指標の差分は意味を持ちません
keyword: recall -1.000 (1.000 -> 0.000), nDCG@10 n/a (0.769 -> -)
```

- 判定に使うのは `qrels_label` / `collection` / `corpus_sha256`。**片方に値が無ければ黙る**
  （古い成果物を誤って咎めない）。同一成果物・別コレクション・別コーパスの 3 通りを実測。
- 純粋関数 `incomparable_reasons` に切り出し、単体テスト `incomparable_artifacts_report_reasons`
  で 3 件の理由と「情報が無ければ空」を固定した。

### `evaluate --baseline` も条件の違う成果物を黙って比較していた（サイクル 52）

サイクル 51 で `compare` に条件不一致の警告を入れたが、もう 1 つの回帰ゲート `evaluate --baseline`
は同じ欠落が残っていた。

```console
# 修正後（別 qrels の baseline を渡した場合）
[evaluate] wrote b.json
keyword: recall 0.000, nDCG@10 -
[warn] 比較対象の条件が揃っていません: qrels (qrels_other.json vs qrels_filled4.json)。指標の差分は意味を持ちません
{"error":"recall regression beyond 0.050 in modes: keyword"}
```

実測 3 通り:

| baseline の条件 | 警告 |
| --- | --- |
| 同じ qrels・同じ collection | なし（`baseline 1.000 -> current 1.000`） |
| 別 qrels | `qrels (...)` |
| 同じ qrels・別 collection | `collection (knowledge_probe vs x)` |

CLI テスト `evaluate_baseline_warns_when_conditions_differ` を追加（Qdrant 非依存の範囲で検証）。

### `init` が生成する .env が `source` できなかった（サイクル 53）

4 プリセット全部で `init` → `source` → `config` を通したところ、**cloud 系 3 プリセットで
構文エラー**になっていた。

```console
$ ragcore init --preset gemini --output env.env
$ set -a; source env.env; set +a
env.env: line 13: syntax error near unexpected token `newline'
env.env: line 13: `OPENCODE_API_KEY=<SET_ME>'
```

`<` `>` はシェルのリダイレクト記号なので、引用なしでは代入として解釈されない。しかも
syntax error 以降の行が読まれないため、後続の設定が丸ごと欠落する。`init` 自身が
`next: set -a; source {output}; set +a` と案内しているので、**案内どおりに実行すると壊れる**状態だった。

| 問題 | 対応 |
| --- | --- |
| `=<SET_ME>` が shell のリダイレクトになる | `="<SET_ME>"` と引用して書き出す |
| プレースホルダのまま設定検証を通過し、後段で 401 になる | `validate` で `<SET_ME>` を検出し `… is still the placeholder <SET_ME>; replace it with your real API key` で止める |

回帰テスト 2 件を追加（`presets_write_sourceable_env` は全プリセットの値を機械的に検査し、
`placeholder_api_key_is_rejected` は検証の文言まで固定）。4 プリセットすべてで
`source` が成功し、プレースホルダのままなら設定エラーで止まることを実測。

### `init --preset local` が存在しないプレースホルダを探させていた（サイクル 54）

`init` の案内文が全プリセット共通で `replace <SET_ME> with your API key` だったが、`local`
プリセットにキーは無い（`.env` に `<SET_ME>` は 1 つも入らない）。新規利用者が README の
手順どおり `grep -n '<SET_ME>' .env` を実行すると何も見つからず、「設定が足りないのでは」と迷う。

```console
# 修正前
$ ragcore init --preset local --output .env
wrote .env for preset local; replace <SET_ME> with your API key

# 修正後
wrote .env for preset local (no API key required)
```

クラウド系（gemini / nvidia / opencode-go）は従来どおり `replace <SET_ME> …` を出す。
CLI テスト `init_message_matches_preset_needs` で両方向を固定した。

### README のコピペ例がシェルとして壊れていた／3 シナリオの 1 つが欠けていた（サイクル 55）

シナリオ 2 の最小 env が `export OPENCODE_GO_API_KEY=<SET_ME>` になっており、**コピペすると
構文エラー**（`<` `>` はリダイレクト記号）。サイクル 53 で `init` の生成物は直したが、
README のコピペ例は同じ罠が残っていた。

```bash
# 修正前（貼り付けると bash: syntax error near unexpected token `newline'）
export OPENCODE_GO_API_KEY=<SET_ME>

# 修正後
export OPENCODE_GO_API_KEY="ここに実際のキーを入れる"   # 山かっこ（<...>）はシェルのリダイレクト記号になるため引用する
```

また `docs/design-generalization.md` が掲げる 3 シナリオ（埋め込みのみ / chat 込み / フルクラウド）の
うち、**「埋め込みのみ」が README に無かった**。`RAG_CLOUD_ENABLED=1` かつ
`RAG_CLOUD_CHAT_ENABLED` 未設定なら成立する（実測: `cloud.enabled=True, chat_enabled=False`）ので、
検索専用・評価専用の構成としてシナリオ 3 を追加した（埋め込み単価だけなのでシナリオ 2 より安い）。

実測した設定検証:

| 構成 | 結果 |
| --- | --- |
| シナリオ 2 の最小 env（実キー相当） | `config` が通る |
| シナリオ 3（chat 無効） | `cloud.enabled=True, chat_enabled=False, embed_model=gemini-embedding-2` |
| `RAG_CLOUD_ENABLED=1` で embed モデル未指定 | `RAG_CLOUD_EMBED_MODEL must be set explicitly`（シナリオ 3 の「よくある失敗」に記載） |

### CLI と docs のフラグ・ドリフト検出を CI に追加（サイクル 56）

`--help` に出るフラグと `docs/reference.md` の記述を機械的に突き合わせる
`scripts/verify-cli-docs.sh` を追加した（両方向）。

```console
$ bash scripts/verify-cli-docs.sh
verify-cli-docs: ok (41 flags, 9 subcommands)

# docs に存在しないフラグを足すと止まる
$ echo '| `--ghost-flag F` | 存在しない |' >> docs/reference.md
verify-cli-docs: docs にあるが --help に無い: --ghost-flag
```

現状の差分は 0 件（`--version` はトップレベル専用のため許容）。`ci-smoke.sh` から呼ぶので
`gates` ジョブで毎回検査される。

あわせて `doctor` の Qdrant 接続失敗メッセージから重複した案内を削った
（`…（Qdrant が起動しているか確認してください）（QDRANT_URL を確認して再実行してください）` →
`… 接続を拒否されました` + `hint:` 行）。同じ対処を 2 回書くと読みにくいため。

### 環境変数の docs↔実装ドリフト検出を追加（サイクル 57）

サイクル 56 の CLI フラグ検査と同じ考え方を環境変数へ広げた（`scripts/verify-env-docs.sh`）。

```console
$ bash scripts/verify-env-docs.sh
verify-env-docs: ok (47 vars)

# 幽霊変数（docs にあるが読まれない）
$ echo '| `RAG_GHOST_VAR` | `1` | 存在しない |' >> docs/reference.md
verify-env-docs: docs にあるが実装が読まない: RAG_GHOST_VAR

# 未記載（実装が読むが docs に無い）
$ echo 'let _ = std::env::var("RAG_PROBE_VAR");' >> ragcore/src/config.rs
verify-env-docs: 実装が読むが docs に無い: RAG_PROBE_VAR
```

抽出は「環境変数を読むヘルパ（`env_str` / `env_f64` / `env_opt_token` / `env_usize_opt` …）と
`env::var(_os)` のリテラル引数」に限定し、`HOME` / `USERPROFILE` など OS 由来は除外している
（最初は正規表現が `env_f64` を取りこぼして 3 件の偽陽性が出たため、数字を含む関数名にも対応した）。

現状の差分は 0 件。`ci-smoke.sh` から呼ぶので `gates` ジョブで毎回検査される。

### `config` が診断に必要なフラグを出していなかった（サイクル 58）

docs の既定値表 28 行を `config --format json` の実効値と突き合わせたところ**不一致 0 件**だったが、
その過程で「表にはあるが `config` に出ていない」項目が見つかった。

| 変数 | 既定値 | 修正前 | 修正後 |
| --- | --- | --- | --- |
| `RAG_ALLOW_EXTERNAL_CORPUS` | `0` | 非公開 | `allow_external_corpus: false` |
| `RAG_ALLOW_REMOTE_ENDPOINTS` | `0` | 非公開 | `allow_remote_endpoints: false` |
| `RAG_ALLOWED_ENDPOINT_HOSTS` | 空 | 非公開 | `allowed_endpoint_hosts: []` |
| `RAG_CHAT_SESSION_ID` | `ragcore-session` | 非公開 | `chat_session_id: "ragcore-session"` |
| `RAG_CLOUD_TIMEOUT` | `60` | 非公開 | `cloud.timeout_secs: 60.0` |
| `RAG_CLOUD_ENCODING_FORMAT` | 空 | 非公開 | `cloud.encoding_format: null` |

「外部コーパスが拒否される」「クラウド接続が許可されない」といった切り分けで、フラグが実際に
効いているかを見られないのは痛いので公開した。`cloud` オブジェクトは重複定義を避けて 1 か所に統合し、
秘密値（`api_key`）は引き続き含まないことをテストで固定している（22 キー）。

### `validation` 分類が実メッセージに一度も一致していなかった（サイクル 59）

docs の `error_code` 表と実装を突き合わせたところ、`validation` だけが**表に無く**、さらに
実装の判定パターン（`unknown search mode` / `invalid parameter` / `must be smaller` /
`dimension mismatch`）が**実際のメッセージと一致していなかった**。結果として、利用者が直せる
誤りがすべて `unknown` に落ちていた。

```console
# 修正前: どれも unknown
query x --mode bogus   -> unknown | unknown --mode 'bogus'
query x --top-k 0      -> unknown | --top-k must be between 1 and 1000
evaluate（qrels 不正） -> unknown | simple_queries must be an array
query（引数なし）      -> unknown | question is required unless ...

# 修正後: validation（retryable=false）
query x --mode bogus   -> validation
query x --top-k 0      -> validation
evaluate（qrels 不正） -> validation
query（引数なし）      -> validation
コレクション不在       -> validation | collection 'nope' does not exist; run ingest first
Qdrant 停止            -> connection | retryable=true（従来どおり）
```

判定パターンを実際の CLI 文言（`unknown --` / `must be` / `is required` / `not found` /
`no such file` / `does not exist` など）に合わせた。接続・認証・タイムアウトの判定が先に走るため、
`connection` / `auth` / `timeout` の分類は変わらないことを実測で確認している。

docs の表にも `validation` の行を追加。テスト 2 件の期待値（`unknown` → `validation`）を更新した。

### 自分で追加した `warn` ステータスが docs に反映されていなかった（サイクル 60）

サイクル 48 で `doctor` に `warn` ステータスを導入したが、reference の説明は
「`status` は `ok` / `error` / `skip`」のままだった。実装と docs の突き合わせで発覚した
**自分の変更による drift**。

```diff
- `status` は `ok` / `error` / `skip`。1 つでも `error` があれば終了コード 1 を返す。
+ `status` は `ok` / `warn` / `error` / `skip`。`warn` は「失敗ではないが知っておくべき状態」
+ （例: 点数が keyword の走査上限を超えている）で、**終了コードには影響しない**。
+ 1 つでも `error` があれば終了コード 1 を返す。
```

あわせて doctor の検査名（`config` / `corpus` / `qdrant` / `collection` / `collections` /
`embedding` / `cloud` / `checkpoint` / `qrels` / `qrels_sources`）をコードの `make_check` 呼び出しから
抽出し、docs の表と突き合わせた。**差分 0 件**。

分類パターン（`gate::classify_error_message`）の全 30 パターンがコード中の文字列リテラルと
一致することも確認した（サイクル 59 の `validation` のような死んだ分岐が他に無いことの確認）。

### docs と実装の「面」の検査を追加（サイクル 61）

サイクル 60 で手作業で確認した 2 点（doctor の検査名・`error_code` の値）を
`scripts/verify-docs-surface.sh` として固定した。

```console
$ bash scripts/verify-docs-surface.sh
verify-docs-surface: ok (10 doctor checks, 6 error codes)

# 検査の有効性（両方向）
$ doctor の docs 行を 1 つ壊す → "doctor の検査名が docs に無い: checkpoint"
$ `invalid_response` を docs で改名 → "error_code が docs に無い: invalid_response"
```

`ci-smoke.sh` から呼ぶため `gates` ジョブで毎回走る。これで drift 検査は 3 本になった:

| スクリプト | 対象 |
| --- | --- |
| `verify-cli-docs.sh` | CLI フラグ（41 個） |
| `verify-env-docs.sh` | 環境変数（47 個） |
| `verify-docs-surface.sh` | doctor 検査名（10）・error_code（6） |

### `evaluate` 成果物のスキーマが未記載だった（サイクル 62）

成果物鍵 21 個（トップレベル）・12 個（`results` 行）・14 個（heldout 行）のうち、
`results` / `heldout` / `qrels_schema_version` / `matched_sources` は reference のどこにも
書かれていなかった。CI のゲートや可視化から JSON を読む利用者には契約が見えない状態。

- reference に「`evaluate` 成果物のスキーマ」節を追加（トップレベル 21 キー・行 12 キーの表、
  heldout 行の差分も明記）
- `artifact_key_set_is_documented` テストでキー集合を固定。**キーを増減するとテストが落ちる**ので、
  reference の表を更新する圧力になる

これで「実装 → docs」の drift 検出は、静的な 3 スクリプト（CLI フラグ / 環境変数 / 面）に加えて
**成果物スキーマのテスト**でも効くようになった。

### 出力 JSON のキー・ドリフト（サイクル 63）

`query` / `config` / `stats` / `doctor` の JSON キーを docs と突き合わせた。

| コマンド | キー数 | docs に無かったキー |
| --- | --- | --- |
| `query`（トップ） | 12 | なし |
| `query`（hits） | 10 | なし |
| `config` | 22 | なし |
| `stats` | 6 | **`configured_vector_size` / `matches_configured`** |
| `doctor` | 1 | **`checks`** |

`stats` の「設定値と実コレクションの次元が一致しているか」を示す 2 キーと、`doctor` のトップレベル
キーが未記載だったので表に追加した。あわせて `config` のキー集合（22）を CLI テスト
`output_json_keys_are_documented` で固定し、増減時に docs 更新を促すようにした
（秘密値の非混入も同じテストで確認）。

### スクリプト 12 本を shellcheck で点検（サイクル 64）

`scripts/*.sh` は 12 本に増えており、CI の主要なゲートになっている。`shellcheck` で点検したところ
**指摘は 1 件だけ**だった。

```text
scripts/release-check.sh:18:1: warning: Use 'cd ... || exit' or 'cd ... || return' in case cd fails. [SC2164]
```

`cd "$REPO_ROOT" || ng "cannot enter $REPO_ROOT"` に直して 0 件に。`ci-smoke.sh` から呼ぶようにし、
未導入環境では `ci-smoke: shellcheck skipped (not installed)` で飛ばす（CI で落とさない）。

検出できることの確認:

```console
$ # わざと未クォート参照を入れる
$ shellcheck -f gcc scripts/bench-scale.sh
scripts/bench-scale.sh:8:4: note: Double quote to prevent globbing and word splitting. [SC2086]
$ bash scripts/ci-smoke.sh; echo $?
1
```

これで `ci-smoke` は 7 項目（rustdoc / op モード / シェル例 / CLI フラグ / 環境変数 / 面 / shellcheck）。

### 独立検証スクリプトの検出力を mutation で確認（サイクル 65）

`verify-metrics.py` / `verify-filters.py` は「独立実装で再計算して一致を確認する」道具だが、
**不一致を検出できないと意味が無い**。わざと出力を壊したバイナリを `BIN` に渡して確かめた。

| スクリプト | 改ざん内容 | 結果 |
| --- | --- | --- |
| `verify-metrics.py` | `summary.heldout_ndcg_rates` を 0.5 に | `[NG] nDCG@10 (heldout): got=0.5 expected=0.768581` / **exit 1** |
| `verify-filters.py` | `query` の出力から 1 行削除 | `[NG] no filter: got=11 expected=12` / **exit 1** |

正常時は両方 exit 0（`verify-metrics: 一致` / `verify-filters: すべて一致`）。

なお最初の mutation は**私の偽装スクリプト側の不備**（`evaluate` の `results` を書き換えていたが、
比較対象は `summary` の heldout 率だった／`query` をパイプでなく stdout 置換で壊そうとしていた）で
検出できず、2 回やり直して正しく NG を確認した。**道具を疑う前に、試験側を疑う**原則どおりの形。

### オラクルの検出力を E2E で自動確認（サイクル 66）

サイクル 65 で手作業で行った mutation を `scripts/verify-oracles.sh` に固定し、`e2e-local.sh` の
最後で毎回走らせた。

```console
$ bash scripts/e2e-local.sh
--- oracles (検出力) ---
[ok] verify-metrics: 正常な成果物で一致
[ok] verify-metrics: 改ざんを検出（exit 1）
[ok] verify-filters: 改ざんを検出（exit 1）
verify-oracles: ok
e2e-local: ok
```

3 つの確認:

1. **正常系は一致する**（オラクル側が壊れていないことの前提確認）
2. **summary の nDCG を 0.5 に改ざんすると exit 1**
3. **query の出力から 1 行落とすと exit 1**

作る過程で 2 点つまずいた:

- `verify-filters.py` の質問がコレクションに無い語（`セキュリティ` against rust コーパス）だと比較が
  空振りして「一致」になる → `ORACLE_QUESTION` で差し替え可能にした
- `REAL_BIN=x BIN=y python3 ...` の前置き代入は shellcheck が SC2097/SC2098 で咎める（実際にも
  展開順で意図しない値が入りうる）→ `export` に変更

`ci-smoke`（Qdrant 不要）ではなく `e2e-local`（Qdrant 必要）に置いたのは、実コレクションに対して
検証する必要があるため。`gates` では skip され、`e2e-qdrant` で実行される。

### CI だけ落ちた原因: 既定 `BIN` が release 固定だった（サイクル 66 の追補）

`verify-oracles.sh` の既定を `ragcore/target/release/ragcore` にしたため、**debug しかビルドしない
CI の `e2e-qdrant`** で `not found` になり落ちた（ローカルは release があるので通っていた）。

```text
verify-oracles: /home/runner/work/rag-poc/rag-poc/ragcore/target/release/ragcore not found
##[error]Process completed with exit code 1.
```

- `e2e-local.sh` から `BIN="$BIN"`（debug）を明示的に渡す
- `verify-oracles.sh` 側も、未指定なら debug → release の順に探す

ローカルで release バイナリを一時退避してフォールバックが効くことも確認した。
**「ローカルで通ったのに CI で落ちる」はビルド成果物のパス前提が原因**という典型例で、
今後スクリプトからバイナリを呼ぶときは実行元から受け取る形にする。

### CI で CLI ドリフト検査が一度も走っていなかった（サイクル 67）

サイクル 56 で `scripts/verify-cli-docs.sh` を「`ci-smoke.sh` から呼ぶので `gates` ジョブで毎回
検査される」と書いたが、**実際は毎回スキップされていた**。

```text
# ci-smoke.sh（修正前）
if [ -x ragcore/target/release/ragcore ]; then
  bash scripts/verify-cli-docs.sh
else
  echo 'ci-smoke: verify-cli-docs skipped (release binary not built)'
fi
```

`gates` ジョブは **debug しかビルドしない**ため、この分岐は常に else 側。release 前提の検査を
debug しか無い CI に置いたのが誤りだった（サイクル 66 の `verify-oracles` と同じ罠）。

修正:

```diff
- if [ -x ragcore/target/release/ragcore ]; then bash scripts/verify-cli-docs.sh; else echo skip; fi
+ BIN="$BIN" bash scripts/verify-cli-docs.sh
```

release バイナリを一時退避して「debug のみ」の状況を再現し、検査が走ること・docs を壊すと
`verify-cli-docs: docs にあるが --help に無い: --ghost-flag-x` で exit 1 になることを確認した。

**同じ罠を 2 回踏んだ**（`verify-oracles` と `verify-cli-docs`）ので、スクリプトからバイナリを
呼ぶときは「呼び出し元から `BIN` を受け取る」を既定にする。

### `doctor --output` が無かった（サイクル 68）

`stats` / `config` / `query` / `compare` / `evaluate` には `--output` があるのに、`doctor` だけ
レポートを保存できなかった。不具合報告に doctor の出力を添付したい場面は多いので追加した。

```console
$ ragcore doctor --output doctor.json     # json を保存
$ ragcore doctor --format text --output doctor.txt
[warn] overwriting existing file: doctor.txt   # 他コマンドと同じ作法
$ ragcore doctor --output /tmp/nodir/x.json
{"error":"output directory does not exist: /tmp/nodir (create it, or pass a path in an existing directory)"}
```

実装は `render::emit_file_only`（上書き警告 + 原子的置換）に寄せ、他コマンドと挙動を揃えた。
CLI テスト `doctor_output_writes_report` で「保存される・2 回目は警告が出る・終了コードは
doctor の判定どおり」を固定している。

CI 側は `gates` で `ci-smoke`（7 項目）と markdownlint が走り、`e2e-qdrant` でオラクル検出力まで
含めた E2E、`msrv` で 1.88 のビルド・テストが走ることをログで確認した（全項目が実際に実行されている）。

### CI で clippy が落ちた: 未使用の薄いラッパーを残した（サイクル 68 の追補）

`doctor --output` を追加した際、既存の `run_with_qrels` を残したまま新しい
`run_with_qrels_to` を足したため、**呼び出し元の無い関数**が生まれ、`-D warnings` で CI が落ちた。

```text
error: function `run_with_qrels` is never used
error: could not compile `ragcore` (bin "ragcore")
```

削除して解決。**コミット前チェックで clippy の失敗を見落とした**原因は、`cargo clippy … | grep …`
のようにパイプすると終了コードが `grep` のものになり、`&&` 連鎖が止まらないこと。
以後は `set -o pipefail` を付けて実行する（このセッションで 3 回目の同種の見落とし）。

### 検証を 1 コマンドに集約（サイクル 69）

`cargo clippy … | grep …` のようにパイプすると終了コードが後段のものになり、失敗を見落とす
（このセッションで 3 回やらかした）。手順を手で並べる限り再発するので、
`scripts/verify-all.sh` に `set -euo pipefail` 付きで集約した。

```console
$ bash scripts/verify-all.sh
=== fmt === / === build === / === test === / === clippy === / === rustdoc ===
=== markdownlint === / === shellcheck === / === ci-smoke === / === docs drift ===
=== e2e-local === / === secrets ===
verify-all: ok
```

失敗検出の確認: `gate.rs` の `error_code` をわざと変えると、`test` の段階で
**exit 101** で停止する（後続のステップは実行されない）。復元後は `verify-all: ok`。

`SKIP_E2E=1` で Qdrant の無い環境でも使える。CI の 4 ジョブと同じ内容をカバーする。

### `evaluate` の要約が「平均だけ」で改善対象が分からなかった（サイクル 70）

```console
# 修正前: 平均しか出ないので、どのクエリが外れたのか分からない
keyword: recall 0.333, nDCG@10 -

# 修正後: 失敗したクエリを最大 3 件添える
keyword: recall 0.333, nDCG@10 -  (miss 2/3: tokio, セキュリティ)
```

- 判定は simple が `recall`（bool）、heldout が `recall_at["10"]`
- 分母は「そのモードの行数」（simple + heldout）
- 失敗が無ければ従来どおり何も足さない

単体テスト `evaluate_misses_lists_failed_queries` で、モード絞り込みと simple/heldout の
両方を見ることを固定（最初は分母を 3 と書いて 4 が正しいと分かり、テストが誤りを捕まえた）。

### 25,600 件を超えると `--recreate` が必ず失敗していた（サイクル 71）

41,311 チャンクのコーパスで `ingest --recreate --yes` を実行すると失敗した。当初は
`promote_upsert` としか出ず原因が分からなかった（**エラー内容を捨てていたのが最初のバグ**）。

順に原因を潰した:

| 段階 | 症状 | 原因 | 対応 |
| --- | --- | --- | --- |
| promote_upsert | 全件検証で不合格 | staging の scroll が既定 100 ページ = **25,600 件**で打ち切り | 件数から必要ページ数を見積もる `scroll_all_with_vector_pages` |
| prune_obsolete | 元コレクションの列挙が打ち切り | 同じ上限 | 保守処理用に `scroll_all_unbounded`（終端まで読む） |
| verify_remaining | 削除後の確認が打ち切り | 同じ上限 | 同上 |
| 完了 | `done: 41311 points (recreated)` | — | — |

検索はコスト上限が欲しいので既定のまま（`RAG_QDRANT_MAX_SCROLL_PAGES` で調整）、
**prune / promote は全件揃わないと危険なので上限を課さない**という区別にした。
打ち切り時は削除せず失敗する（安全側）挙動は維持し、失敗理由を stderr に出すようにした。

あわせて進捗表示を間引いた: 16 チャンクごとに 1 行（41k で 2,582 行）だったのを、
5 秒 or 倍々の件数しきい値で **7 行**に。速度（chunks/s）も出す。

### 41k 規模での差分投入 + prune の整合性（サイクル 72）

25,600 件を超えるコレクションでの差分投入と prune を実測した（サイクル 71 で上限の扱いを
直したため、この規模が初めて通る）。

| 操作 | chunks | embedded | skipped | pruned | points_count |
| --- | --- | --- | --- | --- | --- |
| 初回投入（1,423 ファイル） | 41,311 | 41,311 | 0 | 0 | 41,311 |
| 20 ファイル削除して再投入 | 40,833 | **0** | 40,833 | **478** | 40,833 |
| 全削除して 1 ファイルだけ残す | 1 | 1 | 0 | 40,832 | 1 |

- 削除したファイルのチャンク（−478）だけが消え、**点数が期待どおり一致**した
- 再投入時の埋め込みは 0 件（チェックポイントが効いている）
- 削除したファイル名で検索しても**幽霊ヒットは出ない**
- 全削除相当のケースでも全件 prune され、`points_count: 1` になる

つまり 25,600 件超でも「差分投入・prune・チェックポイント」の 3 つが同時に正しく動く。

### 中断 → 再実行で 4 件の点が欠落していた（サイクル 73）

41k の投入を 5 秒で `kill -9` し、再実行したところ **`points_count` が 41,307**（新規投入は 41,311）。
差分の 4 件を ID で突き合わせると、`library-js.md` のチャンク 35 / 37 / 39 / 41 が欠けていた。

原因は **checkpoint キーが `source + 本文ハッシュ` だけ**だったこと。そのファイルには
**空文字チャンクが 10 個**（index 2, 20, 23, 26, 29, 32, 35, 37, 39, 41）あり、すべて同じキーに潰れる。
中断前にあるものは書き込み済み、残りは未書き込みでも「書き込み済み」と判定され、復旧時に
スキップされて消えた。

| 対応 | 内容 |
| --- | --- |
| キー形式 | `source\0chunk_index\0sha256(本文)` に変更（1 チャンク 1 キー） |
| 版 | `CHECKPOINT_VERSION=2` / `PAYLOAD_SCHEMA_VERSION=3`。古い checkpoint は全量再投入 |

検証（同じ手順を再実行）:

```console
kill 後の points: 15168
再実行: {"chunks":41311,"embedded":26143,"skipped":15168,...}
復旧後の points: 41311        # 新規投入と完全一致
全 ID を比較: identical: True
```

回帰テスト `duplicate_text_chunks_have_distinct_keys`（同一本文 5 件が 5 キーになること）を追加。

### 中断復旧の 3 シナリオを実測（サイクル 74）

サイクル 73 でキー衝突を直したので、中断復旧の各経路を 41k 規模で確認した。

| シナリオ | 結果 |
| --- | --- |
| `--recreate` を 5 秒で kill | `crash4` は 41,311 のまま、`crash4__staging` に 12,551 が残る |
| 残骸がある状態で通常 ingest | `embedded=0, skipped=41311` で無傷（staging は干渉しない） |
| 残骸がある状態で `--recreate` 再実行 | 完走して `done: 41311 points (recreated)`、staging は削除される |
| ジャーナルに不完全行（改行なし）が混在 | その行は無視され、`skipped=0` で再埋め込み（破損扱いで停止しない） |
| ジャーナルに「実キーだけ」を書いて checkpoint を消す | `embed=0 skipped=2`（マージ経路が生きている） |
| 未知スキーマのジャーナル | 参照しない（版が違えば無視） |

つまり中断のどこで落ちても、次回実行で「安全側（余分に埋め直す）」に倒れて収束する。
古い checkpoint（`version=1`）は版違いで全量再投入になる（docs に明記）。

### `--help` に説明の無い引数があった（サイクル 75）

`query --top-k` と `evaluate --qrels` / `--output` は説明文が無く、ヘルプに
`[env: RAG_TOP_K=]` だけ、あるいは何も出ていなかった。

```console
# 修正前
      --top-k <TOP_K>
          [env: RAG_TOP_K=]
      --qrels <QRELS>

# 修正後
      --top-k <TOP_K>
          取得するヒット数（未指定なら RAG_TOP_K。フィルタ適用後の上限） [env: RAG_TOP_K=]
      --qrels <QRELS>                      評価に使う qrels（simple_queries / heldout_queries）
```

再発防止として `scripts/verify-cli-docs.sh` に「説明の無いオプション」の検査を追加。
最初の実装は**隣の行が別オプションの場合を拾えず**（説明を消しても ok になった）、
検査ロジックを書き直してから `evaluate --qrels <QRELS>` を検出できることを確認した。

あわせて 41k 規模で**同時 ingest のロック**も確認: 後発は
`another ingest seems to be running for collection 'lock_probe' (lock: …): pid=… start=… host=… started=…`
で即座に拒否され、先行は 41,311 点で正常終了した。

### 検査の有効性を全項目で確認（サイクル 76）

「検査を入れたが効いていない」を 2 回経験したので、CI の検査を mutation で一通り検証した。

| 検査 | 壊し方 | 結果 |
| --- | --- | --- |
| `verify-cli-docs.sh`（フラグ） | docs に存在しないフラグを追記 | `--ghost-flag` を検出 |
| `verify-cli-docs.sh`（help 説明） | 引数の doc コメントを削除 | `evaluate --qrels <QRELS>` を検出 |
| `verify-env-docs.sh` | docs だけに変数を追記 | `RAG_GHOST_VAR` を検出 |
| `verify-docs-surface.sh` | doctor 検査名を docs で改名 | `checkpoint` を検出 |
| `ci-smoke`（シェル例） | `export FOO=<BAR>` を追記 | 検出 |
| `ci-smoke`（shellcheck） | 未クォート参照を追加 | SC2086 を検出 |
| rustdoc（`-D warnings`） | 存在しない intra-doc リンクを追記 | `broken-intra-doc-links` で失敗 |
| `verify-oracles.sh` | 出力を改ざん | `verify-metrics` / `verify-filters` が exit 1 |

新たに **hits スキーマ**の検査を `e2e-local.sh` に追加した（トップレベルのキーは既に見ていたが、
hits の 10 キーは未検査だった）。期待リストから `text` を落とすと exit 1 になることを確認。

### `qrels_sources` が同じエラーを二重に報告していた（サイクル 77）

`doctor --qrels` にプレースホルダ入りの qrels を渡すと、`qrels` と `qrels_sources` が
**同じ文言で 2 行 error** になっていた。原因は `qrels_sources` が読み込み失敗をそのまま
自分のエラーとして出していたこと。

```console
# 修正前
[error] qrels: simple_queries[0].query still contains a placeholder (<FILL_QUERY>)…
[error] qrels_sources: simple_queries[0].query still contains a placeholder (<FILL_QUERY>)…

# 修正後
[error] qrels: simple_queries[0].query still contains a placeholder (<FILL_QUERY>)…
[skip] qrels_sources: skipped because the qrels file could not be read: …
```

あわせて docs の記述を直した。reference には「生成物は `doctor --qrels` を通過する」とあったが、
**素の生成物はプレースホルダを含むので意図的に error になる**（`--auto-fill` 版は通過する）。
実測で確認した:

| 生成方法 | `doctor --qrels` の qrels / qrels_sources |
| --- | --- |
| 素の `gen-qrels` | `error`（プレースホルダ） / `skip` |
| `gen-qrels --auto-fill` | `ok` / `ok` |

### 旧版 checkpoint が「壊れている」と報告されていた（サイクル 78）

サイクル 73 で `CHECKPOINT_VERSION` を 2 に上げたため、既存の checkpoint を持つ環境では
`doctor` が **`[error] checkpoint: could not be read or parsed`** を出していた。実際には
「旧形式なので次回 1 回だけ全量再投入になる」だけで、壊れてはいない。利用者は不要なファイル削除に
誘導されてしまう。

```console
# 修正前（既定環境）
error checkpoint | checkpoint exists but could not be read or parsed; ingest will fall back to a full re-ingest

# 修正後
skip  checkpoint | checkpoint was written with an older payload schema; the next ingest re-embeds once
```

`checkpoint_state` の版不一致を `Corrupt` → `Outdated` に変更（`doctor` 側は既に `Outdated` を
`skip` + 「操作不要」として扱っていた）。JSON として壊れている場合は従来どおり `error`。

| 状態 | 判定 |
| --- | --- |
| JSON でない・権限なし | `error`（ファイルを直す/消す） |
| 版が古い/新しい | `skip`（次回の ingest で自動更新） |
| 現行版 | `ok`（キー数を表示） |

回帰テスト `checkpoint_state_distinguishes_version_from_corruption` で 3 状態を固定。

### `evaluate --csv` だけ非原子的・無警告だった（サイクル 79）

サイクル 39 で「出力の原子的置換」を入れたが、`evaluate --csv` は `std::fs::write` のまま
残っていた（同じ関数内の別の分岐を見落としていた）。他の出力と同じ `render::emit_file_only`
（上書き警告 + 一時ファイル → fsync → rename）に統一した。

あわせて、CSV の親ディレクトリが無い場合は**検索を始める前に**止まるようにした（以前は
JSON を書いた後に失敗し、中途半端な成果物が残った）。

```console
$ ragcore evaluate ... --csv /tmp/nodir/x.csv
{"error":"output directory does not exist: /tmp/nodir (create it, or pass a path in an existing directory)"}
# JSON も書かれていない
$ ragcore evaluate ... --csv /tmp/x.csv   # 2 回目
[warn] overwriting existing file: /tmp/x.csv
```

CLI テスト `evaluate_csv_path_is_checked_before_searching` で「失敗時に JSON を書かない」を固定。

### `ingest --summary` の書き込みが非原子的だった（サイクル 80）

`fs::write` が 1 箇所残っていた（`write_run_summary`）。他と同じ原子的置換に統一したが、
置き換えただけだと**親ディレクトリの自動作成が失われる**退行になることに気付いた
（`ingest --summary out/run.json` が CI で通らなくなる）。自動作成は残し、書き込みだけ原子的にした。

```console
$ ragcore ingest --corpus-dir /tmp/cksmall --summary /tmp/nodir3/s.json
exit=0, /tmp/nodir3/s.json が生成され、JSON として妥当
```

これでユーザー向けファイル出力はすべて `temp → flush → fsync → rename` になった
（`--output` / `--csv` / `--summary` / `doctor --output` / checkpoint / journal）。
差分を入れるたびに「既存の挙動を壊していないか」を確認する必要がある、という典型例。

### 出力先ディレクトリの扱いがコマンド間でばらばらだった（サイクル 81）

| コマンド | 親が無いときの挙動 | エラーの文面 |
| --- | --- | --- |
| `stats --output` | **エラー** | `failed to write …: No such file or directory`（OS の文面そのまま） |
| `config` / `query` / `compare` / `doctor` / `evaluate` / `gen-qrels` | エラー | `output directory does not exist: … (create it, …)` |
| `ingest --summary` | **自動作成して成功** | — |

3 通りに分かれていたので、すべて「明示エラー + 統一メッセージ + 走査前の検査」に揃えた。

```console
$ ragcore ingest --corpus-dir /tmp/prunebig --summary /tmp/par4/s.json
{"error":"output directory does not exist: /tmp/par4 (create it, or pass a path in an existing directory)"}
real 0m0.002s      # 41k チャンクを処理せずに止まる
```

`stats` は OS のエラーを垂れ流していたので `emit_file_only` に寄せ、上書き警告も出るようにした。
`ingest --summary` は**自動作成をやめた**（サイクル 80 で「自動作成を維持」と書いたが、他と
揃える方を優先した。利用者が明示的にディレクトリを用意する契約に統一）。

`docs/reference.md` に「出力先の扱い」節を追加し、4 つの規則（親なしはエラー / 走査前検査 /
上書き警告 / 原子的置換）と例外（checkpoint・journal は自動作成）を明記。

### テスト同士が一時ディレクトリ名で衝突（サイクル 81 の追補）

`ingest --summary` の早期検査テストを追加した際、既存テストと同じ `temp_dir("ingest-summary")` を
使ってしまい、並列実行で互いのファイルを消し合って既存テストが FAILED になった。

```text
test ingest_summary_reports_embedded_and_skipped ... FAILED
```

名前を `ingest-summary-missing-dir` に変えて解決。`temp_dir()` は**プロセス ID のみ**で名前を
分けるため、テストごとに一意な名前にする必要がある（`rustfmt` もテスト並列も通るが、
実行順で落ちる再現しにくい失敗になる）。

### 一時ディレクトリ名の衝突を構造的に防ぐ（サイクル 82）

サイクル 81 でテスト同士が同じ `temp_dir("ingest-summary")` を使って落ちた。現状の重複は
0 件だった（全 48 テストの名前を確認）が、**名前を一意にする仕組みが無い**ので再発しうる。

`tests/cli.rs` の `temp_dir()` と `src/evaluate.rs` の `temp_path()` に**呼び出しごとの連番**を
足して、同じ名前を渡しても別ディレクトリになるようにした。

```rust
static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
let unique = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
```

検証: わざと衝突する名前へ戻して `cargo test --test cli` を実行 → **48 件すべて成功**（以前は
既存テストが FAILED になった）。一意化が効いていることを確認して元に戻した。

### リリースビルドの設定が無かった（サイクル 83）

`[profile.release]` が未設定だったので、`lto = "thin"` / `codegen-units = 1` / `strip = true` を足した。

| 項目 | 設定前 | 設定後 |
| --- | --- | --- |
| バイナリサイズ | 6.53 MB | 5.00 MB（−23%） |
| 41k チャンク `--recreate` | 19.5 秒 | 19.2 秒 |
| クリーンビルド | 約 10 秒 | 約 40 秒 |

速度はほぼ同じでサイズだけが下がった（計測は同一マシン・同一コーパスで 2 回ずつ）。
`panic = "abort"` は入れていない（テストが unwind を必要とするため）。

あわせて確認したこと:

- 依存 9 クレートはすべて使用されている（`serde` / `serde_json` / `reqwest` / `clap` / `sha2` / `blake2` / `url` / `time`）
- `cargo audit` は 164 クレートを走査して**脆弱性 0 件**
- 重複依存は `base64`（0.22 / 0.23）の 1 組だけで、どちらも reqwest の推移的依存
- `LICENSE`（AGPL-3.0-or-later）と `Cargo.toml` の `license` が一致

### 出力先の統一をテストで固定し、`stats` の順序も直した（サイクル 84）

サイクル 81 で出力先の扱いを揃えたが、**機械的な保証が無かった**。6 コマンド
（`stats` / `config` / `doctor` / `query` / `ingest --summary` / `evaluate`）を回して
「親が無ければ exit 1 + 同じ文言 + ディレクトリを作らない」を検証するテスト
`all_output_flags_reject_missing_parent_directories` を追加した。

テストを書いたことで `stats` の問題が見つかった: Qdrant 接続を**出力先より先に**試していたため、
接続できない環境では「出力先が無い」ではなく「接続失敗」が返っていた。接続より先に検査するよう
順序を直した（他のコマンドと揃う）。

あわせて docs の `--summary` 行に残っていた「親ディレクトリは自動作成」という**古い記述**を修正
（サイクル 81 で自動作成を廃止したのに、行が二重に存在していて片方だけ直していた）。

### `--format` / `--mode` の許容値ドリフト検出を追加（サイクル 85）

不正値を渡すと `unknown --format 'x'; use text | json | jsonl | ...` の形で許容値が返るので、
それを docs/reference.md と突き合わせる検査を `verify-cli-docs.sh` に足した。

作る過程で 3 回空振りした。原因はすべて**検査側**:

1. docs を消しても README の言及で通っていた → 正本を `docs/reference.md` のみに限定
2. `query` は位置引数が無いと「question is required」で先に止まる → コマンド別のダミー引数を渡す
3. 検証に使った改変が `jsonl` → `jsonline` で、**部分文字列として残っていた** → `tsv` → `tsx` に変えて再確認

最終確認:

```console
$ # docs から tsv を消す
verify-cli-docs: docs に無い許容値: query --format tsv
$ # 復元
verify-cli-docs: ok (41 flags, 9 subcommands)
```

### 検査の検出力を CI で自動実証（サイクル 86）

「検査を入れたが効いていない」を 3 回経験したので、検出力の確認自体を自動化した。

`scripts/verify-checks.sh`: docs をわざと壊した**一時コピー**で各検査を走らせ、失敗を確認する。
ワークツリーは変更しない（`DOCS=` 環境変数でパスを差し替える）。

```console
$ bash scripts/verify-checks.sh
[ok] verify-cli-docs (ghost flag): 検出した
[ok] verify-env-docs (ghost env var): 検出した
[ok] verify-docs-surface (removed doctor check): 検出した
[ok] verify-cli-docs (clean): 正常な docs で成功
[ok] verify-env-docs (clean): 正常な docs で成功
[ok] verify-docs-surface (clean): 正常な docs で成功
```

「壊れたら失敗する」だけでなく「正常なら成功する」も確認している（常時失敗する壊れ方を
見逃さないため）。`ci-smoke` と `verify-all` の両方から呼ぶので、`gates` ジョブで毎回走る。

作る過程で shellcheck の SC2016（シェル展開しない文字列）が 2 件出たので、バッククォートを
含む行はヒアドキュメントに変えて 0 件に保っている。

### CI だけ落ちた（3 回目）: release バイナリ前提（サイクル 86 の追補）

`verify-checks.sh` を CI に組み込んだら `gates` が落ちた。

```text
[NG] verify-cli-docs (clean): 正常な docs なのに失敗した
verify-checks: NG
```

原因は `verify-cli-docs.sh` の既定 `BIN` が **release** で、CI の `gates` は debug しか
ビルドしないこと。サイクル 66・67 と**同じ罠を 3 回目**。

- `verify-checks.sh` 側で debug → release の順に解決
- `ci-smoke.sh` から `BIN="$BIN"` を明示的に渡す

release バイナリを一時退避した状態（debug のみ）で 6 項目すべて ok になることを確認した。
スクリプトからバイナリを呼ぶときは呼び出し元から受け取る、をさらに徹底する。

### `BIN` 解決を共通ライブラリに集約（サイクル 87）

「release を既定にして CI（debug のみ）で落ちる」を 3 回繰り返したので、解決処理を
`scripts/lib-bin.sh` の `resolve_ragcore_bin` に集約した。

```bash
# shellcheck source=scripts/lib-bin.sh
. "$REPO_ROOT/scripts/lib-bin.sh"
resolve_ragcore_bin "$REPO_ROOT"     # BIN 未指定なら debug → release の順
```

移行したスクリプト: `ci-smoke.sh` / `verify-checks.sh` / `verify-oracles.sh`。
`bench-scale.sh` だけは**意図的に release 固定**（debug の計測値は意味がない）なので、
理由と案内文をコメント・エラーメッセージに明記した。

release バイナリを退避した「debug のみ」の状態で `ci-smoke`（11 項目）が通ることを再確認。

### バイナリ解決の規約を静的検査で強制（サイクル 88）

`lib-bin.sh` への集約だけでは「新しいスクリプトが release 固定で書かれる」のを防げないので、
規約違反を検出する `scripts/verify-script-paths.sh` を追加した。

規則: `$BIN` を使うスクリプトは **(1) `scripts/lib-bin.sh` を source** するか、
**(2) 先頭 20 行に `# release-only: 理由`** を書く。

```console
$ bash scripts/verify-script-paths.sh
verify-script-paths: ok (8 scripts)

$ # 違反スクリプトを置くと
verify-script-paths: バイナリ解決の規約違反（lib-bin.sh を source するか `# release-only:` で理由を書く）: scripts/tmp-violation.sh
```

これに合わせて `verify-cli-docs.sh` と `verify-all.sh` も `lib-bin.sh` 経由に移行し、
`e2e-local.sh`（debug を明示ビルド）と `bench-scale.sh`（release 必須）は理由を宣言した。
`ci-smoke` と `verify-all` の両方から走る。

### docs の「成果物キー」記述が実装より古かった（サイクル 89）

「現行 `evaluate` の成果物には … を記録する。`corpus_sha256`・**`repeat`**・回答・レイテンシ・usage は
記録しない」とあったが、実装は `repeat` も `latency_stats` も `usage` も記録している。

実測したトップレベル 21 キー:

```text
chat_model chunk_overlap chunk_size collection embed_model generated_at heldout
latency_stats modes qrels_label qrels_schema_version repeat rerank_max_docs
rerank_prompt_style results schema_version summary tool_version top_k
truncated_queries vector_size
```

`summary` は `heldout_ndcg_rates` / `heldout_recall_rates` / `latency_stats` / `recall_rates` / `usage`。
docs をこの実態に合わせ、記録しないもの（`corpus_sha256`・回答本文）だけを残した。

あわせて `gen-qrels --heldout-limit` と `evaluate --repeat` の端を確認:
`0` はどちらも validation エラー（`must be positive` / `must be between 1 and 100`）、
上限超えは「あるだけ生成」（コーパス 6 件で `--heldout-limit 999` → 6 件）。

### 成果物キーの docs ドリフトをテストで防ぐ（サイクル 89）

`evaluate` の成果物キー集合を固定するテスト `artifact_key_set_is_documented` に、
**docs/reference.md に全キーの記載があるか**の検査を追加した（キーを足したら docs も更新する
ことを機械的に強制する）。

検証で**同じ罠を 2 回**踏んだので記録しておく。キーを消すつもりで
`qrels_schema_version` → `qrels_schema_versionX` と置換したが、**元の文字列を部分文字列として
含む**ため `docs.contains(key)` が真になり検出できなかった（サイクル 85 の `jsonl` → `jsonline` と
同じ失敗）。`REMOVED_KEY_XYZ` のような**完全に別の語**に置き換えて、ようやく検出を確認した。

```console
$ # 完全置換した場合
test evaluate::tests::artifact_key_set_is_documented ... FAILED
docs/reference.md に `qrels_schema_version` の記載がありません（成果物のキーを追加したら docs も更新すること）
```

**mutation は「元の文字列を含まない値」に置き換える**のが原則。

### `query` 成果物キーも docs とテストで固定（サイクル 90）

`evaluate` は成果物キーを docs と突き合わせるテストがあったが、`query` は e2e で
**ハードコードした期待値**と比べているだけで、docs との一致は見ていなかった。

`query --input saved.json` は Qdrant 不要で保存済み成果物を再整形するので、CI でもそのまま
検査できる。CLI テスト `query_output_keys_are_documented` を追加:

- トップレベル 3 キー（`hits` / `mode` / `truncated`）
- hit 10 キー（`base_score` / `final_score` / `heading` / `id` / `llm_score` / `modified` /
  `reranked_by_llm` / `score` / `source` / `text`）
- すべてが `docs/reference.md` に載っていること

検証（docs から `reranked_by_llm` を**完全に別の語**へ置換）:

```console
test query_output_keys_are_documented ... FAILED
docs/reference.md に `reranked_by_llm` の記載がありません
```

なお生文字列で `heading":"# A"` を書くと `"#` が終端と解釈されてコンパイルできないため、
`r##"..."##` にする必要があった（初学者が踏みやすい罠）。

### `compare --format json` のキーが完全に未記載だった（サイクル 91）

`query` / `evaluate` / `stats` / `config` / `doctor` の JSON は docs にあるが、
**`compare --format json` のスキーマだけ何も書かれていなかった**（`rows` も `recall_delta` も
docs に 0 回）。

実測した形:

```json
{"rows":[{"mode":"keyword","left_recall":1.0,"right_recall":0.8,
          "recall_delta":-0.2,"left_ndcg":0.769,"right_ndcg":0.700,"ndcg_delta":-0.069}]}
```

docs に追記（`null` になる場合と CSV 列順も明記）し、CLI テスト
`compare_output_keys_are_documented` でキー集合 + docs 記載を固定した。
docs から `recall_delta` を消すと FAILED することを確認。

これで「JSON を返すコマンド」の成果物契約がすべて docs とテストで結び付いた:

| コマンド | トップレベル | 行/hit |
| --- | --- | --- |
| `query` | 12 | 10 |
| `evaluate` | 21 | 12 |
| `compare` | 1 | 7 |
| `stats` / `config` / `doctor` | CLI テストで固定済み | — |

### 複数モード JSON の docs が実装と違っていた（サイクル 92）

docs の例は `{"mode","hits","error"}` と書かれていたが、実際は:

| 階層 | キー |
| --- | --- |
| トップレベル | `answer` / `answer_error` / `any_truncated` / `degraded` / `meta` / `modes` / `question`（7） |
| `modes[]` | `degraded` / `errors`（**複数形・配列**）/ `hits` / `mode` / `truncated` / `usage`（6） |
| `meta` | `collection` / `modes` / `tool` / `version`（4） |

docs の例を実態に直し、`e2e-local.sh` に複数モードのキー一致検査を追加した
（期待リストから `any_truncated` を落とすと exit 1 になることを確認）。

これで `query` の 3 形態（単一モード / hits / 複数モード）すべてがキー検査の対象になった。

### フィルタ境界の仕様をテストで固定（サイクル 93）

docs の言い回しが「等値を含む」か「含まない」かは off-by-one の温床なので、実測して
テストに固定した（`--input` 経由なので Qdrant 不要）。

| 指定 | 実測 | docs |
| --- | --- | --- |
| `--min-score 0.4`（score 0.5/0.4/0.3） | 0.5 と 0.4 が残る | 「この値**未満**を捨てる」→ 等値は残る（一致） |
| `--modified-after 2026-01-02` | 01-02 と 01-03 | 「その日**以降**」→ 等値含む（一致） |
| `--modified-before 2026-01-02` | 01-01 と 01-02 | 「その日**以前**」→ 等値含む（一致） |
| after と before を同じ日に | その日の 1 件だけ | 両端含む区間（一致） |
| `--top-k 0` | `--top-k must be between 1 and 1000` | 範囲外はエラー（一致） |

テスト名 `query_input_filter_boundaries_are_inclusive`。docs の表現を変えるときはこのテストも
見直すこと（表現と実装が同時に動く唯一の場所）。

### `RAG_CHUNK_SIZE` が黙って無視されていた（サイクル 94）

`CHUNK_SIZE` / `CHUNK_OVERLAP` だけは歴史的に **`RAG_` 接頭辞なし**が正しい名前で、docs もそう
書いてある。ところが他の 45 変数はすべて `RAG_` つきなので、利用者は `RAG_CHUNK_SIZE=600` と
書きがちで、その場合**エラーにもならず既定 800 のまま**動いていた（実測で確認）。

```console
$ RAG_CHUNK_SIZE=600 ragcore config --format json | jq .chunk_size
800          # 修正前: 黙って無視
600          # 修正後: 別名として受理
$ RAG_CHUNK_SIZE=600 CHUNK_SIZE=700 ragcore config | …   # 別名を優先 → 600
```

- `env_usize_with_alias(name, alias, default)` を追加し、`RAG_CHUNK_SIZE` / `RAG_CHUNK_OVERLAP` を受理
- 両方設定された場合は**接頭辞あり（別名）を優先**
- 検証（`CHUNK_OVERLAP < CHUNK_SIZE` など）は別名経由でも効く

docs の表を「`CHUNK_SIZE` / `RAG_CHUNK_SIZE`」と併記する形に更新し、`verify-env-docs.sh` が
`env_*_with_alias("A", "B", …)` の両方の名前を検査対象にするよう修正（47 → **49 vars**）。
テスト `chunk_size_accepts_rag_prefixed_alias` で既定・接頭辞なし・別名優先を固定。

### 接頭辞なしの 7 変数すべてに `RAG_` 別名を用意（サイクル 95）

サイクル 94 で `RAG_CHUNK_SIZE` だけ直したが、同じ罠は**接頭辞なしの全変数**にあった:

`CHUNK_SIZE` / `CHUNK_OVERLAP` / `CHAT_MODEL` / `EMBED_MODEL` / `LLAMA_CHAT_URL` /
`LLAMA_TIMEOUT` / `QDRANT_TIMEOUT`

個別対応ではなく、共通ヘルパ `prefixed_alias()` で **`RAG_{name}` を自動的に別名として受理**する
形にした（`env_str` / `env_usize` / `env_f64` の入口で解決、別名を優先）。認証（`OPENCODE_*`）と
接続先（`QDRANT_URL` / `LLAMA_SERVER_URL`）は外部契約の名前なので対象外。

```console
RAG_CHAT_MODEL=rag-chat  ragcore config → chat_model=rag-chat
RAG_EMBED_MODEL=rag-emb  ragcore config → embed_model=rag-emb
RAG_QDRANT_TIMEOUT=42    ragcore config → qdrant_timeout_secs=42.0
RAG_CHUNK_SIZE=600       ragcore config → chunk_size=600
RAG_OPENCODE_GO_API_KEY=… → 認証キーには反映されない（意図どおり）
```

`verify-env-docs.sh` を拡張し、接頭辞なし変数には**別名も docs に必要**という規則を追加
（47 → **54 vars**）。`RAG_` だけの記述（「`RAG_` つき」）を変数名と誤認しないよう除外も入れた。
テスト `unprefixed_settings_accept_rag_alias` で 3 変数の別名反映と、認証キーが別名を受け付けない
ことを固定。

### 環境変数を触るテストが並列で競合（サイクル 95 の追補）

別名のテストを追加したら、他のテストと**同時に環境変数を書き換えて**落ちた:

```text
test config::tests::unprefixed_settings_accept_rag_alias ... FAILED
config: "RAG_INGEST_PRUNE must be one of 0/1/false/true/no/off/on"
```

環境変数はプロセス全体で共有されるため、`Config::from_env()` を組み立てるテストは並列実行で
互いの値を壊す。`static ENV_LOCK: Mutex<()>` を置いて直列化し、サイクル 94 で追加した
ロックなしのテスト（`chunk_size_accepts_rag_prefixed_alias`）は新しいテストと重複するので削除した。

3 回連続で `263 passed` を確認。`static Mutex::new(())` は const 初期化なので `OnceLock` は不要。

### ロック競合が `validation` / 再試行不可になっていた（サイクル 96）

同じコレクションに 2 つの `ingest` を走らせると、後発は正しく拒否されるが:

```json
{"error":"another ingest seems to be running for collection 'x' …",
 "error_code":"validation","retryable":false}
```

「待てば通る」状況なのに **再試行不可**と分類されていた。スクリプトが `retryable` を見て
リトライ可否を決める設計なので、これは実害がある。

- `ErrorKind::Busy`（`error_code: busy`、`retryable: true`）を追加
- `already exists; pass --force`（`init` / `gen-qrels`）は `validation` に分類されるよう
  パターンを追加（従来は `unknown`）

```console
$ # 別プロセス実行中
code: busy | retryable: True
```

`verify-docs-surface` が `busy` の未記載を検出したので docs の分類表にも追記（7 error codes）。
テスト `classify_already_exists_as_validation` で「already exists → validation」
「another ingest → busy かつ retryable」を固定。

### 入力起因の失敗が `unknown` に落ちていた（サイクル 97）

主要なエラー経路を一通り叩いて分類を確認したところ、3 件が `unknown`（再試行不可）だった。

| 状況 | 修正前 | 修正後 |
| --- | --- | --- |
| `--input` に JSON でないファイル | `unknown` | `validation` |
| 埋め込み次元の不一致（日本語メッセージ） | `unknown` | `validation` |
| stdin op モードの `unknown op: nope` | `unknown` | `validation` |

分類パターンは英語前提だったため、**日本語で返しているメッセージ**（`次元が一致しません`）が
素通りしていた。`is not valid json` / `unknown op` / `次元が一致しません` を追加し、
テスト `classify_user_input_failures_as_validation` で固定。

これで「利用者が直せる失敗」はすべて `validation` に揃い、`unknown` は「分類できない想定外」だけに
絞られた（docs の分類表も更新）。

### `errors[]` の契約をテストで固定（サイクル 98）

部分失敗（埋め込みサーバ停止中の `--mode hybrid`）を実測すると、docs どおりの形だった:

```json
{"degraded": true, "hits": 10,
 "errors": [{"stage":"dense","mode":"hybrid","type":"Error",
             "message":"llama-server への接続に失敗しました (<masked>)",
             "error_code":"connection","retryable":true,"attempts":0}]}
```

`message` はマスク境界を通っており URL が `<masked>` に置き換わっている（秘密漏えい防止が効いている）。
この 7 キー（`attempts` / `error_code` / `message` / `mode` / `retryable` / `stage` / `type`）と
`connection` / `retryable: true` の分類、docs への記載をテスト
`search_error_row_matches_documented_schema` で固定した。

### 複数モードで 1 つ失敗すると全体が止まっていた（サイクル 99）

`--mode keyword,dense` で埋め込みサーバが落ちていると、keyword は検索できるのに**コマンド全体が
エラー**になっていた。docs は `modes[].degraded` / `modes[].errors` を用意しており、
「モード単位で失敗を報告する」設計と矛盾していた。

修正後:

```console
$ LLAMA_SERVER_URL=http://127.0.0.1:9 ragcore query Rust --mode keyword,dense --no-answer --format json
exit=0
degraded: True
  keyword hits: 10  degraded: False  errors: 0
  dense   hits: 0   degraded: True   errors: 1
```

- 1 つでも成功すれば終了コード 0、失敗モードは `hits: []` / `degraded: true` / `errors` 1 件
- **全モードが失敗**したときだけエラー JSON + 終了コード 1
- `hybrid` は元々 dense 失敗を keyword へフォールバックする（`degraded: true`）ので挙動は不変

docs に上記の規則を明記し、`e2e-local.sh` に検査を追加（`LLAMA_SERVER_URL` を死んだポートへ
向けて「keyword の結果が残り、dense は degraded + errors 1 件」を確認）。

なお検査を追加した直後に e2e が落ちたが、原因は**debug バイナリが古かった**こと
（e2e は debug を使う／release だけ再ビルドしていた）。`cargo build` して再実行したら通った。

### 劣化した評価が「満点」に見えていた（サイクル 100）

埋め込みサーバが落ちている状態で `evaluate --mode hybrid` を実行すると、dense 経路は失敗して
keyword だけで採点されるのに、出力は:

```console
$ ragcore evaluate --qrels qrels.json --mode hybrid --output eval.json
hybrid: recall 1.000, nDCG@10 0.769      # 劣化していることが分からない
```

stderr には per-query の警告が出るが、要約行と成果物だけを見ると気付けない。

- 成果物に `degraded_queries`（`error` が空でない行数）を追加（21 → **22 キー**）
- 0 より大きければ stderr に「N 件の行で検索経路の一部が失敗しました」と出す
- docs に意味を明記（`truncated_queries` と対になる指標）

```console
$ # 修正後
[warn] 12 件の行で検索経路の一部が失敗しました（その行の指標は残った経路だけで計算されています）
degraded_queries: 12
```

テスト `artifact_counts_degraded_queries` で「null と空文字は数えない」ことも固定。

#### 補足: キー固定テストが新しいキーを検出した

`degraded_queries` を足した直後、`artifact_key_set_is_documented` が FAILED になった
（期待リストが 21 キーのままだった）。**テストが設計どおり機能した**例なので記録しておく。
期待リストに 1 行足すだけで通り、docs の記載チェックも同時に走る。

### 劣化した成果物との比較が「回帰」と判定されていた（サイクル 101）

`evaluate` で `degraded_queries: 12` の成果物（dense が落ちて keyword だけで採点）と正常な成果物を
`compare` したところ、条件不一致の警告もなく回帰と判定された:

```console
$ ragcore compare --left degraded.json --right clean.json
hybrid: recall +0.000 (1.000 -> 1.000), nDCG@10 -0.181 (0.769 -> 0.587)
{"error":"regression detected: … nDCG@10 -0.181 (limit -0.050)","error_code":"unknown"}
```

差分の原因は「劣化」であって能力差ではないのに、`--max-ndcg-drop` のゲートを誤って発火させる。
サイクル 49 で `qrels_label` / `collection` / `corpus_sha256` を比較不能条件にしたのと同じ考えで、
`degraded_queries` の不一致を追加した:

```console
[warn] 比較対象の条件が揃っていません: degraded_queries (12 vs 0)。指標の差分は意味を持ちません
```

- 古い成果物（キーが無い）は 0 として扱い、誤って咎めない
- 両方とも同じ件数だけ劣化している場合は警告しない（同条件）
- テスト `incomparable_artifacts_report_degraded_queries` で 3 ケースを固定

### `truncated_queries` も比較不能条件に追加（サイクル 102）

サイクル 101 で `degraded_queries` を比較不能条件に入れたが、同じ性質の `truncated_queries`
（走査打ち切りの行数）が漏れていた。打ち切られた成果物は候補集合が不完全なまま採点されるので、
正常な成果物との差分は能力差ではない。

```rust
for field in ["degraded_queries", "truncated_queries"] {
    // 件数が違えば「比較不能」として警告する
}
```

テスト `incomparable_artifacts_report_truncated_queries` を追加（同条件なら警告しないことも確認）。
docs の比較不能条件の箇条書きも更新。

なお最初のパッチは**置換文字列が一致せず無言で失敗**し、テストが `reasons: []` で落ちて気付いた。
`str.replace` を使う編集では、置換後にファイルを読んで反映を確認する必要がある。

### docs の記述 2 件が実装とずれていた（サイクル 103）

README のクイックスタートを逐語実行して動作を確認したうえで、docs の記述を実装と突き合わせた。

1. **`summary` は空オブジェクト**と書かれていたが、実際は `recall_rates` / `heldout_recall_rates` /
   `heldout_ndcg_rates` / `latency_stats` / `usage` が入る（旧 Python 時代の記述が残っていた）。
2. **text 形式の `> degraded:` 行**は docs にあったが、実装は**複数モードでしか出していなかった**。
   単一モードの text 出力にも追加した（JSON は `errors` を持つが、既定形式は text なので
   劣化が画面から分からないのは実害がある）。

```console
$ ragcore query Rust --mode hybrid --no-answer --format text   # 埋め込み停止中
> degraded: some search paths failed (see errors in --format json)
```

正常時は出ないこと（`grep -c` で 0）も確認。クイックスタート（init → source → doctor →
dry-run → ingest → query → gen-qrels → evaluate）は README の記載どおり動作した。

### `--questions-file` が 1 件の失敗で全部を失っていた（サイクル 104）

複数モードでは per-mode の失敗を報告するよう直した（サイクル 99）が、**バッチ経路**
（`--questions-file`）は最初の失敗で即中断し、**出力ゼロ**で終わっていた。

```console
$ # keyword,dense / 埋め込みサーバ停止中
修正前: exit=1, stdout=0 行
修正後: exit=1, stdout=14 行（keyword の結果）+ stderr に失敗の理由
```

- 質問・モード単位で失敗を記録して続行し、成功分を JSONL に書いてから終了コード 1
- **全件失敗**したときは出力なしでエラー（従来と同じ）
- 失敗理由は stderr に `[warn] <質問> (<モード>) failed: ...`（マスク済み）

docs の `--questions-file` の行に挙動を明記し、CLI テスト
`questions_file_keeps_partial_output_on_mode_failure` を追加（Qdrant 不在で全件失敗する
ケースでも、クラッシュせず 1 で終わり理由が出ることを確認）。

### 環境変数がテストに漏れて落ちる（サイクル 105）

`source .env` した状態で `cargo test` すると `ingest_dry_run_does_not_require_existing_collection`
が落ちた。原因は 2 つ:

1. **`RAG_INGEST_PRUNE=0` が漏れていた** — dry-run は prune 有効時だけコレクション一覧を取りに行くため、
   prune 無効だと Qdrant 不在でも成功する（テストの前提が崩れる）。
2. **既定ポート 8090 で本物の llama-server が動いていた** — テストは「埋め込み先が無い」前提だったが、
   実際は埋め込みが成功していた。

対策:

- `tests/cli.rs` に `bin_command()` を追加し、設定系の環境変数（`RAG_*` / `QDRANT_URL` /
  `LLAMA_*` / `CHUNK_*` / `OPENCODE_*` など 27 個）を明示的に落としてから実行（62 箇所を置換）
- 埋め込み先を前提にするテストは `LLAMA_SERVER_URL=http://127.0.0.1:9` を明示

**やらかし**: `Command::new(bin())` の一括置換がヘルパ自身にも当たり、`bin_command()` が
自分を呼ぶ無限再帰になって CLI テストが `stack overflow` で SIGABRT した。ヘルパ内だけ戻して解決。

`source .env` 後でも `267 / 46 / 53` すべて成功することを確認。

### `ingest --dry-run` の時間見積りが 54 倍ずれていた（サイクル 105）

41,311 チャンクで `est_time~775s`（300ms/バッチ仮定）と表示されるが、実測は **14.3 秒**。
ローカルの llama-server やスタブでは 1 バッチ数 ms なので、単一値の見積りは「そんなにかかるのか」と
誤解させる。

`est_time~52s..775s (assumes 20-300ms/batch; local llama-server is fast, cloud is slow.
not a measurement)` と**幅**で示すようにした（下限 20ms、上限 300ms）。

### `doctor` の未使用コレクション一覧が 1 行 1,092 文字になっていた（サイクル 106）

テストで作ったコレクションが 73 個あり、`collections` 検査の 1 行が 1,092 文字に膨れていた
（端末では折り返して読みにくく、JSON でも同じ）。

先頭 10 件 + `(+62 more)` に制限した（1,092 → 185 文字）。総数は括弧内に出すので、
「いくつ余っているか」は分かる。docs の検査表にも記載。

### `--recreate` のメモリが 420 MB だった（サイクル 107）

41,311 チャンク・8 次元で測ると、通常の `ingest` は **29 MB**、`--recreate` は **420 MB**。
昇格段階で `scrolled.points.clone()` しており、コーパス全体が二重にメモリへ載っていた。

```rust
// 修正前: 全 point を clone（= 2 倍のメモリ）
let promoted = scrolled.points.clone();

// 修正後: ID だけ先に控え、本体は move して使う
let mut promoted = scrolled.points;
let promoted_ids: Vec<u64> = ...;
// upsert 後に本体を解放
promoted = Vec::new();
```

実測: **420 MB → 206 MB**（−51%）。点数は 41,311 で不変、所要時間も 40 秒前後で変わらず。

残る 206 MB は「全 point を読み戻して検証してから上書きする」設計によるもので、`--recreate` は
コーパス規模に比例する。docs の ingest 節に、通常 29 MB / recreate 206 MB の実測と注意を書いた。

### 走査上限のエラーが `unknown` に分類されていた（サイクル 108）

`RAG_SCAN_MAX_FILES` / `RAG_SCAN_MAX_DEPTH` に達したときのエラーは、環境変数を上げれば直る
**利用者が解決できる設定エラー**だが、`error_code` は `unknown` / `retryable: false` だった。

```console
$ RAG_SCAN_MAX_FILES=1 ragcore ingest --dry-run --corpus-dir …
{"error":"Markdown 走査の上限件数に到達しました（1 件）: RAG_SCAN_MAX_FILES で引き上げられます",
 "error_code":"validation"}      # 修正後
```

`走査の上限件数に到達` / `走査の上限深さに到達` を分類パターンに追加（日本語メッセージのため
英語パターンでは拾えていなかった）。テスト `classify_scan_limits_as_validation` で固定し、
docs の分類表にも追記。

あわせて `__staging` 予約名の拒否（`RAG_COLLECTION must not end with '__staging'`）と
`RAG_SCAN_EXCLUDE` の除外動作も実測し、docs どおりであることを確認した。

### 日本語の「応答不正」系が全部 `unknown` だった（サイクル 109）

`gate::classify_error_message` の対象メッセージを機械的に洗い出したところ、日本語で返している
9 件がすべて `unknown`（再試行不可）だった:

| メッセージ | 修正後の分類 |
| --- | --- |
| `embeddings レスポンスに data がありません` | `invalid_response`（retryable） |
| `llama-server の応答を解析できませんでした` | `invalid_response` |
| `Qdrant points 応答を解析できませんでした` | `invalid_response` |
| `Qdrant count 応答を解析できませんでした` | `invalid_response` |
| `chat 応答の content を取得できませんでした` | `invalid_response` |
| `Qdrant クライアントを構築できません（QDRANT_URL…）` | `validation` |
| `paths の各要素には content（または text）が必要です` | `validation` |

`解析できませんでした` / `レスポンスに data がありません` / `content を取得できませんでした` を
invalid_response に、`クライアントを構築できません` / `が必要です` を validation に追加した。

分類の可否は**実際に分類関数へ通して確認**した（一時テストで 9 件の結果を印字し、すべて Unknown
だったことを確認してから修正）。テスト `classify_japanese_response_and_input_failures` で固定。

残る `Qdrant count が大きすぎます` は u64 範囲外という内部異常なので `unknown` のままにした
（`usize` に収まらない点数のコレクションは現実的でなく、利用者の操作で直せる種類ではない）。

### 分類漏れを機械検出するテストを追加（サイクル 110）

日本語メッセージの分類漏れを 4 回繰り返したので、`tests/error_messages.rs` を追加した。
`ragcore/src/*.rs` の文字列リテラルを走査し、日本語かつエラーらしい語（`できません` / `失敗` /
`が必要です` / `がありません` / `到達しました` / `大きすぎ` / `不一致`）を含むものを
`classify_error_message` に通して、`Unknown` になるものを失敗させる。

対象外は明示:

- `Qdrant count が大きすぎます`（u64 範囲外＝利用者が直せない）
- `再作成中に失敗しました`（原因は別途 stderr に出る総括文）
- `Qdrant {context} に失敗: HTTP {status}` などのテンプレート（実値に置換されるとstatus パターンで分類される）
- `[warn]` 行・`docs/reference.md` を含むテスト用文言・回答生成失敗時の代替本文

このテストで新たに 7 件の未分類メッセージが見つかり、分類を追加した:
`応答の読み取りに失敗` / `応答の JSON 解析に失敗` / `embedding を取得できませんでした` →
`invalid_response`、`チャンク化に失敗` / `ディレクトリ走査に失敗` / `ファイルの読み取りに失敗` /
`ファイル種別の判定に失敗` → `validation`、`送信に失敗しました` → `connection`。

**検査自身のバグを 2 つ潰した**: 文字リテラル `'"'` の扱いがなく後続を飲み込んでいたこと、
英語コメントのアポストロフィ（`it's`）を文字リテラルと誤認していたこと。最終的に
「未分類の新しい失敗です」を混ぜると FAILED、戻すと ok になることを確認した。

### 分類漏れ検査の対象範囲を確定（サイクル 111）

前ラウンドで追加した `tests/error_messages.rs` を英語メッセージにも広げようとしたが、
**122 件中 68 件が「エラーではない文字列」**（`skipped because config check failed` のような
状態メッセージ、`example.invalid` のようなテスト用フィクスチャ）で、機械判定に馴染まなかった。

- 対象は**日本語メッセージのみ**に限定（英語の致命的メッセージは `gate` の個別テストで固定済み）
- あわせて `#[cfg(test)]` 以降を走査対象から除外（テスト用フィクスチャの混入防止）
- 除外理由をテストの docstring に明記（後から「なぜ英語を検査しないのか」と悩まないように）

「検査を広げれば良くなる」とは限らず、**ノイズの多い検査は無効化される**という判断。

### `RAG_EVAL_REPEAT=abc` が黙って既定値になっていた（サイクル 112）

docs には「数値系 env は空文字を未設定として扱い、解釈できない値はエラーにする（既定への暗黙
フォールバックはしない）」と書いてあるが、`RAG_EVAL_REPEAT` だけは**解釈できない値を黙って 1 に
落としていた**（`Option::and_then` + `unwrap_or(1)`）。

| 値 | 修正前 | 修正後 |
| --- | --- | --- |
| 未設定 / 空文字 | 1 | 1（未設定扱い） |
| `abc` | **1（黙って既定）** | **エラー**（`RAG_EVAL_REPEAT must be a positive integer (1-100)`） |
| `0` | 1（クランプ） | 1（クランプ） |
| `999` | 100（クランプ） | 100（クランプ） |

`eval_repeat()` を `Result<usize, String>` に変更し、呼び出し側で `?` する形にした。
テスト `eval_repeat_follows_numeric_env_rules` で 5 ケースを固定（環境変数を触るので `ENV_LOCK` で直列化）。

### `RAG_QDRANT_MAX_SCROLL_PAGES` も不正値を黙って無視していた（サイクル 113）

前ラウンドで `RAG_EVAL_REPEAT` を直したので、他の env を全件監査した。数値系はほぼ
「解釈できない値はエラー」だったが、`RAG_QDRANT_MAX_SCROLL_PAGES` だけは
`.ok().and_then(parse).filter(range).unwrap_or(既定)` で**範囲外も不正値も黙って既定**だった。

「上限を上げたつもりが効いていない」事故に直結する（しかも挙動は静かに既定のまま）。

```console
$ RAG_QDRANT_MAX_SCROLL_PAGES=abc ragcore query …
{"error":"RAG_QDRANT_MAX_SCROLL_PAGES must be a non-negative integer","error_code":"validation"}
$ RAG_QDRANT_MAX_SCROLL_PAGES=0 …      → 「1〜10000」エラー
$ RAG_QDRANT_MAX_SCROLL_PAGES=        → 既定（空文字は未設定）
```

`scroll_page_limit()` を `Result<usize, String>` にして呼び出し側で `?`。テスト
`scroll_page_limit_env_rules` で 6 ケースを固定（`ENV_LOCK` で直列化）。docs にも範囲と規則を追記。

残りの直接 env 読み取り（`RAG_SCAN_MAX_FILES` / `RAG_SCAN_MAX_DEPTH` / `RAG_PRESET` /
`RAG_SCAN_EXCLUDE` / `OPENCODE_*`）は、いずれも不正値をエラーにするか未設定扱いで、
非一貫なフォールバックは無かった。

### `--modified-before` に検証が無く、非ゼロ埋め日付が黙って無視されていた（サイクル 114）

`--modified-before 2026-1-1`（ゼロ埋めなし）を渡すと、エラーにならず**フィルタも効かず**全件が
返っていた。原因は 2 つ:

1. `--modified-before` には**検証が無かった**（`--modified-after` だけ検証していた）
2. 比較が文字列の辞書順なので、`2026-1-1` は `2026-01-02` より大きいと判定され、期待と逆に通る

```console
$ ragcore query --input saved.json --modified-before 2026-1-1   # 修正前: exit 0・全件
{"error":"--modified-before must be a real date in YYYY-MM-DD form (zero-padded), got '2026-1-1'"}  # 修正後
```

両方向を同じループで検証する形にし、エラー文に「ゼロ埋め」を明記。`--input` 経路でも同じ検証が
効くこと（検証が入力分岐より前にあること）をテスト `date_filters_require_zero_padded_dates` で固定。

### 空文字のメタデータフィルタが破壊的だった（サイクル 115）

`--source-exclude ""` は**全件除外**、`--heading-contains ""` は**見出しの無い hit を除外**という
「指定なし」とは正反対の意味になっていた。シェル変数の展開ミス（`--source-exclude "$EXCLUDE"` で
未設定）で静かに全件消える事故につながる。

```console
$ ragcore query --input saved.json --source-exclude ""
{"error":"--source-exclude must not be empty; omit the flag to disable the filter"}   # 修正後
```

`--source-prefix` / `--source-exclude` / `--heading-contains` の 3 つで空文字を拒否するようにした
（「無効化したいならフラグを省く」を明示）。テスト `empty_metadata_filters_are_rejected` で固定し、
docs の各オプション行にも記載。

あわせて `--max-recall-drop` / `--max-ndcg-drop` の範囲検証（0.0〜1.0）が対称に効いていること、
`--min-score` の型検証が clap 側で効いていることも実測で確認した。

### `--input` に評価成果物を渡すと黙って素通ししていた（サイクル 116）

`query --input eval.json`（`hits` を持たない評価成果物）を渡すと、エラーにならず **評価成果物を
そのまま整形して出力**していた（`hits` が無いので空配列を挿入）。利用者は「クエリ結果を整形した」
と誤解する。

```console
$ ragcore query --input eval.json --format json   # 修正前: exit 0・評価成果物がそのまま出る
{"error":"--input expects a saved query artifact with a `hits` array; eval.json has no `hits`
 (evaluate artifacts use `results`, and compare --left/--right read those)"}   # 修正後
```

エラー文には**代わりに何を使うべきか**（`compare --left/--right` は `results` を読む）も書いた。
テスト `query_input_requires_hits_array` で固定。

あわせて `--questions-file` 経路にも日付・空フィルタ・`--top-k`・`--sort` の検証が効いていること、
`--input` 経路で `--top-k 0` がエラーになることを実測で確認した（検証の順序が分岐より前にあるため）。

### `evaluate --baseline` に query 成果物を渡すと回帰ゲートが黙って無効化されていた（サイクル 117）

`--baseline` に `hits` だけを持つ query 成果物を渡すと、エラーにならず評価が完走し、
**回帰比較は 1 行も出ないまま終了コード 0** になっていた。CI で「ベースラインと比べて退行が無いか」
を確認する用途では、これは**ゲートの無効化**と同じ。

```console
$ ragcore evaluate --qrels q.json --output out.json --baseline query-output.json   # 修正前: exit 0
{"error":"--baseline expects an evaluation artifact (with `summary` / `results`);
 query-output.json has neither (query artifacts have `hits`, not metrics)"}          # 修正後
```

- 検証は**評価を走らせる前**（`--output` と同一パスの検査の直後）に置いた。当初は後段に置いたが、
  Qdrant 不通用のテストで「検索が先に失敗して検証に到達しない」ことが分かり、順序を直した
- 既存テスト `evaluate_rejects_same_baseline_and_output` が「同一パス」のエラーを期待しているため、
  形状検査より先に同一パス検査を置く必要があった（テストが順序を守らせてくれた）

`compare` 側は元から型を検査していた（`--right has no hits array; not a query artifact`）ので、
`--baseline` だけが穴だった。

### stdin op モードの入力欠損が `unknown` だった（サイクル 118）

`echo '{"op":"recall"}' | ragcore` のような呼び出しで、必須フィールドが無いときのエラーが
`unknown`（再試行不可）になっていた。入力の誤りなので `validation` が正しい。

```console
{"op":"recall"}  -> validation | missing or invalid array field: relevant
{}               -> validation | missing "op" field; see docs/reference.md for the available ops
```

`missing`（空白付き）を分類パターンに追加（`missing or invalid …` / `missing "op" field …` の両方をカバー）。
`collection 'x' does not exist; run ingest first` も validation であることをテストで確認し、
docs の分類表にも `missing …` を追記した。

### 次元不一致が「埋め込み後」に分かっていた（サイクル 119）

既存コレクションが 8 次元で `RAG_VECTOR_SIZE=16` のとき、`--dry-run` は**何も言わず**、
本番 ingest は**埋め込みを 1 バッチ実行してから**「次元が一致しません」で失敗していた。

```console
$ RAG_VECTOR_SIZE=16 ragcore ingest --dry-run   # 修正前: 成功扱い
{"error":"collection 'empty_probe' has vector size 8 but RAG_VECTOR_SIZE is 16;
 fix RAG_VECTOR_SIZE or use --recreate to rebuild the collection"}   # 修正後
```

`QdrantClient::collection_vector_size()` を追加（`/collections/{name}` の `config.params.vectors` を
読む。名前付きベクトルにも対応）し、ingest の**埋め込みループ前**に検査する。`--recreate` は
作り直すので対象外（`--dry-run --recreate` も通る）。

なお追加したメッセージは、前ラウンドで作った `tests/error_messages.rs` に**即座に検出された**
（`Qdrant collection 情報の取得に失敗: HTTP {}` が未分類）。既存の `status_error` に寄せて解消。
検査が自分の変更を捕まえる状態になっている。

### `doctor` が実 Qdrant に対して一度も検証されていなかった（サイクル 120）

`doctor` の検査は CLI テストでは Qdrant が無いため `skip` になり、`verify-docs-surface.sh` は
ラベル文字列の存在しか見ていなかった。つまり **`qdrant` / `collection` / `embedding` が実際に
`ok` を返すかは CI で一度も確かめていなかった**。

e2e（Qdrant + スタブ埋め込みが動く環境）の ingest 直後に `doctor --format json` を実行し、
error が無いこと・3 検査が `ok` であることを確認するステップを追加した。

```console
doctor: all checks ok (qdrant/collection/embedding verified against live Qdrant)
```

検出力も確認済み: `RAG_COLLECTION=nonexistent_probe` で実行すると
`FAIL detected: doctor collection should be ok after ingest, got error` になる。

### README の環境変数表が検証対象外だった（サイクル 121）

`verify-env-docs.sh` は `docs/reference.md` と実装の双方向ドリフトを見ていたが、**README の
「主要な環境変数」表は対象外**だった。README は最初に読まれる文書なので、効かない変数が書いてあると
そのまま設定して時間を溶かす。

README の表から `RAG_*` / `QDRANT_URL` / `LLAMA_*` / `OPENCODE_*` / `CHUNK_*` を抽出し、
実装が読む集合に含まれるか検査するようにした（23 変数を確認）。

検出力も確認: README に `RAG_BOGUS_VAR` を足すと
`verify-env-docs: README にあるが実装が読まない: RAG_BOGUS_VAR` で失敗する。

### 手順書の導線が「個別コマンド 6 段」だけだった（サイクル 122）

CONTRIBUTING の「変更後の検証」は個別コマンド 6 段（fmt / test / clippy / smoke / markdownlint /
betterleaks）から始まり、**`scripts/verify-all.sh`（唯一の検証入口）への導線が下部にしかなかった**。
上から読んだ人は shellcheck・ドキュメントドリフト・e2e を飛ばす。

冒頭に「まず 1 コマンドで通すなら `bash scripts/verify-all.sh`」を追加し、個別コマンドは
「原因を切り分けたいとき用」と位置づけた。

あわせて動作確認: `release-check.sh` は未コミット変更を `[NG]` として exit 1、`audit.sh` は
exit 0（依存 164 crate をスキャン）。手順書に書かれた exit 2 の「audit 未導入」経路は未発生だが、
スクリプト内の分岐としては維持されている。

### チェックポイント書込失敗時の挙動が未記載だった（サイクル 123）

`RAG_CHECKPOINT_PATH=/proc/nope/…` のように書けない場所を指すと、ingest は
`[ingest] checkpoint write skipped: checkpoint directory create failed` を出して**成功**する
（次回は全量再取り込み）。実装としては妥当だが、docs のトラブル表に無く「失敗したのに exit 0 で
いいのか」と迷う状態だったので 1 行追加した。

あわせて確認した挙動:

- `--yes` 単独 → `[warn] --yes / --allow-empty only take effect with --recreate; ignoring them`
- `--recreate` に `--yes` 無し → `--recreate には --yes が必要です`
- 空コーパスで `--recreate` → 既存 point があれば `--allow-empty` を要求
- 旧版チェックポイント → `doctor` は `skip`（error にしない。docs どおり）
- `ingest --dry-run` の `to_prune` は実削除と一致（b.md 削除 → dry-run 1 / 実投入後 points 1）

### CLI 異常系を一括で叩く `scripts/fuzz-cli.sh` を追加（サイクル 124）

引数の誤り・壊れた入力・存在しないパスなどを 38 通り一気に通し、次の 2 点を検査する:

1. **panic しない**（終了コードが 0/1/2 のいずれか）
2. JSON エラーを返すなら `error_code` が既知の 7 種（timeout / connection / auth / busy /
   invalid_response / validation / unknown）に入っている

初回実行で **7 件が `unknown`** と判明し、いずれも利用者が直せる誤りだったので分類を追加した:

| メッセージ | 修正後 |
| --- | --- |
| `qrels has no queries: …` | validation |
| `unknown preset for init: …` | validation |
| `invalid JSON: expected ident …` | validation |
| `--baseline expects an evaluation artifact …` | validation |
| `--input expects a saved query artifact …` | validation |
| `--ngram and --no-ngram cannot be used together` | validation |
| `--questions-file always writes JSONL; do not pass --format/--json` | validation |

`ci-smoke.sh` から呼ぶので CI の `gates` ジョブで毎回走る。設計上の注意:

- `set -e` 下で `grep` の「該当なし=1」に殺されないよう `|| true` を付ける（最初これで 2 件目以降が
  実行されていなかった）
- 出力の JSON 判定は `error_code` の allowlist 方式（新しい分類を増やしたらここも更新する）

### fuzz ハーネスを形式マトリクス・env 異常値まで拡張（サイクル 125）

38 → **53 ケース**に増やした。

- `--format` の全 6 値（text / json / jsonl / markdown / csv / tsv）+ 不正値で panic しないこと
- 数値系 env 8 種に `abc` を入れて、黙って既定に落ちないこと
- `--output` にディレクトリを渡したときの挙動

**ハーネスの誤りを 1 件修正**: `RAG_SCAN_MAX_FILES` / `RAG_SCAN_MAX_DEPTH` は ingest でしか
読まないため、`query` で叩くと exit 0 が正解だった。誤ったテストは誤った安心を与えるので、
ingest 経路に付け替えた（両方 `validation` を返すことを確認）。

`--format` 全値・env 異常値はすべて期待どおり（panic なし・既知の error_code）。

### `ragcore/README.md` のモジュール表が 6 個欠けていた（サイクル 126）

`src` には 14 ファイルあるが、README のモジュール表は 8 行しかなく、`doctor.rs` / `embedder.rs` /
`fsutil.rs` / `gate.rs` / `main.rs` / `render.rs` が載っていなかった。検証コマンドも
`--locked` / `--all-targets` 抜きの古い形だった。

- 6 行を追加（役割付き）
- 検証コマンドを `scripts/verify-all.sh` 中心に書き換え、個別実行は `--locked` /
  `--all-targets` 付きで示す
- `verify-docs-surface.sh` に「`src/*.rs` がすべて README のモジュール表にあるか」の検査を追加

検出力も確認: 空の `probe_mod.rs` を置くと
`verify-docs-surface: ragcore/README.md のモジュール表に無い: probe_mod.rs` で失敗する。

副次的に確認したこと: `ragcore/README.md` の op 一覧 11 種はすべて実装済み（`unknown op` を返さない）。

### 性能表が現行実装と合っていなかった（サイクル 127）

`docs/reference.md` の性能表は「走査 4.9 秒 / 164 MB」だったが、現行実装で `~/references` を
`--dry-run` すると **27.5 秒 / 167 MB（432,139 チャンク）**。走査とチャンク化のどちらを測ったのか
条件が書かれておらず、再現できなかった。

再測定して条件を明記した:

- 走査 + チャンク化: `--dry-run --skip-unreadable` + `RAG_SCAN_MAX_FILES=30000`
  `RAG_SCAN_MAX_DEPTH=64` → 27.5 秒 / 167 MB
- `query`（41,311 points）: dense 10 ms / keyword 810 ms / hybrid 390 ms

**実測中に分かった重要な前提**: `~/references` は既定の走査上限（10,000 ファイル / 深さ 16）を
超えるうえ、`doc-specs/asciidoctor/test/fixtures/iso-8859-1.txt` のような**非 UTF-8 ファイル**が
混じるため、既定のままでは走査が fail-close で止まる。`--skip-unreadable` か `RAG_SCAN_EXCLUDE`
が必要であることを性能表の直後に書いた（README の手順どおりに `references` を丸ごと入れようとすると
必ず踏む）。

### 非 UTF-8 ファイルのエラーに回避策が書かれていなかった（サイクル 128）

`~/references` には `doc-specs/asciidoctor/test/fixtures/iso-8859-1.txt` が混じっており、
既定（fail-close）では走査全体が止まる。エラー文は「権限と文字コード（UTF-8）を確認して
直してください」としか言わず、**`--skip-unreadable` の存在を案内していなかった**。

```console
{"error":"ファイルの読み取りに失敗しました（1 件）: 権限と文字コード（UTF-8）を確認して直すか、
 読めないファイルを飛ばして続行するなら --skip-unreadable を付けて再実行してください
 [doc-specs/asciidoctor/test/fixtures/iso-8859-1.txt]"}
```

「直せない大量の外部コーパスを入れたい」場面（まさに `references` のようなケース）では、
修正ではなくスキップが正解なので、選択肢をエラー文に併記した。docs の該当行にも追記。

### 走査上限のエラーに「最大いくつまで上げられるか」が無かった（サイクル 129）

`RAG_SCAN_MAX_FILES` / `RAG_SCAN_MAX_DEPTH` の上限に当たったときのエラーは「引き上げられます」と
しか言わず、**天井（200000 / 64）が分からなかった**。10,000 → 20,000 → …と段階的に失敗を
繰り返すことになる。

```console
{"error":"Markdown 走査の上限件数に到達しました（1 件）: RAG_SCAN_MAX_FILES で引き上げられます（最大 200000）"}
{"error":"Markdown 走査の上限深さに到達しました（1 階層）: RAG_SCAN_MAX_DEPTH で引き上げられます（最大 64）"}
```

定数（`SCAN_MAX_FILES_CEILING` / `SCAN_MAX_DEPTH_CEILING`）をメッセージに埋め込んだので、
天井を変えたときに文言も自動で追従する。docs の env 表にも「エラーに最大値を併記する」旨を追加。

範囲外の指定（`0` / `200001` / `65`）が `validation` で弾かれることも実測で確認した。

### `~/references` 全体（432,139 points）を実投入して規模特性を確認（サイクル 130）

当初の目的（`$HOME/references` の RAG 化）を現行実装で通した。必要な設定は
`--skip-unreadable` + `RAG_SCAN_MAX_FILES=30000` + `RAG_SCAN_MAX_DEPTH=64`。

| 項目 | 実測 |
| --- | --- |
| 投入 | **151 秒**（約 2,860 チャンク/秒）、最大 RSS 92 MB |
| dense | 10 ms 未満・打ち切りなし |
| keyword（既定） | 0.46 秒・**打ち切りあり**（25,600 points） |
| hybrid（既定） | 0.43 秒・**打ち切りあり** |
| keyword（`RAG_QDRANT_MAX_SCROLL_PAGES=10000`） | **7.1 秒**・打ち切りなし |

**分かったこと**: 43 万 point では keyword / hybrid が「速いが不完全」か「完全だが 16 倍遅い」の
二択になる。`doctor` は `[warn] collection: … above the keyword scan limit 25600` を出し、
検索時は stderr 警告 + `truncated: true` で知らせるので、**黙って間違った結果を返すことはない**
（サイクル 55 の打ち切り検出が効いている）。

docs の性能節にこの表と「大規模では dense か分割を選ぶ」指針を追記した。

### CI が外部要因（GitHub の支払い制限）で起動しない（サイクル 130 時点）

`gh run view` の注釈:

> The job was not started because recent account payments have failed or your spending limit
> needs to be increased. Please check the 'Billing & plans' section in your settings

4 ジョブすべてが **2〜3 秒で failure**（ステップは 1 つも実行されていない）。`gh run rerun` でも
同じ。直前のラウンド（`47094870738`）は success だったので、コードの変更ではなく**アカウント側**の
問題。

切り分け済み:

- ローカル `bash scripts/verify-all.sh` は **VERIFY OK**（fmt / build / test / clippy / rustdoc /
  markdownlint / shellcheck / ci-smoke / docs drift / e2e / secrets の 11 段）
- 失敗ジョブは `gates` / `e2e-qdrant` / `msrv` / `secret-scan` のすべてで、ログが 1 行も無い
  （課金エラーはワークフロー開始前に判定されるため）

支払い設定はユーザー側の操作が必要なので、こちらからは変更しない。CI が復旧したら
`gh run rerun` で再確認する。

### 大規模コレクションで「打ち切られた指標」が能力のように見えた（サイクル 131）

43 万 point のコレクションで同じ qrels を評価したところ:

| モード | recall | `truncated_queries` |
| --- | --- | --- |
| `dense` | 1.000 | 0 |
| `keyword` | **0.000** | **1** |

keyword の 0.000 は検索能力の問題ではなく、25,600 point で走査を打ち切って正解に到達していない
ため。stderr の警告と `truncated_queries` で分かるようにはなっていたが、**標準出力の要約だけを
見ると「keyword は壊れている」と誤読する**。

要約行の直後に警告を追加した:

```console
keyword: recall 0.000, nDCG@10 -  (miss 1/1: tokio async runtime)
  [warn] 走査打ち切りの行が 1 件あります。この指標は不完全な候補集合に基づきます
```

docs の性能節にもこの実例表を載せ、`truncated_queries` の読み方を明記した。

### `doctor` の案内文が「above N」で 1 ページ多く要求していた（サイクル 132）

43 万 point のコレクションで `doctor` は次を出す:

```text
suggestion: keyword/hybrid results may be incomplete.
  Raise RAG_QDRANT_MAX_SCROLL_PAGES above 1689 or split the collection.
```

「above 1689」は 1690 以上を意味するが、実測では **1689 で足りる**（`truncated: false`）、
**1688 では打ち切られる**（`true`）。つまり案内どおり 1690 にすると 1 ページ無駄になる。

文言を `to at least 1689` に修正し、境界の実測（1688 → 打ち切り / 1689 → 完全）を
コードコメントと docs に残した。この値は `points_count.div_ceil(256)` で計算している。

### ファイル名にバッククォートがあると Markdown が壊れていた（サイクル 133）

`query --format markdown` は `source` をインラインコードで描くが、名前にバッククォートが入ると
コードスパンが途中で閉じ、後続が崩れる。

```console
修正前: 1. `weird`name.md` (score 0.9) — body     # name.md が素のテキストになる
修正後: 1. `` weird`name.md `` (score 0.9) — body
```

`md_code()` を追加し（バッククォートを含むときだけ二重で囲み、前後に空白を入れる）、
query の markdown 出力 2 箇所と複数モード出力 1 箇所を経由させた。テスト
`md_code_handles_backticks` で 3 ケース固定。

あわせて CSV / TSV のエスケープも実測した（カンマ・引用符・改行を含む値）:

- `csv`: `"a,comma.md"` / `"line1
line2, ""quoted"""` → Python の `csv` で 7 列として正しく読める
- `tsv`: 改行を空白に畳んで 1 行を保つ（意図どおり）

### 設定不足のエラーが `unknown` だった（サイクル 134）

クラウド埋め込みで `RAG_CLOUD_EMBED_MODEL` に既知でないモデルを指定し
`RAG_CLOUD_EMBED_DIMENSION` を付けないと、`unknown RAG_CLOUD_EMBED_MODEL requires
RAG_CLOUD_EMBED_DIMENSION` が返る。**env を 1 つ足せば直る**のに `unknown`（再試行不可）だった。

`requires rag_` を分類パターンに追加して `validation` にした。docs の分類表にも追記。

あわせて**秘密値の非漏出**を実測した（`OPENCODE_API_KEY=sk-SECRET-abc123` を設定した状態）:

| コマンド | `sk-SECRET` の出現回数 |
| --- | --- |
| `config --format json` | 0 |
| `doctor --format json` | 0 |
| `ingest` のエラー出力 | 0 |

`config` が出すのは `cloud.base_url` / `embed_model` / `model` / `timeout_secs` などの非秘密項目のみ。

### `latency_stats` の単位が書かれていなかった（サイクル 135）

`evaluate` の成果物には `summary.latency_stats` があるが、docs に**単位が無かった**。実値は
`avg: 0.001612` のような秒で、ミリ秒と誤読すると 1000 倍ずれる。

- 単位は**秒**（検索 1 回あたり）
- キーは `avg` / `median` / `min` / `max` / `stdev` / `count`（`mean` ではない）
- `count` は「クエリ数 × `--repeat`」（12 クエリ × repeat 3 = 36 を実測で確認）
- `usage` は chat 未使用なら `null`

あわせて確認したこと: `--repeat` は指標を変えず（1 回でも 3 回でも recall 1.0）、標本数だけ増える。
成果物のトップレベル 22 キーは docs の列挙と完全一致（差分ゼロ）。

### `--help` が「引数」として扱われるスクリプトがあった（サイクル 136）

`bash scripts/bench-scale.sh --help` を実行すると、`--help` を**コーパス名として解釈**し、
`can not open corpus --help` 相当の失敗まで走っていた（dry-run なので実害は小さいが、
使い方を知りたいときに使い方が出ないのは明確な欠陥）。

対応:

- `bench-scale.sh`: `-h` / `--help` で使い方（環境変数の説明込み）を表示。コーパスが
  ディレクトリでなければ明示エラー
- `verify-all.sh`: `--help` は**全 11 段を実行してしまう**状態だったので、使い方を表示して即終了
- `e2e-local.sh`: `--keep` / `--cleanup` は既にあったが `--help` が unknown argument 扱いだった

いずれも `bash -n` と shellcheck で確認。CI の shellcheck は `scripts/*.sh` 全体を見るため、
追加した heredoc（`cat <<'USAGE'`）も検査対象になる。

### `diff-behavior.sh` の動作を実測（サイクル 137）

未実行だった比較スクリプトを実際に動かして確認した。

- 同一バイナリ比較: 7 項目すべて `[same]`、`diff-behavior: 出力は一致`、終了コード 0
- **検出力**: `config` の出力だけを書き換える偽バイナリを用意して比較 → `[DIFF] config json` /
  `diff-behavior: 差分あり` / 終了コード 1

つまり「一致なら 0、差分なら 1」が正しく機能しており、CI 相当のゲートとして使える。
引数不足時は `usage: diff-behavior.sh <old-bin> <new-bin>` を出して停止する。

`bench-scale.sh` / `verify-all.sh` / `e2e-local.sh` の `--help` 未対応は前ラウンドで直した。
残る未実行スクリプトは `verify-oracles.sh`（`e2e-local.sh` の最後で毎回走る）のみで、
これは e2e 経由で検証済み。

### `doctor --qrels` が heldout の `relevant_sources` 欠落を素通ししていた（サイクル 138）

qrels の heldout は `relevant_sources` を見る（simple は `expected`）。誤って heldout に
`expected` を書くと、`evaluate` は警告を出して nDCG 0 で評価するが、**`doctor --qrels` は
`[ok] qrels file is valid` と言い切っていた**。事前チェックで「健全」と太鼓判を押されるのが一番悪い。

```console
修正後:
[warn] qrels: qrels file is valid, but 1 heldout entry has no relevant_sources (ndcg will be 0)
```

- `evaluate::heldout_without_relevant_sources()` を追加（純粋関数）
- `doctor` の `qrels` 検査を `ok` / `warn` / `error` の 3 状態に
- CLI テスト `doctor_warns_when_heldout_has_no_relevant_sources` を追加
- docs の検査表も更新

なお heldout を正しく埋めれば `heldout_recall_rates` / `heldout_ndcg_rates` が入ることは実測済み
（`relevant_sources` 指定で recall 1.0 / nDCG 0.631）。

### simple 側の `expected` 欠落も `doctor` が素通ししていた（サイクル 139）

前ラウンドで heldout の `relevant_sources` 欠落を warn にしたが、**simple 側の `expected` 欠落は
同じ穴が残っていた**（`evaluate` は警告するが `doctor` は `[ok]`）。

`qrels_missing_targets()` に一般化して両方を数え、1 行にまとめて報告する:

```console
[warn] qrels: qrels file is valid, but 1 simple entry has no expected (their metrics will be 0)
[warn] qrels: qrels file is valid, but 1 simple entry has no expected,
       1 heldout entry has no relevant_sources (their metrics will be 0)
```

CLI テストも simple 側を追加して 2 ケースを固定。docs の検査表も更新。

### `gen-qrels` が heldout に使われない `expected` を書いていた（サイクル 140）

生成した qrels を `doctor --qrels` に通して気づいた。heldout エントリに
`{"expected": ["<FILL_TERM>"], "relevant_sources": [...], ...}` と **`expected` が併記**されていたが、
heldout の採点に使われるのは `relevant_sources` だけ。つまり「`expected` も効く」と誤解させる
スキーマを、ツール自身が生成していた（docs は「heldout は `relevant_sources`」と書いている）。

2 箇所を修正:

1. `qrels_skeleton()` — heldout から `expected` を削除
2. `--auto-fill` — heldout の `expected` 生成をやめ、stderr も
   `drafted queries for simple and heldout (simple additionally gets expected)` に変更

`auto_filled` マーカーは heldout でも引き続き付く（テストが検出してくれた）。
テスト `qrels_skeleton_heldout_has_no_expected` を追加し、docs の `gen-qrels` 節も更新。

**気づき**: 「自分で作った成果物を自分の検査に通す」と、こういう自己矛盾が見つかる。

### `qrels_sources` のエラーが「どのコーパスを見たか」を言っていなかった（サイクル 141）

`doctor --qrels` に `~/knowledge` から生成した qrels を渡すと、`RAG_CORPUS_DIR` が既定の
`corpus-subset` のままなので `11 qrels relevant_sources are missing from the corpus` で error。
一方 `evaluate` は同じ qrels で recall 1.000 を出す。**どちらも正しい**が、doctor のメッセージに
コーパス名が無いため「なぜ evaluate は通るのに doctor は落ちるのか」が分からなかった。

```console
# 修正後
[error] qrels_sources: 11 qrels relevant_sources are missing from the corpus 'corpus-subset':
  concepts/languages/rust-async-book.md, ... (files are matched relative to that directory;
  set RAG_CORPUS_DIR to the corpus the qrels was generated from)
```

`suggestion` にも「RAG_CORPUS_DIR を正しいコーパスへ向ける」を追加。docs の検査表も更新。

### 複数モードの CSV がヘッダー行をモード数だけ繰り返していた（サイクル 142）

`query --mode keyword,dense --format csv` の出力:

```console
修正前:
mode,score,base_score,llm_score,final_score,reranked_by_llm,source,text
mode,score,base_score,llm_score,final_score,reranked_by_llm,source,text   ← 2 行目がデータ扱い
```

`write_hit_rows` がモードごとに呼ばれ、その中でヘッダーを出していたため。多くの CSV パーサは
2 行目のヘッダーを**データ行**として読むので、列数不一致で壊れる。

`write_hit_rows_with_header()` を追加し、複数モードでは最初のセクションだけヘッダーを出すように
した。検証:

- 修正後はヘッダー 1 行・全行 8 列・`mode` 列に各モード名が入る（Python の `csv` で確認）
- 単一モードの出力は不変
- `tsv` も同じ経路で 1 回だけ

CLI テスト `multi_mode_csv_has_single_header` を追加し、docs にも「ヘッダーは全体で 1 回」と明記。

なお `query セキュリティ --mode keyword` が 0 件になるのは、コーパス（`~/knowledge`）に
その語が含まれていないためで、不具合ではない（dense は類似検索なので 0 件にならない）。

### 形式 × モードのマトリクス検証（サイクル 143）

CSV ヘッダー重複（前ラウンド）と同種の欠陥が他に無いか、機械的に総当たりした。

**query**: 4 つのモード構成（単一 / `keyword,dense` / `keyword,hybrid,hybrid-rerank`）✕
6 形式 = 24 通り。

- `json`: `modes` 配列の件数がモード数と一致
- `jsonl`: 各行が JSON として読める
- `csv`: ヘッダーが 1 回だけ・全行列数一致
- `tsv`: 同上
- `markdown` / `text`: 異常終了しない

**他コマンド**: `evaluate` / `compare` / `stats` / `config` / `doctor` ✕ 5 形式 = 25 通り。
未対応形式はエラーで良いが、`panic` しないこと・`json` は必ず parse できることを確認。

結果: **49 通りすべて問題なし**。前ラウンドの修正が効いており、同種の重複は他に無かった。

### マトリクス検証を常設化（サイクル 144）

前ラウンドのアドホック検証を `scripts/verify-output-matrix.sh` として常設化し、`e2e-local.sh` の
最後（oracles の直前）で毎回走らせた。

- query: 4 モード構成 × 6 形式 = 24 通り（ヘッダー重複・列数不一致・JSON 破損・panic）
- evaluate / compare / stats / config / doctor: 5 形式 = 25 通り

加えて `render::write_hit_rows_with_header` のヘッダー制御を**ユニットテスト**で固定した
（`hit_rows_header_is_written_once`）。スクリプトは Qdrant と埋め込みが要るので e2e 側、
ヘッダーの規則そのものはユニットテスト側、と層を分けている。

`verify-script-paths.sh` の規約（`lib-bin.sh` を source する）も満たしていることを確認。

### README に大規模コーパスの前提が無かった（サイクル 145）

README の手順は `corpus-subset`（小規模）を前提にしており、**`~/references` のような外部
ディレクトリ全体を入れようとすると必ず 3 段階で止まる**ことが書かれていなかった（サイクル 127 で
docs/reference.md には追記済みだが、最初に読む README には無かった）。

「大きなコーパスを入れるとき」の節を追加し、次の 2 点を明記:

- 既定の走査上限は 10,000 ファイル / 深さ 16（エラー文に最大値が出る）
- `--skip-unreadable` を付けないと非 UTF-8 ファイル 1 つで全体が止まる（fail-close）

記載したコマンドを `--dry-run` で実行し、**432,139 チャンクまで走査できる**ことを確認した。

あわせて `README.md` / `docs/*.md` / `CONTRIBUTING.md` の**相対リンクとアンカーを全数検査**し、
リンク切れ 0 件・アンカー不整合 0 件であることも確認した。

### ドキュメントのリンク検査を常設化（サイクル 146）

前ラウンドで一度だけ実行したリンク・アンカー検査を `scripts/verify-doc-links.sh` として常設化し、
`ci-smoke.sh` から毎回走らせた（ネットワーク不要なので CI の `gates` ジョブで実行される）。

- 対象 11 ファイル（README / CONTRIBUTING / SECURITY / PENDING / CHANGELOG / todo /
  ragcore/README / docs/*.md）
- 相対リンクの解決と、`#見出し` の存在を検査（GitHub 風アンカー）
- 外部 URL は対象外

検出力も確認: 存在しないファイルへのリンクと存在しない見出しへのアンカーを README に入れると
両方とも検出され、元に戻すと `ok (11 files)` に戻る。

これで「ドキュメントを書き換えたらリンクが壊れる」類の事故が CI で止まる。

### CONTRIBUTING が存在しない「OKF 検証」に言及していた（サイクル 147）

CONTRIBUTING には「OKF 検証はローカル検証として残す」と書かれていたが、**OKF を検査する
スクリプトは存在しなかった**（`scripts/` に該当なし）。文書が「検査している」と言っているのに
実体が無い状態。

`scripts/verify-okf.sh` を追加した（docs/*.md が対象）:

- `index.md` / `log.md` は予約ファイル: フロントマター無し・H1 見出しが 1 つ
- それ以外は `---` で囲んだフロントマターがあり、必須キー `type` を持つ
- 推奨キー `title` / `description` が無ければ警告（失敗にはしない）
- フロントマターの各行が `key: value` 形式であること

検出力も確認: `type` を消すと「必須キー `type` が無い」、`index.md` にフロントマターを付けると
「予約ファイルにフロントマターがある」で失敗し、戻すと `ok (4 docs)`。

`ci-smoke.sh` から毎回実行し、CONTRIBUTING の記述も実体に合わせて直した。

### OKF の時刻規則も検査対象に追加（サイクル 148）

前ラウンドで作った `verify-okf.sh` は必須キーだけを見ていたが、OKF v0.3 には時刻の規則がある。
2 つを警告として追加した（失敗にはしない。経年で自然に発生するため）。

- `verified.at >= generated.at` でないと、検証済みとして扱えない
- `stale_after` を過ぎたら内容の再確認が必要

検出力を確認:

```console
verify-okf: 警告: docs/reference.md: verified.at が generated.at より古い
verify-okf: 警告: docs/explanation.md: stale_after（2026-01-01T00:00:00+09:00）を過ぎている。内容を再確認する
```

現在の docs は 4 件とも警告なし（`stale_after` は 2026-12-26 で、今日 2026-12-03 時点では有効）。

### 設計文書の「現状の確認（実測）」が古くなっていた（サイクル 149）

`docs/design-generalization.md` の起案時実測（2026-11-26）が現行実装とずれていた。
3 項目は既に解消している:

| 項目 | 起案時 | 現在 |
| --- | --- | --- |
| 既定コーパス | `passkey-gateway/docs`（存在しない） | `corpus-subset`（存在する） |
| env 変数 | 33 件・`--help` は 3 つ程度 | 54 件（別名含む）・`query --help` で 19 フラグ |
| chat 生成 | 常に実行 | `--no-answer` あり |

各項目に「解消済み / 改善済み / 維持」と**現在の値**を併記し、節の冒頭に「起案時点の実測である」
旨を明記した。提案の前提を読み違えないようにするため（古い「現状」を信じて同じ改善を
再提案してしまうのを防ぐ）。

残る「維持」項目（次元の二重管理・単一コレクション・4 モード固定・opt-in の増分投入）は
現行も proposal どおりで、提案自体は有効。

### `evaluate --baseline` と `compare` が別の集計源を見ていた（サイクル 150）

同じ 2 つの成果物でも、**`evaluate --baseline` と `compare` で判定が食い違い得る**ことが分かった。

- `compare` → `artifact_rates()`（`summary` 優先、無ければ行平均）
- `evaluate --baseline` → 常に per-query 行から再計算

手で `summary` を書き換えた成果物で試すと、`evaluate` は回帰を検出し `compare` は検出しない、
という不一致が再現した（実運用では成果物は生成物なので起きにくいが、契約としては不整合）。

`compare_recall` / `compare_ndcg` を `artifact_rates()` ベースに統一し、両経路が同じ判定を返すように
した。`artifact_rates` の nDCG フォールバックは `heldout.results` に加えて `results` 側も見るように
広げた（古い成果物・テストの形に対応）。

確認:

- 回帰あり（summary を 1.0 に細工した baseline）→ `evaluate` exit 1 / `compare` exit 1
- テスト `baseline_gate_and_compare_agree_on_same_artifacts` で両経路の一致を固定
- 回帰ゲートの失敗は `error_code: validation`（利用者が直すか閾値を緩める）に分類

### 走査上限の定数が qdrant と doctor で二重定義されていた（サイクル 151）

`qdrant.rs` の `SCROLL_PAGE_SIZE = 256` / `MAX_SCROLL_PAGES = 100` と、`doctor.rs` の
`keyword_scan_limit()` が**同じ値を別々に持っていた**（doctor は env を独自に parse し、
`pages * 256` を計算）。ページサイズや既定値を片方だけ変えると、`doctor` の「走査上限 25,600」
表示と実際の走査件数が**黙ってずれる**。

- `SCROLL_PAGE_SIZE` / `DEFAULT_SCROLL_PAGES` を `pub` にし、`scroll_page_limit()` も公開
- `doctor` はそれらを使う（env の解釈も 1 箇所に）

確認:

```console
既定          → [warn] collection: ... above the keyword scan limit 25600
RAG_QDRANT_MAX_SCROLL_PAGES=50 → above the keyword scan limit 12800
```

案内文の `count.div_ceil(256)` も共有定数に置き換えた。`doctor.rs` にハードコードされた `256` は
なくなった。

### `validate()` が `RAG_PRESET` を env から読み直していた（サイクル 152）

`RAG_PRESET` は `Config::from_env()` で解決済みなのに、`validate()` が**同じ環境変数を再度読んで**
未知プリセットを弾いていた。そのため:

- 手組みの `Config`（テスト等）でも、周囲の `RAG_PRESET` 次第で validate の結果が変わる
- 「同じ env を 2 箇所で解釈する」状態になり、片方だけ変更するとずれる

未知プリセットの検出を `from_env()` に移し、`validate()` から env 読み取りを削除した。

```console
$ RAG_PRESET=bogus ragcore config --format json
{"error":"RAG_PRESET must be a known preset: gemini, opencode-go, nvidia","error_code":"validation"}
$ RAG_PRESET=gemini → ok（cloud.base_url にプリセットの値が入る）
$ RAG_PRESET=（空） → 未設定扱い
```

テスト `unknown_preset_fails_at_from_env` で 3 ケースを固定（`ENV_LOCK` で直列化）。
`Config::validate()` は env を読まないので、テストの環境依存も 1 つ減った。

### keyword 全件走査のメモリ特性を実測（サイクル 153）

性能表には時間しか無かったが、メモリを測ると無視できない値だった。

| 条件 | 最大 RSS | 時間 |
| --- | --- | --- |
| `dense`（432,139 points） | 7 MB | 10 ms 未満 |
| `keyword`（既定の走査上限・打ち切り） | 69 MB | 0.46 秒 |
| `keyword`（全件走査） | **1,061 MB** | 7.1 秒 |
| `hybrid`（全件走査） | 1,061 MB | — |
| `keyword`（41,311 points・全件） | 113 MB | 1.44 秒 |

**ほぼ線形（約 2.5 KB/point）**。100 万 point の全件走査は 2.5 GB 前後になる。
dense は点数に依存せず 7 MB なので、大規模では dense が圧倒的に軽い。

docs の性能節にメモリ列と「100 万 point では 2.5 GB を見込む」注意を追記した。
時間だけ見ていると「7 秒で済むなら全件走査しよう」と選んでしまい、メモリで落ちる。
