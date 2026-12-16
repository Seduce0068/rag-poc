# Changelog

All notable changes to this project are documented here.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0] - 2026-12-03

### Added

- `scripts/verify-okf.sh`（docs の OKF フロントマター検査）を追加し ci-smoke から実行。CONTRIBUTING が言及していた「OKF 検証」を実体化

- `scripts/verify-doc-links.sh`（相対リンクとアンカーの検査）を追加し ci-smoke から実行

- `scripts/verify-output-matrix.sh`（形式 × モード 49 通りの総当たり検証）を追加し e2e から実行。ヘッダー規則は `render` のユニットテストでも固定

- `scripts/fuzz-cli.sh`（CLI 異常系 38 通りの panic・未分類エラー検査）を追加し ci-smoke から実行
- `qrels has no queries` / `unknown preset` / `invalid JSON` / `--input`・`--baseline` の成果物違い / フラグ衝突を `validation` に分類

- `verify-env-docs.sh` が README の環境変数表も検査するようにした（実装が読まない変数の検出）

- e2e で `doctor --format json` を実 Qdrant に対して実行し、`qdrant` / `collection` / `embedding` が `ok` であることを確認するステップを追加

- `tests/error_messages.rs`（日本語のエラーメッセージが `Unknown` に分類されていないかをソース走査で検査）。これにより 7 件の未分類メッセージを検出し分類を追加

- `evaluate` の成果物に `degraded_queries`（検索経路の一部が失敗した行数）を追加し、0 より大きいとき stderr に警告

- `errors[]` のキー集合・分類・docs 記載をテストで固定

- フィルタ境界（`--min-score` の等値、`--modified-after` / `--modified-before` の包含）をテストで固定

- `compare --format json` のスキーマを reference に追記し、キー集合をテストで固定

- `query` の成果物キー（トップレベル / hit）が `docs/reference.md` に記載されているかをテストで検証するようにした

- `evaluate` の成果物キーが `docs/reference.md` に記載されているかをテストで検証するようにした

- `scripts/verify-script-paths.sh`（`$BIN` を使うスクリプトが `lib-bin.sh` を経由しているか、または `# release-only:` を宣言しているかを検査）

- `scripts/verify-checks.sh`（各検査が壊れた docs を検出できるかを mutation で確認）を追加し、`ci-smoke` から実行

- `verify-cli-docs.sh` が `--format` / `--mode` の許容値を docs と突き合わせるようにした

- `e2e-local.sh` で hits の JSON キーも `docs/reference.md` と突き合わせるようにした

- `evaluate` の要約に失敗クエリ（最大 3 件）を表示し、改善対象が分かるようにした

- `scripts/verify-all.sh`（fmt〜secrets までの検証を `set -euo pipefail` 付きで一括実行）

- `doctor --output PATH`（レポートをファイルへ保存。上書き警告と原子的置換は他コマンドと同じ）

- `scripts/verify-oracles.sh`（検証スクリプトが不一致を検出できるかの mutation テスト）を追加し、`e2e-local.sh` から実行

- `shellcheck` を `ci-smoke.sh` に組み込み（未導入環境ではスキップ）。`release-check.sh` の `cd` 失敗無視を修正

- `stats`（`configured_vector_size` / `matches_configured`）と `doctor`（`checks`）の JSON キーを reference に追記し、`config` のキー集合をテストで固定

- reference に「`evaluate` 成果物のスキーマ」（トップレベル 21 キー・行 12 キー）を追加し、キー集合をテストで固定

- `scripts/verify-docs-surface.sh`（doctor 検査名と `error_code` の docs 一致）を CI に追加

- `config` の出力に `allow_external_corpus` / `allow_remote_endpoints` / `allowed_endpoint_hosts` / `chat_session_id` / `cloud.timeout_secs` / `cloud.encoding_format` を追加

- `scripts/verify-env-docs.sh`（docs と実装の環境変数を両方向で突き合わせ）を CI に追加

- `scripts/verify-cli-docs.sh`（`--help` と reference のフラグを両方向で突き合わせ）を CI に追加

- README に「シナリオ 3: 埋め込みだけクラウド（検索専用）」を追加（設計の 3 シナリオのうち未記載だった構成）

