---
type: Playbook
title: "rag_poc コントリビューションガイド"
description: "Rust のみの rag_poc への変更を提案するときの検証ループ、コミット規約、公開リポジトリの author 匿名化手順。"
tags:
  - contributing
  - verification
  - rag
generated:
  by: "team:rag-poc"
  at: "2026-11-26T23:00:00+09:00"
verified:
  - by: "agent:metadata-cleanup-impl"
    at: "2026-11-29T14:40:06+09:00"
status: "stable"
stale_after: "2026-12-26T00:00:00+09:00"
---

## はじめに

[README.md](README.md) は入口、`ragcore/src/` が現行仕様の正本である。
`docs/` 配下は旧 Python 実装のアーカイブ資料であり、現行 CLI の手順には使わない。
本リポジトリは公開リポジトリのため、秘密情報・内部パス・ホスト名を
Issue・PR・コミット・成果物へ記載しない。

## 検証ループ

> リポジトリ直下の `Cargo.toml` は空の workspace（CI の `rust-cache` 用）で、
> `ragcore` は `exclude` されている。**引数なしの `cargo test` / `cargo clippy` は
> `ragcore` を検証しない**ため、必ず `--manifest-path ragcore/Cargo.toml` を付ける。

変更後は次の順で実行する。コマンド名はプロジェクトで定義済みのものを使い、推測しない。
リポジトリ直下を cwd とする。

**まず 1 コマンドで通すなら `bash scripts/verify-all.sh`**（下記 1〜6 に加えて shellcheck・
ドキュメントドリフト・e2e・シークレットスキャンまで含む）。下記は個別に原因を切り分けたいとき用。

```bash
# 1. フォーマット
cargo fmt --manifest-path ragcore/Cargo.toml -- --check

# 2. テスト（lib / bin / CLI 統合テスト tests/cli.rs）
cargo test --manifest-path ragcore/Cargo.toml --locked

# 3. 静的解析（unsafe は crate 属性で禁止済み。追加するとコンパイルが通らない）
cargo clippy --manifest-path ragcore/Cargo.toml --all-targets --locked -- -D warnings -D clippy::undocumented_unsafe_blocks

# 4. CLI の煙テスト（CI と同一のスクリプト。リポジトリ直下から実行）
bash scripts/ci-smoke.sh    # 中で scripts/fuzz-cli.sh（異常系の一括検査）も走る
bash scripts/audit.sh   # 依存の既知脆弱性（未導入なら exit 2 で「未実施」を示す）

# 5. ドキュメント lint
npx -y markdownlint-cli2 README.md CONTRIBUTING.md SECURITY.md PENDING.md todo.md ragcore/README.md docs/*.md

# 6. シークレットスキャン（コミット履歴全体）
betterleaks git

# CI では `rust-gates.yml@v1` の `extra_gates` が同じ `scripts/ci-smoke.sh` と
# markdownlint と OKF フロントマター検査（scripts/verify-okf.sh）を実行する。
# ローカル pre-commit にも markdownlint-cli2 フックを追加済み。
```

クラウド経路の設定が中途半端に残っていると、通常のローカル検証も fail-closed で停止する。
検証前に次を実行して既定（ローカルのみ・外部送信なし）へ戻すこと。

```bash
unset RAG_CLOUD_ENABLED RAG_CLOUD_CHAT_ENABLED RAG_CLOUD_EMBED_MODEL
unset RAG_CLOUD_EMBED_DIMENSION RAG_CLOUD_DIMENSIONS OPENCODE_GO_API_KEY OPENCODE_API_KEY
unset RAG_ALLOW_REMOTE_ENDPOINTS RAG_ALLOWED_ENDPOINT_HOSTS
unset RAG_ALLOW_EXTERNAL_CORPUS RAG_REPO_ROOT
unset LLAMA_CHAT_URL
```

文書のみの変更では 2〜4 を省略してよいが、markdownlint とシークレットスキャンは必ず実行する。
失敗時は既存 baseline と新規失敗を区別し、原因とともに報告する。
自動修正と再レビューは最大 2 回を目安とする。

## コミット規約

- 1 コミット 1 論理変更とし、無関係な差分を混ぜない。
- 変更内容と意図が分かる簡潔なメッセージを付ける。
- 秘密情報を含む差分はコミットしない。`git add` の前に差分を確認する。
- push 先は追跡ブランチとし、upstream 未設定なら設定する。

