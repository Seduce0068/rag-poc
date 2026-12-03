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

- [x] keyword/hybrid 全件走査のメモリを実測（432k で 1.04 GB、約 2.5 KB/point、dense は 7 MB）し docs に記録

- [x] `validate()` が `RAG_PRESET` を env から読み直していたのを `from_env()` に一本化（手組み Config の環境依存も解消）

- [x] 走査上限の定数（ページサイズ・既定ページ数・env 解釈）が qdrant と doctor で二重定義されていたのを一本化

- [x] `evaluate --baseline` と `compare` の集計源を統一（同じ成果物で判定が食い違う不整合）。回帰ゲートの `error_code` も validation に分類

- [x] 設計文書の「現状の確認（実測）」を現行実装と突き合わせ、解消済み 3 項目（既定コーパス・env/ヘルプ・`--no-answer`）を現在値付きで更新

- [x] `verify-okf.sh` に OKF の時刻規則（`verified.at >= generated.at`、`stale_after`）を警告として追加し、検出力を確認

- [x] CONTRIBUTING が言及していた OKF 検証を実体化（`scripts/verify-okf.sh`、ci-smoke から実行、検出力確認済み）

- [x] ドキュメントの相対リンク・アンカー検査を `scripts/verify-doc-links.sh` として常設化し ci-smoke に組み込み（検出力確認済み）

- [x] README に大規模コーパス（`~/references` 全体）投入の前提を追記し、記載コマンドを実測（432,139 チャンクまで走査）。docs のリンク・アンカー全数検査も 0 件

- [x] 形式 × モードのマトリクス検証を `scripts/verify-output-matrix.sh` として常設化し e2e に組み込み。ヘッダー規則はユニットテストでも固定

- [x] query の 4 モード構成 × 6 形式（24 通り）と他 5 コマンド × 5 形式（25 通り）を機械検証し、全 49 通りで問題なしを確認

- [x] 複数モードの csv/tsv でヘッダー行がモード数だけ重複していたのを修正（`write_hit_rows_with_header`）。Python の csv で 8 列・ヘッダー 1 行を確認しテスト追加

- [x] `doctor` の `qrels_sources` エラーに照合したコーパス名を表示（evaluate は通るのに doctor が落ちる理由が分からなかった）。docs も更新

- [x] `gen-qrels` が heldout に使われない `expected` を生成していたのを修正（スケルトン + `--auto-fill` の 2 箇所）。`auto_filled` マーカーは維持しテストで固定

- [x] `doctor --qrels` の検査を simple の `expected` 欠落にも拡張（`qrels_missing_targets()` に一般化）。両方ある場合は 1 行にまとめて報告

- [x] `doctor --qrels` が heldout の `relevant_sources` 欠落を素通ししていたのを warn で検出（`heldout_without_relevant_sources()` 追加）。heldout 評価の正常系も実測

- [x] `diff-behavior.sh` を実測（一致で exit 0、差分で `[DIFF]` + exit 1）。偽バイナリで検出力も確認

- [x] `--help` を扱わないスクリプトを修正（bench-scale は引数として誤解釈、verify-all は全 11 段実行、e2e-local は unknown argument）。コーパス存在チェックも追加

- [x] `latency_stats` の単位（秒）・キー・`count` の意味を docs に明記。`--repeat` が指標を変えず標本数だけ増やすこと、成果物 22 キーが docs と完全一致することも確認

- [x] 設定不足エラー（`requires RAG_…`）を `validation` に分類。`config` / `doctor` / `ingest` が秘密値を出さないことも実測

- [x] markdown 出力でバッククォート入りファイル名が壊れる問題を修正（`md_code()`、3 箇所）。CSV/TSV のエスケープも実測確認

- [x] `doctor` の走査上限案内「above N」を「to at least N」に修正。43 万 point で 1688 打ち切り / 1689 完全の境界を実測し記録

- [x] `evaluate` の要約に走査打ち切りの警告行を追加（43 万 point で dense 1.000 / keyword 0.000 という実例を docs に記録）

- [x] `~/references` 全体（432,139 チャンク）を実投入し規模特性を実測（151 秒 / RSS 92 MB、keyword は打ち切り 0.46 秒 vs 完全 7.1 秒）。docs に指針を追記

- [x] 走査上限のエラーに天井値（200000 / 64）を併記し、段階的な失敗の繰り返しを防ぐ。定数参照なので天井変更時に自動追従

- [x] 非 UTF-8 ファイルのエラー文に `--skip-unreadable` の案内を追加（`~/references` のような修正不能なコーパス向け）。docs も更新

- [x] 性能表を再測定して更新（走査+チャンク化 27.5 秒 / 167 MB、query は dense 10ms・keyword 810ms・hybrid 390ms）。`~/references` は走査上限と非 UTF-8 ファイルで止まることを明記

- [x] `ragcore/README.md` のモジュール表の欠落 6 件を補完し検証コマンドを更新。`verify-docs-surface.sh` にモジュール表の網羅性検査を追加（検出力確認済み）