- `doctor` が点数 > keyword 走査上限のコレクションを `warn` で知らせる（失敗ではないので終了コードは 0）

- `evaluate` の成果物に `truncated_queries` を追加し、0 より大きい場合は stderr で警告

- `ingest --summary` に `embedded` / `skipped` を追加（増分投入でどれだけ省けたかが分かる）

- `config` の出力に `rerank_max_docs` / `rerank_prompt_style` / モデル名 / 各タイムアウト / `question_max_chars` を追加

- 公開 API の rustdoc（`#![deny(missing_docs)]`、`ci-smoke` で `cargo doc -D warnings`）
- ドキュメント索引に `design-generalization.md` を追加

- `compare` / `stats` / `config` サブコマンド
- `query --input`（保存済み JSON の再整形）、`--questions-file`（一括検索）、`--sort` / `--order`
- `query` / `evaluate` / `stats` の `--collection` 上書き
- `evaluate --mode`（評価モードの限定）、`evaluate --repeat`
- `ingest --dry-run` / `--summary`、`gen-qrels --auto-fill`
- `compare` の回帰ゲート（`--max-recall-drop` / `--max-ndcg-drop`）と query 成果物のヒット差分
- `query` の JSON に `meta`、致命的エラーに `error_code` / `retryable`
- 部分失敗を示す `degraded`（hybrid 系）
- `scripts/e2e-local.sh`（スタブ埋め込み + 実 Qdrant）と CI の `e2e-qdrant` ジョブ
- `scripts/audit.sh`、Dependabot、`workflow_dispatch`

- `ingest --skip-unreadable` とジャーナルによる中断再開、走査上限・除外の設定
- `--dry-run` の埋め込みコスト見積り（バッチ数・概算時間）

### Changed

- docs の性能表に keyword 全件走査のメモリ（線形・約 2.5 KB/point、432k で 1.04 GB）を追記

- `docs/design-generalization.md` の「現状の確認」を現行実装に合わせて更新（解消済み 3 項目を明示）

- `verify-okf.sh` が `verified.at >= generated.at` と `stale_after` も検査するようにした（警告のみ）

- README に「大きなコーパスを入れるとき」の節を追加（走査上限と `--skip-unreadable`）。相対リンク・アンカーの全数検査で不整合 0 件を確認

- 出力形式 × モードの組み合わせ 49 通りを機械検証（ヘッダー重複・列数不一致・panic なしを確認）

- docs に `latency_stats` の単位（秒）とキーの意味、`usage` が `null` になる条件を明記

- `docs/reference.md` に `~/references` 全体（432,139 points）の実測表を追加（投入 151 秒、keyword は打ち切りあり 0.46 秒 / 完全 7.1 秒のトレードオフ）

- `scripts/fuzz-cli.sh` を 53 ケースに拡張（`--format` 全値・数値系 env の異常値・出力先の異常）

- docs のトラブル表に「チェックポイント書き込み失敗時は ingest が成功する」挙動を追記

- CONTRIBUTING の検証手順の冒頭に `scripts/verify-all.sh` への導線を追加（個別コマンドは切り分け用と明記）

- `tests/error_messages.rs` の走査対象を日本語メッセージに限定し、`#[cfg(test)]` 以降を除外（ノイズ除去）。除外理由を docstring に明記

- `ingest --recreate` の昇格で全 point を clone していたのをやめ、最大メモリを 420 MB → 206 MB に削減（41,311 チャンク・8 次元）

- `doctor` の未使用コレクション一覧を先頭 10 件 + `(+N more)` に制限（1 行 1,092 文字 → 185 文字）

- バイナリ位置の解決を `scripts/lib-bin.sh` に集約（`ci-smoke` / `verify-checks` / `verify-oracles`）。ベンチマークのみ release 固定の理由を明記

- リリースプロファイルを追加（`lto = "thin"` / `codegen-units = 1` / `strip = true`）。バイナリが 6.53 MB → 5.00 MB

- 出力先の扱いを全コマンドで統一（親ディレクトリが無ければ走査前にエラー、上書き警告、原子的置換）。`ingest --summary` は自動作成をやめ、`stats --output` は統一メッセージと上書き警告を出す

### Fixed

- `RAG_PRESET` の検証を `from_env()` に移し、`Config::validate()` が env を読まないようにした（手組み Config が周囲の環境に左右されない）