## 公開リポジトリの author 匿名化

グローバル設定の実名・実メールが author に残らないよう、コミット時に上書きする。

```bash
git -c user.name=dsh-agent \
  -c user.email=dsh-agent@users.noreply.github.com \
  commit -m "<変更内容>"
```

恒久的なグローバル設定の変更はユーザー承認後に実施する。

## 参考

- [SECURITY.md](SECURITY.md) — 脆弱性の報告先と対応方針
- [README.md](README.md) — セットアップ・使い方
- `docs/` — 旧 Python 実装の設計・実測資料（履歴アーカイブ）

## 後片付け

検証で作った一時物はコミットしない。作業後に次を実行する。

```bash
# 検証用コーパス・チェックポイント（追跡対象外）
rm -rf ragcore/target/prune-corpus ragcore/target/nim-422 ragcore/target/nim-corpus
rm -f ragcore/target/ingest-checkpoint.json
# /tmp に残した生成物
rm -f /tmp/ragcore-ci.env /tmp/ragcore-init-test.env /tmp/qrels-gen.json
```

Qdrant に残した検証用コレクションは `doctor` の `collections` チェックで確認できる。
削除する場合は Qdrant の API（`DELETE /collections/<name>`）を明示的に実行する。

## 手動検証（Qdrant 実接続）

`scripts/ci-smoke.sh` はネットワークに依存しない経路だけを確認する。Qdrant を要する
経路は次の手順で手動確認する（Qdrant が `127.0.0.1:6333` で動いている前提）。

```bash
B=ragcore/target/debug/ragcore

# 1. 接続確認
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:6333/collections   # 200

# 2. keyword 検索（埋め込みサーバ不要）
$B query "セキュリティ" --mode keyword --no-answer --format jsonl | wc -l

# 3. dense 検索（llama-server が必要。停止中は明示エラーになる）
$B query "セキュリティ" --mode dense --no-answer

# 4. 埋め込み不能時に部分コレクションを残さないこと
RAG_COLLECTION=ragcore_verify_tmp $B ingest --corpus-dir corpus-subset --yes
curl -s http://127.0.0.1:6333/collections | grep -c ragcore_verify_tmp   # 0
```

期待結果: 1 は `200`、2 は 0 以上の件数、3 は `llama-server への接続に失敗しました` で始まる
メッセージ（`connection error: ...` と `LLAMA_SERVER_URL` の案内を含む）、
4 は 2 行目の grep が `0`（失敗時にコレクションを作らない fail-close）。

## 手動検証（クラウド埋め込み）

無料枠のレート制限（429）を避けるため、**2〜3 チャンクの最小コーパス**で確認する。
以下は Gemini の例。`$GEMINI_API_KEY` は各自の環境から渡す。

```bash
mkdir -p ragcore/target/cloud-mini
printf '# 検証\n\n北海道は晴れ。札幌は雪。\n' > ragcore/target/cloud-mini/mini.md

OPENCODE_API_KEY="$GEMINI_API_KEY" \
RAG_CLOUD_ENABLED=1 RAG_PRESET=gemini \
RAG_CLOUD_EMBED_MODEL=gemini-embedding-2 \
RAG_CLOUD_EMBED_DIMENSION=3072 RAG_VECTOR_SIZE=3072 \
RAG_ALLOW_REMOTE_ENDPOINTS=1 \
RAG_ALLOWED_ENDPOINT_HOSTS=generativelanguage.googleapis.com \
RAG_COLLECTION=ragcore_cloud_mini RAG_CORPUS_DIR=ragcore/target/cloud-mini \
ragcore/target/debug/ragcore ingest --recreate --yes

# 検索（chat は呼ばない）
OPENCODE_API_KEY="$GEMINI_API_KEY" ... ragcore/target/debug/ragcore \
  query "雪" --mode dense --no-answer --format jsonl
```

`429` が出たら **75 秒ほど待って再実行**する（無料枠の消費が回復する）。
待たずに連続実行すると 3 回リトライ後も 429 のまま失敗する。
`RAG_CLOUD_EMBED_DIMENSION` と `RAG_VECTOR_SIZE` は必ず同じ値にする。

確認後は検証用コレクションを消すか、`doctor --format text` の `collections` で残骸を把握する。

## 検証用コレクションの整理

