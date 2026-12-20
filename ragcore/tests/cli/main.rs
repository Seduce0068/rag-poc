//! ビルド済みバイナリを直接叩く CLI 統合テスト。
//!
//! ネットワーク（Qdrant / llama-server）に依存しない経路だけを対象にする。

use std::path::PathBuf;
use std::process::Command;

pub(crate) fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_ragcore")
}

pub(crate) fn temp_dir(name: &str) -> PathBuf {
    // 呼び出しごとに一意にする（同じ名前を2つのテストが使うと、片方の後始末が
    // もう片方のファイルを消してしまい、実行順で落ちる再現しにくい失敗になる）。
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unique = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ragcore-cli-test-{}-{name}-{unique}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("temp dir");
    path
}

/// 設定に影響する環境変数を落とした `Command` を作る。
///
/// テストは CI でも手元でも同じ結果になるべきだが、`source .env` した状態で
/// `cargo test` すると RAG_* が漏れて期待と変わる（実際に `RAG_INGEST_PRUNE=0` で
/// dry-run の出力が変わった）。設定系の変数だけ明示的に落とす。
pub(crate) fn bin_command() -> Command {
    let mut command = Command::new(bin());
    for name in [
        "QDRANT_URL",
        "LLAMA_SERVER_URL",
        "LLAMA_CHAT_URL",
        "CHUNK_SIZE",
        "CHUNK_OVERLAP",
        "CHAT_MODEL",
        "EMBED_MODEL",
        "LLAMA_TIMEOUT",
        "QDRANT_TIMEOUT",
        "OPENCODE_API_KEY",
        "OPENCODE_GO_API_KEY",
        // opt-out フラグは「未設定＝有効」が既定なので、環境から漏れると意味が変わる。
        "RAG_INGEST_PRUNE",
        "RAG_INGEST_CHECKPOINT",
        "RAG_ALLOW_EXTERNAL_CORPUS",
        "RAG_VECTOR_SIZE",
        "RAG_TOP_K",
        "RAG_CHUNK_SIZE",
        "RAG_CHUNK_OVERLAP",
        "RAG_CORPUS_DIR",
        "RAG_ALLOW_REMOTE_ENDPOINTS",
        "RAG_ALLOWED_ENDPOINT_HOSTS",
        "RAG_CLOUD_ENABLED",
        "RAG_CLOUD_CHAT_ENABLED",
        "RAG_PRESET",
        "RAG_CHECKPOINT_PATH",
    ] {
        command.env_remove(name);
    }
    command
}

mod part1;
mod part2;