- [x] `fuzz-cli.sh` を 53 ケースに拡張（format 全値・数値系 env 8 種の異常値・出力先ディレクトリ）。走査上限を query で叩いていた誤りも修正

- [x] `scripts/fuzz-cli.sh` を追加（38 通りの異常系で panic と未分類 error_code を検出）し ci-smoke に組み込み。初回で見つかった 7 件の `unknown` を validation に分類

- [x] チェックポイント書込失敗時に ingest が成功する挙動を docs に追記。`--yes`/`--recreate`/`--allow-empty` の各ガードと dry-run の `to_prune` 精度も実測

- [x] CONTRIBUTING の検証手順に `verify-all.sh` への導線を追加（個別 6 コマンドだけだと shellcheck・docs drift・e2e が抜ける）。`release-check.sh` / `audit.sh` の動作も確認

- [x] `verify-env-docs.sh` に README の環境変数表の検証を追加（実装が読まない変数を検出）。検出力も確認

- [x] e2e に `doctor` の実 Qdrant 検証を追加（従来は skip のまま CI を通っていた）。失敗検出も確認済み

- [x] 既存コレクションの次元不一致を埋め込み前に検出（`QdrantClient::collection_vector_size()` 追加、dry-run でも検査、`--recreate` は対象外）

- [x] stdin op モードの欠損フィールド（`missing …`）を `validation` に分類。`unknown op` と併せて op モードの入力誤りが全て validation になった

- [x] `evaluate --baseline` に query 成果物を渡すと回帰ゲートが黙って無効化されていたのを、評価前の検証でエラーに（同一パス検査との順序も既存テストに合わせて調整）

- [x] `query --input` に評価成果物（`hits` 無し）を渡すと素通ししていたのをエラーにし、代わりの使い方を案内。バッチ経路・`--input` 経路の検証順も実測

- [x] 空文字のメタデータフィルタを拒否（`--source-exclude ""` が全件除外、`--heading-contains ""` が見出し無しを除外という破壊的挙動）。3 オプションをテストで固定し docs も更新

- [x] `--modified-before` の検証漏れを修正（ゼロ埋めでない日付が黙って無視され、辞書順比較で誤った結果を返していた）。両方向を統一検証しテストで固定

- [x] env var を全件監査し、`RAG_QDRANT_MAX_SCROLL_PAGES` が不正値・範囲外を黙って既定にしていたのを修正（6 ケースをテストで固定）。他の直接読み取りは一貫していた

- [x] `RAG_EVAL_REPEAT` の解釈できない値が黙って既定値になる問題を修正（他と同様にエラー、範囲外はクランプ、空文字は未設定）。5 ケースをテストで固定

- [x] 分類漏れ検査の対象を日本語メッセージに確定し、`#[cfg(test)]` 以降を除外。英語は「エラーでない文字列」が多く機械判定に不向きと判断し、理由を docstring に記録

- [x] 日本語エラーメッセージの分類漏れを機械検出するテストを追加（ソース走査 + 分類関数）。7 件を新たに分類し、検査自身のバグ 2 件も修正

- [x] 日本語エラーメッセージ 9 件が `unknown` だったのを分類（応答不正 5 件 → invalid_response、URL/入力 2 件 → validation）。分類関数に実際に通して確認しテストで固定

- [x] 走査上限（件数・深さ）のエラーを `validation` に分類（日本語メッセージのため英語パターンで拾えていなかった）。`__staging` 予約名と `RAG_SCAN_EXCLUDE` の動作も実測

- [x] `--recreate` の昇格で全 point を clone していたのを除去し、最大メモリを 420 MB → 206 MB に削減（41k チャンク）。通常 ingest 29 MB との対比を docs に記録

- [x] `doctor` の未使用コレクション一覧が 1,092 文字の 1 行になっていたのを、先頭 10 件 + `(+N more)` に制限（185 文字）。docs も更新

- [x] CLI テストの環境依存（`source .env` 後・llama-server 稼働時に落ちる）を `bin_command()` で解消（62 箇所）。`--dry-run` の時間見積りを幅表示に変更

- [x] `--questions-file` が 1 件の失敗で全出力を失う問題を修正（per-question/mode で報告して続行、成功分を出してから exit 1）。docs とテストを追加

- [x] README クイックスタートを逐語実行して正常動作を確認。docs の記述 2 件（`summary` が空・text の degraded 行）を実装に合わせて修正／実装を追加

- [x] `compare` の比較不能条件に `truncated_queries` を追加（劣化と同じく不完全な候補集合に基づく指標のため）。テストと docs を更新

- [x] `compare` の比較不能条件に `degraded_queries` を追加（劣化による差分を回帰と誤判定しない）。古い成果物・同条件の劣化は咎めないことをテストで固定

- [x] `evaluate` 成果物に `degraded_queries` を追加（検索経路の一部が失敗した行数）。要約が「満点」に見える問題を解消し、docs・テストを更新

- [x] 複数モードで 1 つ失敗すると全体がエラーになっていたのを修正（per-mode の degraded/errors に載せ、他モードの結果は返す。全失敗時のみ exit 1）。docs 追記と e2e 検査を追加