検証で作った Qdrant コレクションは残ると `doctor` の `collections` に並び続ける。
まず候補を**表示だけ**するスクリプトで確認する（削除はしない）。

```bash
bash scripts/qdrant-cleanup-preview.sh            # 既定の接頭辞
bash scripts/qdrant-cleanup-preview.sh ragcore_   # 接頭辞を指定
```

出力を見て、消してよいものだけ 1 件ずつ手動で削除する（取り消し不可）。

```bash
curl -fsS -X DELETE "http://127.0.0.1:6333/collections/<name>"
```

`doctor` が `collection` として指しているコレクション（既定 `rag_poc_docs`）は
削除しないこと。判断に迷う場合は削除せず、名前だけ控えて報告する。

## 依存更新 PR の受け入れ

Dependabot が週次（actions / pre-commit は月次）で PR を出す。次の順で確認する。

1. 種別を確認する（patch / minor / major）。major は破壊的変更の有無をリリースノートで確認する。
2. ローカルで `bash scripts/ci-smoke.sh` と `bash scripts/audit.sh` を実行する。
3. CI の rust-gates と secret-scan が成功していることを確認する。
4. `cargo audit` が警告を出した場合は、更新で解消できるか確認する。解消できない場合は理由と追跡先を PENDING に記録する。
5. lockfile の差分が想定どおりか（意図しない crate の追加・削除が無いか）を目視する。
6. マージ後、必要なら `PENDING.md` の依存メモを更新する。

## 失敗時の切り分け

| 症状 | 最初に見る | ローカル再現 |
| --- | --- | --- |
| fmt / clippy / test | CI の rust-gates ログ | `bash scripts/ci-smoke.sh` |
| 既知脆弱性 | audit ジョブ | `bash scripts/audit.sh` |
| 秘密検知 | secret-scan ジョブ | `betterleaks git` |
| markdownlint | extra_gates ログ | `npx -y markdownlint-cli2 ...` |
| 外部起因（ネットワーク等） | 再実行で解消するか | 再実行 |

分類（既存の失敗 / 新規 / 環境起因）を判断し、新規なら原因を直してから再実行する。
既存の失敗は baseline と区別して報告する。

## ドキュメント更新の対応表

| 変更内容 | 更新する文書 |
| --- | --- |
| CLI オプション・サブコマンド | `docs/reference.md`、`README.md`（利用者向け導線）、`ragcore/README.md` |
| 環境変数・既定値 | `docs/reference.md` の env 表、`README.md` の主要 env |
| 検証コマンド・CI・スクリプト | `CONTRIBUTING.md`、`PENDING.md` の CI 節 |
| 計測・ベースライン | `PENDING.md` の計測記録 |
| セキュリティ方針 | `SECURITY.md` |

## 計測の再実行

性能・品質の計測は次のときに再実行し、`PENDING.md` の「計測記録」を更新する。

- 検索・埋め込み・チャンク設定を変えたとき
- コーパスの規模が大きく変わったとき（目安: 2 倍以上）
- 依存の major 更新後

手順: `cargo build --release` → 対象コマンドを 10 回実行して中央値を取る → 条件（コレクション名・ポイント数・ビルド種別）と日付を記録する。
ベースライン（`eval-results-baseline.json` など）を更新するときは、変更理由を同じコミットメッセージに書く。

## ローカル E2E 検証

埋め込みサーバやクラウド鍵が無い環境でも、実 Qdrant 相手に全経路を確認できる。

```bash
bash scripts/e2e-local.sh      # 一時コレクションを作り、終了時に削除する
bash scripts/e2e-local.sh --keep     # コレクションを残して調査する
bash scripts/e2e-local.sh --cleanup  # 過去に残った一時コレクションを削除
```

決定的な擬似埋め込みを返すスタブを一時的に立て、`ingest` → `query`（dense / hybrid-rerank）→
`evaluate --mode keyword` → `compare` を通す。Qdrant が無い環境では `skip` して終了する（失敗にしない）。

## リリース手順

0. `bash scripts/release-check.sh` で準備を確認する（クリーンなツリー、バージョンと CHANGELOG の一致、
   MSRV の一致、**クリーンクローンでの build / test / clippy / fmt / ci-smoke**）。