- 走査上限のページサイズ・既定値・env 解釈を `qdrant` に一本化し、`doctor` の二重定義を解消

- `evaluate --baseline` と `compare` が同じ集計源（`summary` 優先・行平均フォールバック）を使うよう統一。回帰ゲートの失敗を `validation` に分類

- 複数モードの `csv` / `tsv` がヘッダー行をモード数だけ繰り返していたのを、先頭 1 回だけにした（CSV として壊れていた）

- `doctor` の `qrels_sources` エラーに、実際に照合したコーパス名と `RAG_CORPUS_DIR` の確認を追加

- `gen-qrels` が heldout に採点に使われない `expected` を書いていたのをやめ、docs のスキーマと一致させた（`--auto-fill` も同様）

- `doctor --qrels` が simple の `expected` 欠落も warn で報告するようにした（前ラウンドの heldout 対応と対称に）

- `doctor --qrels` が heldout の `relevant_sources` 欠落を見逃していたのを warn で報告するようにした（nDCG が必ず 0 になる設定ミス）

- `bench-scale.sh` / `verify-all.sh` / `e2e-local.sh` が `--help` を適切に扱うようにした（bench はコーパス名として誤解釈していた）

- 設定不足（`requires RAG_…`）のエラーを `validation` に分類（従来 `unknown`）

- `query --format markdown` でファイル名にバッククォートが含まれるとコードスパンが壊れていたのを修正（`md_code()`）

- `doctor` の keyword 走査上限の案内を「above N」から「to at least N」に修正（off-by-one の誤解を避ける）

- `evaluate` の要約に走査打ち切りの警告行を追加（`recall 0.000` が打ち切り由来だと stdout でも分かる）

- 走査上限のエラーに天井値（`RAG_SCAN_MAX_FILES` 最大 200000 / `RAG_SCAN_MAX_DEPTH` 最大 64）を併記

- 非 UTF-8 ファイルの読み取りエラーに `--skip-unreadable` の案内を追加（修正できない外部コーパスを扱う場合の選択肢）

- `docs/reference.md` の性能表を再測定値に更新し、`~/references` 全体を走査する際に上限引き上げと `--skip-unreadable`（非 UTF-8 ファイル）が必要であることを明記

- `ragcore/README.md` のモジュール表に 6 モジュール（`doctor` / `embedder` / `fsutil` / `gate` / `main` / `render`）を追加し、検証コマンドを現行の形に更新
- `verify-docs-surface.sh` がモジュール表の網羅性も検査するようにした

- 既存コレクションの次元が `RAG_VECTOR_SIZE` と違う場合、埋め込みを始める前にエラーにする（`--dry-run` でも検出）

- stdin op モードの入力欠損（`missing …`）を `validation` に分類（従来 `unknown`）

- `evaluate --baseline` に評価成果物以外を渡すと回帰ゲートが黙って無効化されていたのを、評価前のエラーにした

- `query --input` に `hits` を持たない JSON（評価成果物など）を渡すと黙って素通ししていたのを、明確なエラーにした

- 空文字のメタデータフィルタ（`--source-prefix` / `--source-exclude` / `--heading-contains`）を拒否（`--source-exclude ""` が全件除外になっていた）

- `--modified-before` に日付検証が無く、ゼロ埋めでない日付が黙って無視されていたのを修正（`--modified-after` と同じ検証に統一）

- `RAG_QDRANT_MAX_SCROLL_PAGES` に不正値・範囲外を渡すと黙って既定へ落ちていたのを、他の数値系 env と同じくエラーにした

- `RAG_EVAL_REPEAT` に解釈できない値を渡すと黙って既定値へ落ちていたのを、他の数値系 env と同じくエラーにした

- 日本語の「応答の形が不正」系エラーを `invalid_response` に、「URL/入力の誤り」を `validation` に分類（従来はすべて `unknown`）

- 走査上限（`RAG_SCAN_MAX_FILES` / `RAG_SCAN_MAX_DEPTH`）のエラーを `validation` に分類（従来 `unknown`）

- CLI テストが環境変数（`source .env` 後や llama-server 稼働環境）に依存して落ちる問題を、設定系 env の明示的な除去で解消
- `ingest --dry-run` の時間見積りを単一値から幅（20–300ms/バッチ）に変更

