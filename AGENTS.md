---
type: Playbook
title: "AGENTS.md for rag-poc"
description: "rag-poc 固有の制約・エントリポイント・検証コマンドとグローバル規約との差分。"
tags:
  - agents
  - rag-poc
  - rust
generated:
  by: gemini
  at: "2026-12-18T02:20:00+09:00"
---

## プロジェクト概要

llama.cpp（`llama-server`）またはクラウド埋め込み + Qdrant によるローカル RAG を
Rust のみで実装したライブラリ / CLI リポジトリ（`AGPL-3.0-or-later`）。

- Rust クレート実体は `ragcore/`（`ragcore/Cargo.toml`、`ragcore/Cargo.lock`）。
- ルートの `Cargo.toml` は CI キャッシュ解決用の空 workspace（`exclude = ["ragcore"]`）。
- MSRV は `1.88`（`rust-toolchain.toml` と `ragcore/Cargo.toml` の `rust-version` で同期）。

## グローバル設定との関係

- 共通規約はグローバル `~/.agents/AGENTS.md`（正本）を継承する。
- 本ファイルは本リポジトリ固有の差分のみを記述する。矛盾がある場合は本ファイルを優先する。
- プロジェクト固有のタスクは `todo.md` / `PENDING.md`、仕様・検査面は `docs/reference.md` を正とする。

## プロジェクト固有の制約

- `cargo` コマンドは必ず `--manifest-path ragcore/Cargo.toml`（および可能な限り `--locked`）を指定する。
- `clippy::undocumented_unsafe_blocks` を deny として扱う。`ragcore` は unsafe なし構成を維持する。
- パス基準: `--corpus-dir` はリポジトリルート基準、`--qrels` / `--output` は実行ディレクトリ基準で解決される。
- `doctor` 検査名・`ErrorKind` の `error_code`・`ragcore/src/*.rs` のモジュール追加時は
  `docs/reference.md` と `ragcore/README.md` を同時更新する（`scripts/verify-docs-surface.sh` で検査）。
- `docs/*.md` は OKF フロントマター規約（`scripts/verify-okf.sh`）を満たすこと。

## 検証

```bash
# 静的ゲート + smoke + docs drift + e2e（Qdrant なしの環境は SKIP_E2E=1 を付ける）
bash scripts/verify-all.sh
SKIP_E2E=1 bash scripts/verify-all.sh

# 個別の基本ゲート（CI の rust-gates.yml と同等）
cargo fmt --manifest-path ragcore/Cargo.toml -- --check
cargo build --manifest-path ragcore/Cargo.toml --locked
cargo test --manifest-path ragcore/Cargo.toml --locked
cargo clippy --manifest-path ragcore/Cargo.toml --all-targets --locked -- \
  -D warnings -D clippy::undocumented_unsafe_blocks
bash scripts/ci-smoke.sh
```

CI は `.github/workflows/ci.yml` から `Seduce0068/workflows`（`rust-gates.yml` /
`secret-gates.yml`）へ委譲し、PR / 手動実行時に `e2e-qdrant` と `msrv`（Rust 1.88）を追加検証する。