- [x] `errors[]` の 7 キー・分類（connection/retryable）・マスク・docs 記載をテストで固定。degraded 時の実出力も docs どおりであることを実測

- [x] 主要エラー経路を総点検し、`unknown` に落ちていた 3 件（JSON 不正・不明 op・日本語の次元不一致）を validation に分類。日本語メッセージが分類パターンから漏れる問題も解消

- [x] ロック競合を `busy` / `retryable: true` に分類（待てば通るのに再試行不可だった）。`already exists` 系を validation に。docs の分類表に追記しテストで固定

- [x] 接頭辞なしの 7 変数すべてに `RAG_` 別名を用意（共通ヘルパで自動解決、認証・接続先は対象外）。docs を併記に更新し、env ドリフト検査を 54 変数に拡張

- [x] `RAG_CHUNK_SIZE` / `RAG_CHUNK_OVERLAP` が黙って無視される問題を修正（別名として受理、接頭辞なしより優先）。docs を併記に更新し、環境変数ドリフト検査を 49 変数に拡張

- [x] フィルタ境界の仕様を実測してテストで固定（min-score の等値 / modified-after・before の日付包含 / after+before 同日 / top-k 0）。docs の表現と実装が一致していることを確認

- [x] 複数モード JSON の docs を実装に合わせ（`errors` は配列、`any_truncated`/`degraded`/`meta` を明記）し、e2e でキー一致を検査。`query` の 3 形態すべてが対象に

- [x] `compare --format json` のスキーマを docs に追記し、キー集合 + docs 記載のテストを追加。全 JSON コマンドの成果物契約が docs とテストで結び付いた

- [x] `query` 成果物のトップレベル 3 キー + hit 10 キーが docs に載っているかのテストを追加（`--input` 経由で Qdrant 不要）。docs からキーを消すと FAILED することを確認

- [x] `evaluate` 成果物キーが docs に載っているかのテストを追加（mutation は「元の文字列を含まない語」に置換する原則も記録）

- [x] docs の `evaluate` 成果物キー記述を実態（21 キー、`repeat`/`latency_stats`/`usage` を含む）に修正。`gen-qrels --heldout-limit` と `evaluate --repeat` の端の挙動も実測

- [x] バイナリ解決の規約を `scripts/verify-script-paths.sh` で強制（lib-bin.sh 経由 or `# release-only:` 宣言）。`verify-cli-docs` / `verify-all` も共通ライブラリへ移行し、違反検出を実測

- [x] `BIN` 解決を `scripts/lib-bin.sh` に集約し、3 スクリプトを移行。debug のみの環境で ci-smoke 11 項目が通ることを確認し、bench-scale は release 固定の理由を明記

- [x] `scripts/verify-checks.sh` を追加し、docs を壊した一時コピーで 3 種の検査が失敗すること・正常なら成功することを CI（ci-smoke）で毎回検証

- [x] `--format` / `--mode` の許容値が docs に載っているかの検査を追加（3 回空振りして検査側を直し、`tsv` 除去で検出を確認）

- [x] 出力先の作法を 6 コマンド一括で検証するテストを追加し、`stats` の検査順（接続より先）を修正。docs に残っていた「自動作成」の古い記述も修正

- [x] `[profile.release]` を追加してバイナリを 23% 削減（6.53 → 5.00 MB、速度は同等）。依存の実使用・cargo audit（脆弱性 0）・重複依存・ライセンス整合も確認

- [x] テストの一時ディレクトリ衝突を構造的に防止（`temp_dir` / `temp_path` を呼び出しごとに一意化）。わざと衝突させても 48 件成功することを実測

- [x] 出力先の扱いを全コマンドで統一（親なしは走査前にエラー / 上書き警告 / 原子的置換）。`ingest --summary` の自動作成を廃止し、`stats --output` の OS エラー垂れ流しを修正して docs に規則を明記

- [x] `ingest --summary` の非原子的書き込みを統一（親ディレクトリ自動作成は維持して退行を回避）。ユーザー向け出力は全て `temp → fsync → rename` になった

- [x] `evaluate --csv` を他の出力と同じ作法（原子的置換 + 上書き警告）に統一し、CSV 先の検査を検索前に移動。`RAG_CHECKPOINT_PATH`・コレクション別 checkpoint が `doctor` に正しく反映されることも実測

- [x] 旧版 checkpoint を `doctor` が error 報告していたのを修正（版違い → Outdated → skip、破損のみ error）。3 状態をテストで固定し、既定環境で `[skip]` になることを実測

- [x] `doctor --qrels` の二重報告（qrels と qrels_sources が同じ文言）を解消し、後者を skip に。docs の「素の gen-qrels 生成物は doctor を通る」という誤記を実測に基づいて修正

- [x] CI の検査 8 種を mutation で一通り検証し、すべて検出力があることを確認。hits スキーマのキー一致検査を e2e に追加（期待リストを崩すと exit 1）

- [x] `--help` に説明の無い引数（query --top-k / evaluate --qrels・--output）を修正し、CI に検出を追加（最初の実装は検出力ゼロで、書き直して有効性を確認）。41k 規模の同時 ingest ロックも実測

