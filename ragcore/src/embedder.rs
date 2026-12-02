//! ingest / query が共有する埋め込み器の選択と呼び出し。
//!
//! - 埋め込み先は `cloud.enabled` のみで決める（`cloud.chat_enabled` は chat 側の設定）。
//! - `Embedder` は所有型へ統一し、large variant を避けるため cloud は `Box` にする。
//! - `embed` はローカル経路へ prefix と検証次元を渡し、クラウド経路では
//!   `CloudClient` 自身の契約（index 検証・prefix 付与なし・usage・retry）を維持する。
//!
//! `unsafe` は使用しない。

use crate::cloud::CloudClient;
use crate::config::Config;
use crate::llama::LlamaClient;

/// 埋め込みクライアントを所有する共通 enum。
///
/// `CloudClient` は `LlamaClient` より大きいため `Box` で保持し、
/// clippy の `large_enum_variant` を回避する。
/// 埋め込みの用途。クラウド経路で `input_type` を切り替える。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmbedRole {
    /// 検索クエリ側。
    Query,
    /// 投入する文書側。
    Passage,
}

/// 埋め込みの取得元。
pub enum Embedder {
    /// llama-server などのローカル互換サーバ。
    Local(LlamaClient),
    /// クラウド API（`RAG_CLOUD_ENABLED=1`）。
    Cloud(Box<CloudClient>),
}

/// クラウド埋め込みを選ぶかどうか（IO を伴わない純粋判定）。
///
/// chat の opt-in (`cloud.chat_enabled`) はここでは見ない。
pub fn use_cloud_embedder(config: &Config) -> bool {
    config.cloud.enabled
}

/// ローカル埋め込みへ渡す検証次元（クラウド経路は `None`）。
///
/// ローカル経路では Qdrant コレクション作成に `config.vector_size` を使うため、
/// 同じ値を埋め込み側でも検証する（fail-close）。
/// クラウド経路は `CloudClient` が `cloud_embed_dimension()` を検証するので渡さない。
pub fn validate_dim_for(config: &Config) -> Option<usize> {
    if use_cloud_embedder(config) {
        None
    } else {
        Some(config.vector_size)
    }
}

impl Embedder {
    /// `Config` から埋め込み器を一度だけ構築する。
    pub fn from_config(config: &Config) -> Result<Self, String> {
        if use_cloud_embedder(config) {
            Ok(Self::Cloud(Box::new(CloudClient::from_config(config)?)))
        } else {
            Ok(Self::Local(LlamaClient::new(
                &config.llama_endpoint()?,
                &config.embed_model,
                config.llama_timeout_secs,
            )))
        }
    }

    /// テキスト列を埋め込み、入力順でベクトルを返す。
    ///
    /// ローカル経路は `prefix` と `validate_dim` をそのまま `LlamaClient` へ渡す。
    /// クラウド経路は旧 Python 契約に合わせ prefix を付与せず、`CloudClient` の
    /// index 検証・次元検証・usage・retry を維持する。
    pub fn embed(
        &self,
        texts: &[&str],
        prefix: Option<&str>,
        validate_dim: Option<usize>,
        role: EmbedRole,
    ) -> Result<Vec<Vec<f64>>, String> {
        let owned: Vec<String> = texts.iter().map(|text| (*text).to_string()).collect();
        match self {
            Self::Local(client) => client.embed(&owned, prefix.unwrap_or_default(), validate_dim),
            Self::Cloud(client) => {
                let input_type = match role {
                    EmbedRole::Query => client.input_type_query(),
                    EmbedRole::Passage => client.input_type_passage(),
                };
                let vectors = client.embed(&owned, input_type)?;
                // `CloudClient` は設定由来の次元を既に検証している。呼び出し側が
                // 明示的に次元を渡した場合のみ、追加の防御チェックを行う。
                if validate_dim.is_some_and(|dim| vectors.iter().any(|vector| vector.len() != dim))
                {
                    return Err("埋め込みベクトルの次元が一致しません".to_string());
                }
                Ok(vectors)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CloudConfig;
    use std::path::PathBuf;

    fn test_config() -> Config {
        Config {
            corpus_dir: PathBuf::from("docs"),
            allow_external_corpus: false,
            collection: "c".to_string(),
            llama_server_url: "http://127.0.0.1:8090".to_string(),
            llama_chat_url: "http://127.0.0.1:8090".to_string(),
            qdrant_url: "http://127.0.0.1:6333".to_string(),
            allow_remote_endpoints: false,
            ingest_checkpoint: false,
            ingest_prune: true,
            keyword_ngram: false,
            chat_session_id: "ragcore-session".to_string(),
            allowed_endpoint_hosts: Vec::new(),
            embed_model: "qwen2.5:3b".to_string(),
            chat_model: "qwen2.5:3b".to_string(),
            vector_size: 2048,
            chunk_size: 800,
            chunk_overlap: 100,
            top_k: 10,
            question_max_chars: 2000,
            rerank_max_docs: 5,
            rerank_prompt_style: "strict".to_string(),
            embed_prefix_query: String::new(),
            embed_prefix_passage: String::new(),
            llama_timeout_secs: 300.0,
            qdrant_timeout_secs: 300.0,
            answer_timeout_secs: 60.0,
            cloud: CloudConfig {
                enabled: false,
                chat_enabled: false,
                base_url: "https://opencode.ai/inference/go/openai/v1".to_string(),
                embed_model: String::new(),
                embed_dimension: None,
                model: "deepseek-v4.1-flash".to_string(),
                timeout_secs: 60.0,
                api_key: None,
                api_key_name: None,
                encoding_format: None,
                input_type_query: None,
                input_type_passage: None,
            },
        }
    }

    /// 旧 ingest の `embedder_selection_follows_cloud_enabled_flag` を移行。
    #[test]
    fn embedder_selection_follows_cloud_enabled_flag() {
        let mut config = test_config();
        assert!(!use_cloud_embedder(&config));
        // ローカル経路は HTTP を送らずに生成できる。
        assert!(matches!(
            Embedder::from_config(&config),
            Ok(Embedder::Local(_))
        ));

        config.cloud.enabled = true;
        assert!(use_cloud_embedder(&config));
    }

    /// 旧 query の `embedder_kind_follows_cloud_enabled_flag` を移行。
    /// chat opt-in だけでは埋め込み先は変わらないことを確認する。
    #[test]
    fn embedder_kind_follows_cloud_enabled_flag() {
        let mut config = test_config();
        assert!(!use_cloud_embedder(&config));
        config.cloud.chat_enabled = true;
        assert!(!use_cloud_embedder(&config));
        config.cloud.enabled = true;
        assert!(use_cloud_embedder(&config));
    }

    /// 旧 ingest の `local_validate_dim_is_passed_only_for_local_path` を移行。
    #[test]
    fn local_validate_dim_is_passed_only_for_local_path() {
        let mut config = test_config();
        assert_eq!(validate_dim_for(&config), Some(2048));
        assert_eq!(validate_dim_for(&config), Some(config.vector_size));

        config.cloud.enabled = true;
        config.cloud.embed_dimension = Some(4096);
        assert_eq!(validate_dim_for(&config), None);
    }

    /// 旧 query の `dense_validate_dim_is_local_only` を移行。
    #[test]
    fn dense_validate_dim_is_local_only() {
        let mut config = test_config();
        assert_eq!(validate_dim_for(&config), Some(config.vector_size));
        assert_eq!(validate_dim_for(&config), Some(2048));

        config.cloud.enabled = true;
        assert_eq!(validate_dim_for(&config), None);
    }
}