- `--questions-file` が 1 件の失敗で全出力を失っていたのを、成功分を JSONL に書いてから終了コード 1 を返すよう修正（全件失敗時のみ出力なし）

- 単一モードの text 出力に `> degraded:` 行を追加（docs には記載があったが複数モードのみだった）。docs の `summary` 記述の誤りも修正

- `compare` の比較不能条件に `truncated_queries`（走査打ち切り行数）も追加

- `compare` が `degraded_queries` の異なる成果物を比較不能として警告するようにした（劣化による差分を回帰と誤判定しない）

- 複数モード（`--mode a,b`）で 1 つのモードが失敗すると全体がエラーになっていたのを、per-mode の `degraded` / `errors` として報告し他モードの結果を返すよう修正（全モード失敗時のみ終了コード 1）

- 入力起因の失敗（JSON 不正・`unknown op`・埋め込み次元の不一致）が `error_code: unknown` になっていたのを `validation` に修正（日本語メッセージの分類漏れも解消）

- 同一コレクションの同時 ingest を `error_code: busy` / `retryable: true` に分類（従来は validation / false）。`already exists; pass --force` は validation に分類

- 接頭辞なしの設定変数すべて（`CHAT_MODEL` / `EMBED_MODEL` / `LLAMA_CHAT_URL` / `LLAMA_TIMEOUT` / `QDRANT_TIMEOUT` / `CHUNK_SIZE` / `CHUNK_OVERLAP`）が `RAG_` つきの別名でも設定できるようにした

- `RAG_CHUNK_SIZE` / `RAG_CHUNK_OVERLAP` が黙って無視されていたのを別名として受理（接頭辞なしの既存名より優先）。`verify-env-docs` も別名を検査対象に

- 複数モード（`--mode a,b`）の JSON スキーマ記述を実装に合わせ（`errors` は配列、`any_truncated` / `degraded` / `meta` を明記）し、e2e でキー一致を検査

- docs の `evaluate` 成果物キーの記述を実装に合わせた（`repeat` / `latency_stats` / `usage` は記録される）

- `stats --output` が Qdrant 接続より後に出力先を検査していたのを、他コマンドと同じく先に検査するよう修正。出力先の作法を検証するテストを追加し、docs の古い記述も修正

- テストの一時ディレクトリ名が衝突しないよう、`temp_dir()` / `temp_path()` を呼び出しごとに一意にした

- `ingest --summary` の書き込みを原子的置換に統一（親ディレクトリの自動作成は維持）

- `evaluate --csv` が原子的書き込み・上書き警告を欠いていたのを他の出力と統一し、CSV 先の検査を検索前に行うようにした

- 旧版 checkpoint を `doctor` が「壊れている」と報告していたのを、版違いは `skip`（次回自動更新）として扱うよう修正

- `doctor --qrels` で `qrels` と `qrels_sources` が同じエラーを二重報告していたのを、後者を `skip` に変更。docs の「生成物は必ず通る」という誤記も修正

- `--help` に説明が無かった引数（`query --top-k` / `evaluate --qrels` / `--output`）に説明を追加し、CI で「説明の無いオプション」を検出するようにした

- 中断 → 再実行で点が欠落する問題（同一ファイル内に同じ本文のチャンクがあると checkpoint キーが衝突していた）。キーに `chunk_index` を含めた（`CHECKPOINT_VERSION=2`）

- 25,600 件（既定の scroll 上限）を超えるコレクションで `ingest --recreate` が必ず失敗していた問題。prune / promote は全件を読み切り、失敗時は理由を stderr に出す
- `ingest` の進捗表示を間引き（16 チャンクごと → 5 秒 or 倍々の件数しきい値、速度つき）

- `ci-smoke.sh` が release バイナリ前提で `verify-cli-docs.sh` をスキップしており、CI（debug のみ）で CLI/ドキュメントのドリフト検査が一度も走っていなかったのを修正

- 独立検証スクリプト（`verify-metrics.py` / `verify-filters.py`）が実際に不一致を検出することを mutation で確認（docs に手順を追加）

- `doctor` の `status` 説明に `warn` が抜けていたのを修正（実装はサイクル 48 で追加済み）