- [x] 中断復旧の 3 シナリオ（recreate 中断→通常/recreate 再実行、不完全ジャーナル、有効ジャーナルのマージ、未知スキーマ）を実測し、すべて安全側に収束することを確認。docs に staging 残骸の扱いを追記

- [x] 中断→再実行で 4 点欠落するバグを修正（checkpoint キーが同一本文のチャンクで衝突）。キーに `chunk_index` を追加し版を上げ、kill→復旧で 41,311 点が完全一致することを ID 比較まで実測

- [x] 41k（25,600 超）で差分投入 + prune + チェックポイントの整合性を実測。20 ファイル削除 → `pruned=478` で点数一致、幽霊ヒットなし、再投入の埋め込み 0 件を確認

- [x] 25,600 件超で `--recreate` が必ず失敗する問題を修正（promote/prune/verify の全件走査が既定の scroll 上限で打ち切られていた）。失敗理由を stderr に出し、進捗表示も 2,582 行 → 7 行に間引き

- [x] `evaluate` の要約に失敗クエリ（最大 3 件・simple と heldout の両方）を追加。平均だけでは改善対象が分からない問題を解消し、単体テストで固定

- [x] 検証を `scripts/verify-all.sh` に集約（fmt / build / test / clippy / rustdoc / markdownlint / shellcheck / ci-smoke / docs drift / e2e / secrets）。`pipefail` で失敗を見落とさないことを、テストを壊して exit 101 で止まることで確認

- [x] `doctor --output` を追加（他コマンドと同じ上書き警告 + 原子的置換）。CI ログで gates/e2e-qdrant/msrv の全チェックが実際に走っていることも確認

- [x] `ci-smoke.sh` が release 前提で `verify-cli-docs.sh` を常にスキップしていた（CI では未実行）のを修正。`BIN` を呼び出し元から渡す形に統一し、debug のみの状況でも検査が効くことを実測

- [x] オラクルの検出力チェックを `scripts/verify-oracles.sh` として自動化し、`e2e-local.sh` から毎回実行（正常系一致 + 2 種の改ざんで exit 1）。質問の空振りと前置き代入の罠も修正

- [x] 独立検証スクリプト（verify-metrics / verify-filters）の検出力を mutation で確認。出力を改ざんすると NG で exit 1 になることを実証し、CONTRIBUTING に検証手順を記載

- [x] スクリプト 12 本を shellcheck で点検（指摘 1 件 → 0 件）。`ci-smoke` に組み込み、未導入環境ではスキップ。検出可能なことも mutation で確認

- [x] `query` / `config` / `stats` / `doctor` の JSON キーを docs と突き合わせ、`stats` の `configured_vector_size` / `matches_configured` と `doctor` の `checks` が未記載だったのを追記。`config` のキー集合 22 件を CLI テストで固定

- [x] `evaluate` 成果物のスキーマ（トップレベル 21 キー・行 12 キー・heldout 行差分）を reference に追加し、`artifact_key_set_is_documented` でキー集合を固定。キー変更時に docs 更新を強制

- [x] doctor の検査名（10）と `error_code`（6）の docs 一致を `scripts/verify-docs-surface.sh` で CI 化。drift 検査 3 本（CLI フラグ / 環境変数 / 面）が `gates` で毎回走る

- [x] 実装と docs の突き合わせを継続: `doctor` の `warn` ステータスが説明に無かったのを修正。doctor の検査名 10 件と分類パターン 30 件がコードと一致することを機械的に確認

- [x] `error_code` の docs 表と実装を突き合わせ、`validation` が docs 未記載かつ実メッセージに不一致（常に unknown）だったのを修正。判定パターンを実際の CLI 文言に合わせ、connection/auth/timeout の分類が変わらないことを実測

- [x] docs の既定値表 28 行を `config` の実効値と突き合わせ（不一致 0）。診断に必要なフラグ（allow_external_corpus / allow_remote_endpoints / allowed_endpoint_hosts / chat_session_id / cloud.timeout・encoding_format）が未公開だったので追加し、秘密非混入もテストで固定

- [x] 環境変数の docs↔実装ドリフト検査 `scripts/verify-env-docs.sh` を追加（幽霊変数・未記載の両方向、OS 由来は除外）し CI に組み込み。現状差分 0 件（47 変数）

- [x] `--help` と `docs/reference.md` のフラグを両方向で突き合わせる `scripts/verify-cli-docs.sh` を追加し CI に組み込み（現状差分 0）。`doctor` の Qdrant 接続失敗メッセージの二重案内を整理

- [x] README のコピペ例がシェルとして壊れる（`export KEY=<SET_ME>`）のを修正し、設計の 3 シナリオのうち未記載だった「埋め込みだけクラウド（検索専用）」をシナリオ 3 として追加。各構成の設定検証を実測

- [x] README のクイックスタートを新規利用者として逐語実行。`init --preset local` が存在しない `<SET_ME>` を探させていたのを修正し、CLI テストで両方向（local は出さない／クラウドは出す）を固定

