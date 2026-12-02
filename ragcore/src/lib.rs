//! RAG PoC の指標計算を Rust で再実装したライブラリ。
//!
//! このファイルはファサード（モジュール宣言と再公開のみ）である。
//! 実装は担当モジュールへ分離した:
//! - `ingest`: `chunk_text` / `point_id`
//! - `search`: `rrf_fuse`
//! - `evaluate`: 評価指標 (`recall_at` / `ndcg_at`) と統計 (`cosine` /
//!   `distribution` / `latency_stats` / `corpus_fingerprint` / `round6`)
//! - `gate`: 公開ゲート (`check_eval_results` / `GateReport`) と日時検証
//!   (`is_rfc3339_utc`)・エラー分類 (`ErrorKind` / `classify_error_message`)
//!
//! `cosine` / `distribution` / `latency_stats` / `round6` は `evaluate.rs` に置いた。
//! 根拠: これらは評価指標と同じ統計計算（6 桁丸め・非有限拒否・スケール処理）を
//! 共有し、`gate.rs` は JSON 契約の検証のみを担う責務分離が明確なため。
//!
//! `unsafe` ブロック・関数・トレイトは一切使用しない。

#![forbid(unsafe_code)]
// 公開 API はすべて rustdoc で説明する（`cargo doc` で欠落を検出できる）。
#![deny(missing_docs)]

pub mod cloud;
pub mod config;
pub mod embedder;
pub mod evaluate;
pub mod fsutil;
pub mod gate;
pub mod ingest;
pub mod llama;
pub mod qdrant;
pub mod query;
pub mod search;

// 後方互換: 既存の `crate::*` / `ragcore::*` 参照をすべて壊さないための再公開。
pub use evaluate::{
    corpus_fingerprint, cosine, distribution, latency_stats, ndcg_at, recall_at, CorpusFingerprint,
    Distribution, LatencyStats,
};
pub use gate::{check_eval_results, classify_error_message, ErrorKind, GateReport};
pub use ingest::{chunk_text, point_id};
pub use search::rrf_fuse;