- 利用者が直せる入力エラーが `error_code: unknown` に落ちていたのを `validation`（非 retryable）に分類するよう修正（判定パターンが実際のメッセージと一致していなかった）

- README シナリオ 2 のコピペ例 `export OPENCODE_GO_API_KEY=<SET_ME>` がシェルのリダイレクト記号として壊れていたのを引用つきの例に修正

- `init --preset local` が存在しない `<SET_ME>` プレースホルダを探すよう案内していたのを、プリセットに合わせた文言に修正

- `init` が生成する `.env` の `<SET_ME>` がシェルのリダイレクト記号として解釈され、`source` できない（後続の設定が欠落する）問題
- プレースホルダのまま設定検証を通過していたのを、`still the placeholder <SET_ME>` で止めるように修正

- `evaluate --baseline` が条件の違う成果物（別 qrels / 別コレクション）を無警告で比較していた問題

- `compare` が別 qrels / 別コレクションの成果物を無警告で比較し、誤った regression を報告していた問題

- heldout の `relevant_sources` が空の行があると、無警告で `nDCG 0.000` を返していたのを警告するようにした

- qrels の `expected` が空の行があると、無警告で `recall 0.000` を返していたのを警告するようにした

- keyword 検索の走査打ち切り（既定 25,600 points）を text 出力でも警告するようにした（従来は JSON の `truncated` のみ）

- 依存サービスへの接続失敗が `error_code: unknown`（非 retryable）になっていたのを `connection`（retryable）に修正し、確認すべき設定名をメッセージに追加

- `query` がコレクション不在時に生の `HTTP 404` を返していたのを、`stats`/`doctor` と同じ文言に統一

- ファイル出力の原子性を全経路で統一（`ragcore::fsutil` に一本化。`query` / `stats` / `config` / `gen-qrels` / `compare` も一時ファイル経由に）

- `--output` / `--csv` の書き込み失敗時に OS の理由が欠けていた問題（`evaluate` は検索前に出力先を検査）

- `query --input` がフィルタと `--top-k` を黙って無視していた問題
- `modified` がマルチバイトのときバイト境界スライスで panic しうる問題

- `query --questions-file` が `--format` 未指定（既定の使い方）で常に失敗していた形式ガードの反転

- stdin JSON `fingerprint` op が不正な要素を空文字として扱い、内容に関係なく同じハッシュを返していた問題

- nDCG の IDCG が正解の重複で過大になる問題
- RRF のタイブレークが Python の `str(id)` と一致しない問題
- 非 UTF-8 パスによる point id 衝突、symlink 経由の読み取り、並行 ingest
- `--top-k 0` の暗黙フォールバック、`--sort` の未検証、`--json` と `--format` の矛盾
- プロバイダプリセット（`opencode-go`）の埋め込み設定欠落
- `--recreate` の完了メッセージが 2 回出る問題
- 異常終了後の ingest ロックが解放されず、再実行が永久にブロックされる問題
- 古いスキーマのジャーナルで payload 更新がスキップされる問題（ジャーナルにスキーマを記録）
- `--recreate` 後にジャーナルが残り、次回の差分投入を誤らせる問題
- 埋め込みと upsert が分離していたため、中断時に埋め込み結果が失われる問題
- `--recreate` が全ベクトルをメモリに保持していた問題（埋め込みながら staging へ投入）
- クラウドの HTTP ステータス（401/403/429/5xx）と接続失敗の `error_code`/`retryable` 分類
- `RAG_CLOUD_CHAT_ENABLED=1` 時に `RAG_CLOUD_MODEL` の空文字を受け付けていた問題
- rerank 失敗時に元スコアが 0 になる問題／フィルタ適用で結果が目減りする問題（候補を多めに取得）
- 同一本文のチャンクがあると 2 回目以降の ingest が「corpus changed」で失敗する誤検知
- チャンク生成をストリーム化（432,139 チャンクで RSS 1.07 GB → 90 MB、dry-run 10.2 秒 → 3.4 秒）

[0.2.0]: https://github.com/Seduce0068/rag-poc/releases/tag/v0.2.0
[Unreleased]: https://github.com/Seduce0068/rag-poc/compare/v0.2.0...HEAD