- [x] 4 プリセットで `init` → `source` → `config` を通し、cloud 系 3 プリセットが **source 不能**（`<SET_ME>` がリダイレクト扱い）だったのを引用で修正。プレースホルダのままなら設定検証で明示エラー。回帰テスト 2 件

- [x] `compare` と同じ条件不一致の判定を `evaluate --baseline` にも適用。3 通り（一致/別 qrels/別コレクション）を実測し、CLI テストを追加

- [x] `compare` が条件の違う成果物（別 qrels / 別コレクション / 別コーパス）を無警告で比較し誤った regression を出していたのを修正。`incomparable_reasons` で判定し stderr 警告、単体テストを追加

- [x] heldout の採点入力 `relevant_sources` を実装で確認（`expected` は採点に使わない）。空だと無警告で nDCG 0.000 になる問題を修正し、行数つきで警告。docs のフィールド表に「唯一の採点入力」と明記

- [x] 不正 qrels 8 パターンのメッセージを点検。`expected` が空だと無警告で `recall 0.000` になる問題を修正し、行数つきで警告。docs とテストを更新

- [x] `doctor` が「点数 > keyword 走査上限（既定 25,600）」を検出せず緑を返していたのを修正。`warn` ステータスを新設し、必要な `RAG_QDRANT_MAX_SCROLL_PAGES` を hint に出す（終了コードは 0 のまま）

- [x] `evaluate` が走査打ち切りのある候補集合で指標を出しても無警告だったのを修正。成果物に `truncated_queries` を追加し 0 より大きければ stderr 警告。上限引き上げで 0 になることを実測

- [x] keyword 走査の打ち切り（既定 100 ページ × 256 = 25,600 points）が text 出力で不可視だったのを修正。単一/複数/questions-file の全経路で stderr 警告し、reference に具体点数を明記。上限引き上げで警告が消えることも実測

- [x] 実コーパス規模（21,070 ファイル / 432k チャンク）で dry-run と投入を実測。`keyword` が全件 scroll のため O(n)（41k で 450 ms、`dense` は 4 ms）、差分再投入は 0.70 秒。reference に「規模と性能の実測」節を追加

- [x] ドキュメント整合レビュー（cy16-b）の指摘 4 件を実装と突き合わせて全件反映。`--input` の適用範囲、`--auto-fill` が simple も埋めること、接続失敗メッセージの期待値、`ragcore/README.md` の `config` 欠落

- [x] テスト実効性レビュー（cy16-a）の指摘 6 件を実コードで再検証し 5 件採用。名前と実体が違うテストの改名・統合、終了コードのみの検証をメッセージと分類まで強化、config の重複 3 本を既定値検証つき 1 本に統合

- [x] README の一連フローを最新リリースバイナリで再実行し回帰なしを確認。`ingest --summary` に `embedded` / `skipped` を追加（差分投入の実効値が見えるように）

- [x] `ingest` の失敗モード（Qdrant 停止 / llama 停止 / コーパス不在）の診断を改善。接続失敗を `error_code: connection, retryable: true` に分類し、確認すべき設定名を含める。日本語文言も分類器で認識

- [x] コレクション不在時に `query`（dense/keyword/hybrid）が生の `HTTP 404` を返していたのを、`stats`/`doctor` と同じ「run ingest first」文言に統一。hybrid では両経路の errors に反映されることを確認

- [x] 不正な環境変数 15 種で panic が起きないこと（すべて exit 1 で理由付き）を確認。`config` の出力に実際に効く設定（rerank・モデル名・タイムアウト・question_max_chars）を追加し、秘密値を含まないことを確認

- [x] ファイル出力の原子性を全経路で統一（`ragcore::fsutil` に一本化）。一時ファイル → flush → fsync → rename とし、失敗時はパスと OS 理由を添える。6 経路で実測し、一時ファイルが残らないことを確認

- [x] 全サブコマンドの `--output` / `--csv` を点検し、書き込み失敗時のメッセージに OS 理由を追加。`evaluate` は検索前に出力先ディレクトリを検査するよう変更（失敗の早期化）

- [x] `query --input` がフィルタ・`--top-k` を黙って無視していたバグを修正。`modified` のバイト境界スライスを文字単位に変更（マルチバイトで panic しない）。両方の回帰テストを追加

- [x] 一括検索の形式ガードが逆で、`--format` を付けない既定の使い方が常に失敗していたのを修正（未指定なら JSONL、明示時のみエラー）。誤った前提の既存テストを 2 件に分割し、プレーンな質問ファイルで通しを実測

- [x] `compare` の回帰ゲートを実成果物で検証（劣化 -0.167 に対ししきい値 0.1 で exit 1、0.2 で exit 0、混在入力はエラー）。ヒット差分が無いときに無出力だったのを `no hit differences (N hits compared)` と明示するよう修正

- [x] stdin JSON op モードの全 11 種を検証。`fingerprint` が不正入力を黙って空文字にするバグ（内容がハッシュに反映されない）と、`op` 欠落時の分かりにくいメッセージを修正。`ci-smoke` に全 op のスモークを追加