1. `CHANGELOG.md` の `Unreleased` を新しいバージョン節に移す。
2. `ragcore/Cargo.toml` の `version` を更新する（SemVer）。
3. `cargo build --manifest-path ragcore/Cargo.toml --locked` でビルドを確認する。
4. `git tag -a vX.Y.Z -m "vX.Y.Z"` して push する。
5. GitHub Release を作成し、CHANGELOG の該当節を本文に貼る（配布する場合は成果物を添付）。

MSRV は `rust-toolchain.toml` と `ragcore/Cargo.toml` の `rust-version` で固定している。
引き上げる場合は両方と CI の `msrv` ジョブを同じコミットで更新する。

## 独立検証スクリプトの「検出力」

`scripts/verify-filters.py` / `scripts/verify-metrics.py` / `scripts/diff-behavior.sh` は、
CLI の出力を**別実装で計算し直して**突き合わせる。これらは「一致した」と言うだけでは意味が無いので、
**わざと出力を壊して NG になること**を確認してある（mutation テスト）。

```bash
# verify-metrics: summary の nDCG を 0.5 に改ざんしたバイナリを渡す
$ BIN=/tmp/fake-summary.sh python3 scripts/verify-metrics.py qrels.json
[NG] nDCG@10 (heldout): got=0.5 expected=0.768581   # exit 1

# verify-filters: query の出力から 1 行落としたバイナリを渡す
$ BIN=/tmp/fake-query.sh python3 scripts/verify-filters.py "Rustonomicon"
[NG] no filter: got=11 expected=12                  # exit 1
```

検証スクリプトを変更したら、同じ mutation を一度通してから信用すること。
この手順は `scripts/verify-oracles.sh` として自動化してあり、`scripts/e2e-local.sh` の最後で毎回走る
（Qdrant とスタブ埋め込みが要るので、`e2e-qdrant` ジョブで実行される）。

## 変更後の検証（1 コマンド）

```bash
bash scripts/verify-all.sh            # fmt → build → test → clippy → rustdoc → markdownlint
                                      # → shellcheck → ci-smoke → docs drift → e2e → secrets
SKIP_E2E=1 bash scripts/verify-all.sh # Qdrant が無い環境向け
```

`set -euo pipefail` で **1 つでも失敗したら止まる**。`cargo clippy … | grep …` のようにパイプすると
終了コードが後段のものになり失敗を見落とすため、手で並べずこのスクリプトを使う。
CI は `gates`（fmt / clippy / test / audit / ci-smoke / markdownlint）、`e2e-qdrant`、
`msrv`（1.88）、`secret-scan` の 4 ジョブで同じ内容を検査する。

## バイナリ解決の規約

`$BIN` を使うスクリプトは、`scripts/lib-bin.sh` を source するか、先頭 20 行に
`# release-only: <理由>` を書くこと（`scripts/verify-script-paths.sh` が `ci-smoke` から検査する）。
既定を release に固定すると、debug しかビルドしない CI で落ちる（実際に 3 回やらかした）。

## 検査そのものの検証

`scripts/verify-cli-docs.sh` / `verify-env-docs.sh` / `verify-docs-surface.sh` は「docs と実装の
ずれ」を検出する検査だが、**検査が壊れていても気付けない**。`scripts/verify-checks.sh` が
docs をわざと壊した一時コピーで各検査を走らせ、失敗することを確認する（`ci-smoke` から実行）。

```console
$ bash scripts/verify-checks.sh
[ok] verify-cli-docs (ghost flag): 検出した
[ok] verify-env-docs (ghost env var): 検出した
[ok] verify-docs-surface (removed doctor check): 検出した
[ok] verify-cli-docs (clean): 正常な docs で成功
[ok] verify-checks: ok
```

## スクリプトからバイナリを呼ぶとき

スクリプトが `ragcore` を呼ぶ場合は、**既定パスを release に固定しない**。`BIN` 環境変数で受け取り、
未指定なら debug → release の順に探す（共通処理は `scripts/lib-bin.sh` の `resolve_ragcore_bin`）。CI の `gates` ジョブは debug しかビルドしないため、
release 前提にすると検査が **黙ってスキップされる**（実際に 2 回やらかした）。

```bash
BIN="${BIN:-ragcore/target/debug/ragcore}"
```

## シェルスクリプトの静的検査

`scripts/*.sh` は `shellcheck` で検査する（`ci-smoke.sh` から呼ぶ。未導入の環境ではスキップ）。
現状の指摘は 0 件。`cd` の失敗を無視しない・変数をクォートする、といった基本だけでも
CI で落ちるようにしてある。