- [x] rustdoc を警告付きで検証（リンク切れ 1 件修正、`docs/index.md` の未掲載文書を追加）。公開 API の `missing_docs` を 93 → 0 件にし、`#![deny(missing_docs)]` と `ci-smoke` の `cargo doc` で固定

- [x] README のクイックスタートを通しで実行（init→doctor→ingest→query→gen-qrels→evaluate まで完走）。`--corpus-dir` がリポジトリルート基準で `--qrels` と基準が違う罠に対し警告を追加し、README に注意書きを追記

- [x] `gen-qrels` に `--allow-external-corpus` を追加し、`--auto-fill` が simple_queries も下書き、生成 qrels の `id` を相対パス由来に（同名ファイル衝突を解消）。`gen-qrels --auto-fill` → `evaluate` の通しを実測

- [x] クラウド経路: HTTP 401/403/429/5xx を再試行可否まで含めて分類、接続失敗の文言を分類器に合わせ（実測 `error_code: connection, retryable: true`）、`RAG_CLOUD_CHAT_ENABLED=1` 時の `RAG_CLOUD_MODEL` 空文字を拒否

- [x] rerank 失敗時に元スコアが 0 になるドキュメント違反を修正。フィルタ適用で結果が目減りする問題を修正（フィルタ指定時は候補を top_k×8・上限500 で取得し、フィルタ後に top_k へ絞る）

- [x] 評価指標（recall / nDCG@10）を独立実装（`scripts/verify-metrics.py`）で再計算し、5 パターンの qrels で一致を確認。simple と heldout の集計分離、正解重複のユニーク化も検証

- [x] フィルタ・並べ替えの意味論を独立実装（`scripts/verify-filters.py`）と突き合わせ、2 コーパスで件数・並び順が完全一致することを確認。`--modified-after`/`--modified-before` が当日を含むことも実測

- [x] 同一本文チャンクで 2 回目以降の ingest が誤検知で失敗するバグを修正（スキップ数をチャンク単位に）。スクリプト群の失敗診断を改善（cargo 有無、スタブ起動ポーリング、Qdrant 表示、/usr/bin/time、差分ハーネスのバイナリ検証と JSON 構造比較）

- [x] 差分検証ハーネス `scripts/diff-behavior.sh` を追加（config/doctor/stats/query 各形式/evaluate を 2 バイナリで比較、時刻とレイテンシは正規化、リポジトリルートとチェックポイントは隔離）

- [x] チャンク生成をストリーム化（pass 1 で件数・id・キーのみ収集、pass 2 で 16 件ずつ埋め込み→投入）。432,139 チャンクで RSS 1.07 GB → 90 MB、dry-run 10.2 秒 → 3.4 秒。投入件数の不一致は明示エラーにした

- [x] 実規模の性能測定（`~/references` 25,308 ファイル / 432,139 チャンク → 10.2 秒 / RSS 1.07 GB）を `scripts/bench-scale.sh` で再現可能にし、PENDING に記録

- [x] `--recreate` をストリーム化（埋め込みながら staging へ投入、メモリ保持なし）。昇格検証は staging のベクトルの次元・有限性・件数のみで判定し、未使用になった `attach_vectors` / `stored_vectors_match` を削除

- [x] 実データで prune（ファイル削除 → 1 point に減少）と `evaluate --repeat 3`（median/stdev 正常）を検証。フィルタ系 5 フラグと `--allow-external-corpus` / `--skip-unreadable` の CLI テストを追加し、並列実行でロックを取り合う flaky テストを隔離

- [x] `ingest --dry-run` に `embed_batches` と概算時間を追加。チャンク数 17.1/ファイルは chunk_size どおり（中央値 316 / 最大 817 文字）と実測して記録し、方針の不具合ではないと判断

- [x] 実コーパス検証（`~/knowledge` / `~/references`）で 3 件のバグを修正: 新規コレクションでの `--dry-run` 404、読めないファイルで全体失敗（パス表示 + `--skip-unreadable`）、`run_with_options` 経由で checkpoint が無効化され差分が効かない

- [x] 大規模コーパス対応: 走査上限を `RAG_SCAN_MAX_FILES`/`RAG_SCAN_MAX_DEPTH` で設定可能に、除外ディレクトリを拡充し `RAG_SCAN_EXCLUDE` で追加、`ingest --allow-external-corpus` / `--checkpoint`、走査フェーズの 1000 件ごとの進捗、チェックポイントをコレクション別に

- [x] `query` の JSON に `meta`（tool/version/collection/mode）、致命的エラーに `error_code`/`retryable`、`evaluate` の `modes` を実評価モードに修正し `tool_version` 追加、CI に Qdrant サービス + `e2e-local.sh` ジョブを追加

- [x] `scripts/e2e-local.sh`（スタブ埋め込み + 実 Qdrant で ingest→query→evaluate→compare、`--keep`/`--cleanup` 付き）、ci-smoke にスクリプト構文検査、config/stats/compare の CLI テスト 4 件、複数モード JSON に `degraded`/`any_truncated` の集約、`QDRANT_URL` の誤記（`RAG_QDRANT_URL`）を修正

- [x] hybrid/hybrid-rerank の部分失敗を `degraded` で機械判別可能に（JSON + text 警告）、dense 失敗時に keyword への切替案内、cloud 有効時の鍵未設定メッセージを具体化、doctor の config エラーを明示（CLI テスト 3 件追加）

- [x] 実 Qdrant + ローカル埋め込みスタブで E2E 検証（ingest 106 点 → dense/hybrid-rerank 検索 → evaluate → compare）。qrels のプレースホルダを `evaluate` が拒否、`evaluate --mode` で評価モードを限定可能に、qrels のフィールド役割とパス規則を reference に明記、`gen-qrels` の案内文を実態に合わせ、ロックテストの競合を解消

- [x] `doctor` の既定 `--format json` をヘルプと reference で明示、評価スナップショットの位置づけ（正/比較/記録）を PENDING に整理

- [x] `query` の位置引数を任意化（`--input`/`--questions-file` 時）、`--top-k` の範囲検証、バッチでも `--sort`/`--order` を検証、`--json`×`--format` の矛盾を検出、`--yes`/`--allow-empty` 単独時の警告、未使用ヘルパー削除、`.gitignore` に OS/エディタ由来を追加

- [x] 回帰判定を `rate_rows` / `regression_gate` に共通化（`evaluate --baseline` と `compare` が同じ規則）、ingest の状態機械をモジュールドキュメントと reference に明記

- [x] `query` の 3 モード（通常/再描画/バッチ）を reference に明文化し、`--input` と `--questions-file` の同時指定をエラー化（テスト追加）

- [x] nDCG の IDCG を正解の重複除去後に計算、RRF のタイブレークを `str(id)` に統一、dedupe の NaN 比較を防御、`--json` 解決を `effective_format_of` に一本化、reference に指標定義と `--collection` 行を追加

- [x] `iter_chunks` のテストで全チャンク非空と `chunk_index` 連番を検証（分割規則の退行検出を強化）

- [x] doctor の Qdrant エラーを段階別に（構築/接続/読取）、ingest の読取・チャンク化エラーに確認項目、nDCG と latency の指標テスト

- [x] cloud の送信失敗を原因別（timeout/connect）に分類して次手を提示、読み込み/書き込みエラーに対象パス、既存ファイル上書き警告、symlink を読取前に拒否、許可ホストの既定ポート限定、point_id と evaluate のテスト強化

- [x] `main.rs` から出力整形を `render.rs` へ分離（段階 1）、`compare` の欠損モードをエラー化

- [x] 非 UTF-8 パスを fail-close、compare の入力検証（hits 配列・両側の重複キー）、ingest の排他ロック、README の初回フローと init の次手案内

- [x] 運用ドキュメント: 依存更新 PR の受け入れ手順、失敗時の切り分け表、ドキュメント更新対応表、計測の再実行手順、PENDING の週次チェックリストを ci-smoke/audit 基準へ統一

- [x] 新機能のバグ 4 件を修正（`--input --sort` の JSON 出力、compare の重複キー・しきい値、questions-file のフィルタ/ソート/JSONL 固定、auto-fill の上書き防止と報告）と CLI テスト 4 件

- [x] `compare` が query 成果物のヒット差分（added/removed/moved/scored）を出せるようにし、`gen-qrels --auto-fill` を追加。キーワード検索は 81 points で 0.00〜0.02 秒と計測し、改善は保留と判断（PENDING に記録）

- [x] `query --questions-file`（1 行 1 質問の一括検索。JSONL に `question` を付与）

- [x] `compare` に回帰ゲート（`--max-recall-drop` / `--max-ndcg-drop`、超過時 exit 1）と `evaluate` 完了時の stdout 要約

- [x] `config --format json` を構造化 JSON に修正、`compare` の CSV 列名統一と差分 `n/a` 表示、`compare`/`config`/`stats` に `--output`、`query --input` で `--sort` を適用

- [x] `query --input PATH`（保存済み JSON の再整形。text/json/jsonl/markdown/csv/tsv 対応）

- [x] `ingest --dry-run`、`config`（実効設定表示）、フィルタ拡張（`--source-exclude` / `--modified-before`）、`query`/`stats`/`evaluate` の `--collection` 上書き

- [x] `compare` の集計フォールバックを平均化、比較不能入力のエラー化、`n/a` 表示、複数モードでも `--sort/--order` と警告を適用。ci-smoke と README に compare/stats を追加

- [x] `compare` / `stats` / `--sort` を追加、CI に `workflow_dispatch`、`ingest` の昇格処理を `promote_staging` へ分割（286→182 行）

- [x] `compare`（評価結果のモード別差分）、`stats`（コレクション件数・状態・次元）、`query --sort/--order` を追加し、`--top-k` がフィルタ前件数である旨を明記

- [x] `init --preset opencode-go` に埋め込み設定を追加、doctor の embedding 提案をクラウド/ローカルで分岐、skip の hint 表示、checkpoint を原因別判定（schema 古い=skip）、doctor/gen-qrels の CLI テスト、ci-smoke の env 隔離、audit.sh の終了コード、CONTRIBUTING の --locked、reference の --repeat 矛盾