## CLI とドキュメントのドリフト検出

`bash scripts/verify-cli-docs.sh` は `ragcore --help`（と各サブコマンドの `--help`）に出るフラグと
`docs/reference.md` に書かれたフラグを**両方向で**突き合わせる。

- docs にあるが実装に無い → 幽霊フラグ（利用者が実行して失敗する）
- 実装にあるが docs に無い → 未記載（利用者が存在に気づけない）

`scripts/ci-smoke.sh` から呼ばれるので、`gates` ジョブで毎回検査される。フラグを増減したら
reference の表も同じコミットで更新すること。

`bash scripts/verify-docs-surface.sh` は「面」の一致を見る。`doctor` が返す検査名と
`gate::ErrorKind` が返す `error_code` の値が、reference の表にすべて載っているかを検査する
（`warn` ステータスのように、実装だけ進んで説明が古くなる事故を防ぐ）。

`bash scripts/verify-env-docs.sh` は同じことを**環境変数**について行う。docs にあって実装が読まない
「幽霊変数」と、実装が読むのに docs に無い「未記載変数」の両方を検出する（`HOME` などの OS 由来は除外）。

## 公開 API のドキュメント

`ragcore` は `#![deny(missing_docs)]` を有効にしているため、公開項目に rustdoc コメントが無いとビルドが失敗する。
`bash scripts/ci-smoke.sh` は `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` も実行し、リンク切れや
未文書化を検出する（CI の `gates` でも同じスクリプトが走る）。

## 性能測定

`bash scripts/bench-scale.sh <corpus-dir>` で `ingest --dry-run` の所要時間と最大メモリを測れる
（release ビルドが必要）。大きな変更を入れたら `~/references` のような実コーパスで再測定し、
`PENDING.md` の表を更新する。

## ドキュメントと実装のドリフト防止

`docs/reference.md` の「hits スキーマ」に書いた `query --format json` のトップレベルキーは、
`scripts/e2e-local.sh` が実出力と突き合わせます（CI の `e2e-qdrant` ジョブで実行）。
キーを増減したら、同じコミットでドキュメントの一覧も更新してください。

## 振る舞いの差分検証（リファクタ時）

大きめのリファクタでは、変更前のバイナリと変更後のバイナリに**同じ CLI を実行させて出力を比較**する。

```bash
# 変更前のバイナリを別ディレクトリでビルドしておく
git stash && cargo build --release --manifest-path ragcore/Cargo.toml && \
  cp ragcore/target/release/ragcore /tmp/ragcore-old && git stash pop

COLLECTION=<投入済みコレクション> bash scripts/diff-behavior.sh /tmp/ragcore-old ragcore/target/release/ragcore
```

- 時刻・レイテンシは自動で正規化される
- `RAG_REPO_ROOT` と `RAG_CHECKPOINT_PATH` と `RAG_CORPUS_DIR` はハーネスが隔離する
  （リポジトリルートは実行ファイルの位置から解決されるため、片方だけ別ディレクトリでビルドすると誤差分になる）
- 差分が出たら、まず状態依存（checkpoint・コレクション有無）を疑い、それでも残れば退行として扱う

## フィルタ・並べ替えの意味論検証

`query` のフィルタ（`--source-prefix` / `--source-exclude` / `--heading-contains`）と
並べ替え（`--sort modified|score` / `--order`）は、Qdrant を直接読む独立実装と突き合わせる。

```bash
RAG_COLLECTION=<投入済みコレクション> python3 scripts/verify-filters.py "検索語"
```

keyword 検索を「大文字小文字を無視した部分一致」として独立に再現し、件数と並び順を比較する。
意味論を変える変更を入れたら実行する。

## 評価指標の意味論検証

`evaluate` の recall / nDCG@10 は、Qdrant と `query` を使って独立に再計算して突き合わせる。

```bash
RAG_COLLECTION=<投入済みコレクション> python3 scripts/verify-metrics.py <qrels.json>
```

simple_queries の recall、heldout_queries の recall と nDCG@10 を**別々に**比較する
（`evaluate` の `recall_rates` / `heldout_recall_rates` / `heldout_ndcg_rates` に対応）。
正解の重複は小文字化してユニーク化する定義も再現している。