- [x] 出力整形の二重実装を解消（jsonl/csv/tsv を共通の `write_hit_rows` に集約）し、`ingest --summary PATH` で機械可読サマリを出力

- [x] ドキュメント整備: env 表の欠落 2 件、複数モード JSON スキーマ、フラグ総則の矛盾、README/ragcore README、`--json` 方針、reference の役割分割、PENDING の CI 記述、許可リストのポート扱い。Dependabot 設定も追加

- [x] テスト/CI 整備: ci-smoke に `cargo test` と値検証を追加、mktemp+trap 化、cloud リトライ実経路テスト、ingest run 統合テスト、CLI テストの一時ディレクトリ化、markdownlint のバージョン固定、`scripts/audit.sh` 追加（sha2 の yanked を検出し 0.11.3 へ更新）

- [x] prune 打ち切りを fail-close に、checkpoint を prune 成功後に書き込み、`validate()` でクラウド endpoint を完全検証、マスクにキー実値、`RAG_CHAT_SESSION_ID` 検証を追加（stdout 書き込みは既に `emit` が検査済みと確認）

- [x] doctor が `__staging` 残骸を区別表示、未使用テスト別名 34 個を削除、Doctor/Init 分岐を統合、doc コメント修正、昇格検証を集合一致へ強化

- [x] CLI 拡張: `--ngram` / `--no-ngram`、`evaluate --repeat`、`--format` の事前検証、`--max-*-drop` の引数段階検証、`--recreate` の破壊性をヘルプに明記

- [x] checkpoint に payload スキーマ版を持たせ、版が変われば全量再投入に切り替わるようにした（`heading`/`modified` 追加後の旧 payload 残留を防ぐ）

- [x] query の text 出力に `answer_error` を表示（単一・複数モード両方）。`csv`/`tsv`/`jsonl` が回答を含まない仕様も明記
- [x] `doctor` に件数・状態（points_count/status）、checkpoint 健全性チェックを追加し、cloud SKIP の文言をローカル向けに修正
- [x] `evaluate` の `summary.usage` を全反復の合算に修正（RAG_EVAL_REPEAT>1 も反映）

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

## メモ（discovery: R6 で採用しなかった指摘と理由）

- R1-ST03「QdrantClient に同名メソッドが重複定義」は**誤検知**。`scroll_all_with_vector_flag` と `scroll_all_with_vectors_flag` で名前が異なる
- R2-FG02「評価に metadata filter が無い」は**誤検知に近い**。CLI の `--source-prefix` / `--heading-contains` / `--modified-after` で検索後に絞り込める（search 層には無いが利用者には提供済み）
- R2-FG03「クラウド埋め込みが全件を 1 リクエストで送る」は**誤り**。ingest は投入バッチ単位で embed する（`ingest.rs:219`）
- R4-DP01「CI の `@v1` 参照を SHA 固定に」は**方針により却下**。個人リポジトリの CI 委譲は `@v1` を使う規約
- R4-DP01「Rust toolchain 固定なし／Cargo.lock の重複バージョン」は低優先として保留（`rust-toolchain.toml` 追加は別途判断）
- R5-VU02「ingest ログに時刻・所要時間が無い」は既存項目「ingest 完了時の機械可読サマリ」と統合
- R2-FG02「評価指標が recall/nDCG のみ」「qrels が二値のみ」「評価の絞り込み不可」は機能追加提案として保留（実装コスト大）
- R2-FG03「クラウドのレート制御・入力長ガード・キャッシュ・モデル切替」は将来の機能候補として保留
- R4-DP02 の細かな重複指摘（compare_recall/ndcg、source_of、preset_env）は低優先の保守項目として保留
- 観点: R1 ST×3、R2 FG×3（うち 1 体は JSON 以外で返答し不採用）、R3 TQ×2、R4 DP×2、R5 VU×2
- モデル: `iceman-contributor-free`（`beam-free` は前回不調のため不使用）

- R4-CI01「cargo test が CI で走らない」は**却下**。委譲先 `rust-gates.yml@v1` の実行ログに `test cloud::tests::...` が出ており、テストは走っている
- R3-IV01/02「`--output`/`--baseline` のパス検証が無い」は**却下**。ローカル CLI が利用者自身のファイルを読み書きする設計で、権限境界を跨がない
- R1-AR01「main.rs への集中」は**採用保留**。指摘は妥当だが、分割は 1,300 行規模のリファクタで、上記の機能修正より優先度が低い
- R2-ER01/DI01「昇格が非原子的」は**既知の設計**。staging 検証後に upsert し、失敗時は staging を残す。復旧手順の文書化（R4-DR01）として採用した
- R3-DE01/03/04 は「良好」の確認報告であり指摘ではない
- 観点: R1 AR/CF/AP、R2 ER/BV/DI、R3 IV/AU/DE、R4 OB/DR/CI、R5 TS/DC/US（15 観点）
- モデル: `beam-free` は応答不能が続いたため `iceman-contributor-free` に切り替えて完走（15 体中 3 体は起動失敗）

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
