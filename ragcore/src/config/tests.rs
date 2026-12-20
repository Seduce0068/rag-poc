use std::sync::Mutex;

/// 環境変数を書き換えるテスト同士が並列で衝突しないよう直列化する。
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// `init` のプレースホルダが残っていたら、認証エラーではなく設定エラーとして弾く。
#[test]
fn placeholder_api_key_is_rejected() {
    let mut config = base();
    config.cloud.enabled = true;
    config.cloud.base_url = "https://opencode.ai/inference/go/openai/v1".to_string();
    config.cloud.embed_model = "text-embedding-3-small".to_string();
    // 次元一致の検査を先に通す（プレースホルダ判定まで到達させるため）。
    config.cloud.embed_dimension = Some(config.vector_size);
    config.cloud.api_key = Some("<SET_ME>".to_string());
    config.cloud.api_key_name = Some("OPENCODE_API_KEY");
    // リモート接続の許可はこの検証より先に要求されるため、ここでも有効にする。
    config.allow_remote_endpoints = true;
    config.allowed_endpoint_hosts = vec!["opencode.ai".to_string()];
    let err = config.validate().expect_err("placeholder must be rejected");
    assert!(err.contains("still the placeholder"), "err: {err}");
    assert!(err.contains("OPENCODE_API_KEY"), "err: {err}");
}

#[test]
fn cloud_endpoint_rejects_non_default_port_for_bare_allowed_host() {
    let mut config = base();
    config.cloud = base_cloud();
    config.allow_remote_endpoints = true;
    config.allowed_endpoint_hosts = vec!["api.example.com".to_string()];
    config.cloud.base_url = "https://api.example.com/v1".to_string();
    assert!(config.cloud_endpoint().is_ok());
    // ホスト名だけ許可した場合、非既定ポートは拒否する（API キー送信先を絞る）。
    config.cloud.base_url = "https://api.example.com:8443/v1".to_string();
    let err = config.cloud_endpoint().unwrap_err();
    assert!(
        err.contains("not in RAG_ALLOWED_ENDPOINT_HOSTS"),
        "err: {err}"
    );
}

use super::*;

fn base_cloud() -> CloudConfig {
    CloudConfig {
        enabled: false,
        chat_enabled: false,
        encoding_format: None,
        input_type_query: None,
        input_type_passage: None,
        base_url: "https://opencode.ai/inference/go/openai/v1".to_string(),
        embed_model: String::new(),
        embed_dimension: None,
        model: "deepseek-v4.1-flash".to_string(),
        timeout_secs: 60.0,
        api_key: None,
        api_key_name: None,
    }
}

fn base() -> Config {
    Config {
        corpus_dir: PathBuf::from("docs"),
        allow_external_corpus: false,
        ingest_checkpoint: false,
        ingest_prune: true,
        keyword_ngram: false,
        chat_session_id: "ragcore-session".to_string(),
        collection: "c".to_string(),
        llama_server_url: "http://127.0.0.1:8090".to_string(),
        llama_chat_url: "http://127.0.0.1:8090".to_string(),
        qdrant_url: "http://127.0.0.1:6333".to_string(),
        allow_remote_endpoints: false,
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
        cloud: base_cloud(),
    }
}

#[test]
fn default_config_is_valid_and_cloud_is_off() {
    let config = base();
    assert!(config.validate().is_ok());
    assert!(!config.cloud.enabled);
    assert!(!config.cloud.chat_enabled);
}

#[test]
fn ruri_requires_768_and_small_chunks() {
    let mut config = base();
    config.embed_model = "kun432/cl-nagoya-ruri-base".to_string();
    config.vector_size = 768;
    config.chunk_size = 300;
    assert!(config.validate().is_ok());

    config.chunk_size = 800;
    assert!(config.validate().is_err());
}

#[test]
fn cloud_chat_alone_is_rejected() {
    let mut config = base();
    config.cloud.chat_enabled = true;
    let err = config.validate().unwrap_err();
    assert!(err.contains("RAG_CLOUD_ENABLED"));
}

#[test]
fn cloud_requires_explicit_model_dimension_and_key() {
    let mut config = base();
    config.cloud.enabled = true;
    config.allow_remote_endpoints = true;
    config.allowed_endpoint_hosts = vec!["opencode.ai".to_string()];
    assert!(config.validate().is_err());

    config.cloud.embed_model = "text-embedding-3-small".to_string();
    config.vector_size = 1536;
    assert!(config.validate().is_err());

    config.cloud.api_key = Some("dummy-test-key".to_string());
    assert!(config.validate().is_ok());
}

#[test]
fn dimension_mismatch_message_names_both_values() {
    let mut config = base();
    config.cloud.enabled = true;
    config.allow_remote_endpoints = true;
    config.allowed_endpoint_hosts = vec!["opencode.ai".to_string()];
    config.cloud.embed_model = "text-embedding-3-small".to_string();
    config.cloud.api_key = Some("dummy-test-key".to_string());
    config.vector_size = 512;
    let err = config.validate().expect_err("mismatch is rejected");
    assert!(err.contains("RAG_VECTOR_SIZE (512)"));
    assert!(err.contains("cloud embedding dimension (1536)"));
    assert!(err.contains("set RAG_VECTOR_SIZE=1536"));
    assert!(!err.contains("dummy-test-key"));
}

#[test]
fn unknown_cloud_model_requires_explicit_dimension() {
    let mut config = base();
    config.cloud.enabled = true;
    config.allow_remote_endpoints = true;
    config.allowed_endpoint_hosts = vec!["opencode.ai".to_string()];
    config.cloud.embed_model = "custom-model".to_string();
    config.cloud.api_key = Some("dummy-test-key".to_string());
    config.vector_size = 512;
    assert!(config.validate().is_err());

    config.cloud.embed_dimension = Some(512);
    assert!(config.validate().is_ok());
}

#[test]
fn opt_out_flags_parse_explicit_values() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let previous = env::var_os("RAG_INGEST_PRUNE");
    for value in ["0", "false", "no", "off"] {
        env::set_var("RAG_INGEST_PRUNE", value);
        assert!(
            !Config::from_env().unwrap().ingest_prune,
            "{value} disables"
        );
    }
    for value in ["1", "true", "yes", "on", ""] {
        env::set_var("RAG_INGEST_PRUNE", value);
        assert!(
            Config::from_env().unwrap().ingest_prune,
            "{value} keeps enabled"
        );
    }
    env::set_var("RAG_INGEST_PRUNE", "abc");
    assert!(Config::from_env().is_err());
    match previous {
        Some(value) => env::set_var("RAG_INGEST_PRUNE", value),
        None => env::remove_var("RAG_INGEST_PRUNE"),
    }
}

#[test]
fn numeric_timeouts_fail_closed() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let previous = env::var_os("RAG_CLOUD_TIMEOUT");
    env::set_var("RAG_CLOUD_TIMEOUT", "abc");
    assert!(Config::from_env().is_err());
    env::set_var("RAG_CLOUD_TIMEOUT", "nan");
    assert!(Config::from_env().is_err());
    env::set_var("RAG_CLOUD_TIMEOUT", "");
    assert!(Config::from_env().is_ok());
    match previous {
        Some(value) => env::set_var("RAG_CLOUD_TIMEOUT", value),
        None => env::remove_var("RAG_CLOUD_TIMEOUT"),
    }
}

#[test]
fn collection_with_reserved_suffix_is_rejected() {
    let mut config = base();
    config.collection = "docs".to_string();
    assert!(config.validate().is_ok());
    config.collection = "docs__staging".to_string();
    let err = config.validate().expect_err("reserved suffix");
    assert!(err.contains("__staging"));
}

#[test]
fn chat_session_id_is_validated() {
    let mut config = base();
    for bad in ["", "with space", "semi;colon", "日本語"] {
        config.chat_session_id = bad.to_string();
        assert!(config.validate().is_err(), "should reject {bad:?}");
    }
    config.chat_session_id = "ragcore-session_1.2".to_string();
    assert!(config.validate().is_ok());

    let mut too_long = base();
    too_long.chat_session_id = "a".repeat(65);
    assert!(too_long.validate().is_err());
}

#[test]
fn top_k_is_capped() {
    let mut config = base();
    config.top_k = 1000;
    assert!(config.validate().is_ok());
    config.top_k = 1001;
    let err = config.validate().expect_err("cap");
    assert!(err.contains("at most 1000"));
}

#[test]
fn dimension_precedence_is_explicit_then_known_table() {
    let mut config = base();
    config.cloud.embed_model = "text-embedding-3-small".to_string();
    assert_eq!(config.cloud_embed_dimension(), Some(1536));
    config.cloud.embed_dimension = Some(512);
    assert_eq!(config.cloud_embed_dimension(), Some(512));
}

#[test]
fn debug_output_redacts_api_key() {
    let mut config = base();
    config.cloud.api_key = Some("DUMMY_SECRET_VALUE".to_string());
    let text = format!("{config:?}");
    assert!(!text.contains("DUMMY_SECRET_VALUE"));
    assert!(text.contains("<redacted>"));
}

#[test]
fn remote_endpoint_requires_opt_in_https_and_allowlist() {
    let mut config = base();
    config.llama_server_url = "http://example.invalid:8090".to_string();
    assert!(config.validate().is_err());

    config.llama_server_url = "https://example.invalid:8090".to_string();
    assert!(config.validate().is_err());

    config.allow_remote_endpoints = true;
    config.allowed_endpoint_hosts = vec!["opencode.ai".to_string()];
    assert!(config.validate().is_err());

    config.allowed_endpoint_hosts = vec!["example.invalid:8090".to_string()];
    assert!(config.validate().is_ok());
}

#[test]
fn cloud_endpoint_must_use_https() {
    let mut config = base();
    config.cloud.enabled = true;
    config.cloud.base_url = "http://example.invalid/v1".to_string();
    config.cloud.embed_model = "text-embedding-3-small".to_string();
    config.vector_size = 1536;
    config.cloud.api_key = Some("dummy".to_string());
    assert!(config.validate().is_err());
}

/// 相対パスはリポジトリルート基準（cwd 基準ではない）。
#[test]
fn resolve_corpus_dir_ignores_cwd_for_relative_paths() {
    let resolved =
        resolve_corpus_dir_inner(Path::new("corpus-subset"), Path::new("/repo"), true, None)
            .unwrap();
    assert_eq!(resolved, PathBuf::from("/repo/corpus-subset"));
}

#[test]
fn resolve_corpus_dir_anchors_relative_paths_to_repo_root() {
    let resolved =
        resolve_corpus_dir_inner(Path::new("docs"), Path::new("/repo"), false, None).unwrap();
    assert_eq!(resolved, PathBuf::from("/repo/docs"));
}

#[test]
fn resolve_corpus_dir_normalizes_dot_and_parent_components() {
    let resolved = resolve_corpus_dir_inner(
        Path::new("/repo/a/../docs/./x"),
        Path::new("/repo"),
        false,
        None,
    )
    .unwrap();
    assert_eq!(resolved, PathBuf::from("/repo/docs/x"));
}

#[test]
fn resolve_corpus_dir_rejects_external_path_without_opt_in() {
    let err = resolve_corpus_dir_inner(
        Path::new("/outside/corpus"),
        Path::new("/repo"),
        false,
        None,
    )
    .unwrap_err();
    assert!(err.contains("RAG_ALLOW_EXTERNAL_CORPUS=1"));
    assert!(!err.contains("/outside/corpus"));
}

#[test]
fn resolve_corpus_dir_allows_external_path_with_opt_in() {
    let resolved =
        resolve_corpus_dir_inner(Path::new("/outside/corpus"), Path::new("/repo"), true, None)
            .unwrap();
    assert_eq!(resolved, PathBuf::from("/outside/corpus"));
}

#[test]
fn resolve_corpus_dir_does_not_treat_sibling_prefix_as_inside() {
    let err = resolve_corpus_dir_inner(
        Path::new("/repo-evil/docs"),
        Path::new("/repo"),
        false,
        None,
    )
    .unwrap_err();
    assert!(err.contains("RAG_ALLOW_EXTERNAL_CORPUS"));
}

#[test]
fn resolve_corpus_dir_expands_user_home() {
    let home = std::ffi::OsStr::new("/home/test-user");
    let resolved = resolve_corpus_dir_inner(
        Path::new("~/corpus"),
        Path::new("/home/test-user"),
        false,
        Some(home),
    )
    .unwrap();
    assert_eq!(resolved, PathBuf::from("/home/test-user/corpus"));
}

#[test]
fn config_method_uses_env_backed_repo_root() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let config = base();
    let resolved = config.resolve_corpus_dir(Path::new("docs")).unwrap();
    assert_eq!(resolved, repo_root().join("docs"));
}

#[test]
fn validate_does_not_apply_corpus_scope() {
    let mut config = base();
    config.corpus_dir = PathBuf::from("/outside/corpus");
    assert!(config.validate().is_ok());
}

#[test]
fn endpoint_accessors_accept_loopback() {
    let mut config = base();
    assert_eq!(
        config.llama_endpoint().unwrap().url(),
        "http://127.0.0.1:8090"
    );
    assert_eq!(
        config.llama_chat_endpoint().unwrap().url(),
        "http://127.0.0.1:8090"
    );
    assert_eq!(
        config.qdrant_endpoint().unwrap().url(),
        "http://127.0.0.1:6333"
    );
    config.cloud.base_url = "https://127.0.0.1:8443/v1".to_string();
    assert_eq!(
        config.cloud_endpoint().unwrap().url(),
        "https://127.0.0.1:8443/v1"
    );
}

#[test]
fn endpoint_accessors_reject_remote_without_opt_in() {
    let mut config = base();
    config.llama_server_url = "https://example.invalid:8090".to_string();
    config.llama_chat_url = "https://example.invalid:8090".to_string();
    config.qdrant_url = "https://example.invalid:6333".to_string();
    assert!(config.llama_endpoint().is_err());
    assert!(config.llama_chat_endpoint().is_err());
    assert!(config.qdrant_endpoint().is_err());

    config.allow_remote_endpoints = true;
    config.allowed_endpoint_hosts = vec!["opencode.ai".to_string()];
    config.allowed_endpoint_hosts = vec![
        "example.invalid:8090".to_string(),
        "example.invalid:6333".to_string(),
    ];
    assert!(config.llama_endpoint().is_ok());
    assert!(config.llama_chat_endpoint().is_ok());
    assert!(config.qdrant_endpoint().is_ok());
}

#[test]
fn cloud_endpoint_rejects_loopback_http() {
    let mut config = base();
    config.cloud.base_url = "http://127.0.0.1:8080/v1".to_string();
    let err = config.cloud_endpoint().unwrap_err();
    assert!(err.contains("https"));
}

#[test]
fn validated_endpoint_converts_to_string() {
    let config = base();
    let endpoint = config.llama_endpoint().unwrap();
    let owned: String = endpoint.into();
    assert_eq!(owned, "http://127.0.0.1:8090");
}

#[test]
fn negative_timeouts_are_rejected_without_values() {
    let fields = [
        (
            "LLAMA_TIMEOUT",
            (|c: &mut Config| c.llama_timeout_secs = -1.0) as fn(&mut Config),
        ),
        (
            "QDRANT_TIMEOUT",
            (|c: &mut Config| c.qdrant_timeout_secs = -1.0) as fn(&mut Config),
        ),
        (
            "RAG_CLOUD_TIMEOUT",
            (|c: &mut Config| c.cloud.timeout_secs = -1.0) as fn(&mut Config),
        ),
        (
            "RAG_ANSWER_TIMEOUT",
            (|c: &mut Config| c.answer_timeout_secs = -1.0) as fn(&mut Config),
        ),
    ];
    for (name, set) in fields {
        let mut config = base();
        set(&mut config);
        let err = config.validate().unwrap_err();
        assert!(err.contains(name), "missing {name} in error: {err}");
        assert!(!err.contains("-1"), "value leaked into error: {err}");
    }
}

#[test]
fn zero_and_non_finite_timeouts_are_rejected() {
    for value in [0.0, f64::NAN, f64::INFINITY] {
        let mut config = base();
        config.llama_timeout_secs = value;
        assert!(config.validate().is_err());
        let mut config = base();
        config.qdrant_timeout_secs = value;
        assert!(config.validate().is_err());
        let mut config = base();
        config.cloud.timeout_secs = value;
        assert!(config.validate().is_err());
        let mut config = base();
        config.answer_timeout_secs = value;
        assert!(config.validate().is_err());
    }
}

#[test]
fn excessive_timeouts_are_rejected_without_values() {
    let fields = [
        (
            "LLAMA_TIMEOUT",
            (|c: &mut Config| c.llama_timeout_secs = 86_401.0) as fn(&mut Config),
        ),
        (
            "QDRANT_TIMEOUT",
            (|c: &mut Config| c.qdrant_timeout_secs = 86_401.0) as fn(&mut Config),
        ),
        (
            "RAG_CLOUD_TIMEOUT",
            (|c: &mut Config| c.cloud.timeout_secs = 86_401.0) as fn(&mut Config),
        ),
        (
            "RAG_ANSWER_TIMEOUT",
            (|c: &mut Config| c.answer_timeout_secs = 86_401.0) as fn(&mut Config),
        ),
    ];
    for (name, set) in fields {
        let mut config = base();
        set(&mut config);
        let err = config.validate().unwrap_err();
        assert!(err.contains(name), "missing {name} in error: {err}");
        assert!(!err.contains("86401"), "value leaked into error: {err}");
    }
}

#[test]
fn timeout_at_upper_bound_is_accepted() {
    let mut config = base();
    config.llama_timeout_secs = 86_400.0;
    config.qdrant_timeout_secs = 86_400.0;
    config.cloud.timeout_secs = 86_400.0;
    config.answer_timeout_secs = 86_400.0;
    assert!(config.validate().is_ok());
}

#[test]
fn question_max_chars_must_be_positive() {
    let mut config = base();
    config.question_max_chars = 0;
    let err = config.validate().unwrap_err();
    assert!(err.contains("RAG_QUESTION_MAX_CHARS"));
    assert!(!err.contains('0'));
}

#[test]
fn rerank_max_docs_zero_is_allowed() {
    let mut config = base();
    config.rerank_max_docs = 0;
    assert!(config.validate().is_ok());
}

#[test]
fn ingest_checkpoint_flag_defaults_on_and_can_be_disabled() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    // 既定（未設定）は有効、"0" で無効、"1" で有効。bool なので validate() は不要。
    let previous = env::var_os("RAG_INGEST_CHECKPOINT");
    env::remove_var("RAG_INGEST_CHECKPOINT");
    assert!(Config::from_env().unwrap().ingest_checkpoint);
    env::set_var("RAG_INGEST_CHECKPOINT", "0");
    assert!(!Config::from_env().unwrap().ingest_checkpoint);
    env::set_var("RAG_INGEST_CHECKPOINT", "1");
    assert!(Config::from_env().unwrap().ingest_checkpoint);
    // from_env() 経由でも同じ値が読めること（他項目は loopback 既定のため検証通過）。
    assert!(Config::from_env().unwrap().ingest_checkpoint);
    match previous {
        Some(value) => env::set_var("RAG_INGEST_CHECKPOINT", value),
        None => env::remove_var("RAG_INGEST_CHECKPOINT"),
    }
}

#[test]
fn cloud_input_type_is_optional_and_validated() {
    let mut config = base();
    config.cloud.input_type_query = Some("query".to_string());
    config.cloud.input_type_passage = Some("passage".to_string());
    assert!(config.validate().is_ok());

    config.cloud.input_type_query = Some("bad value".to_string());
    let err = config.validate().expect_err("space is rejected");
    assert!(err.contains("RAG_CLOUD_INPUT_TYPE_QUERY"));
    assert!(!err.contains("bad value"));
}

/// 未知の `RAG_PRESET` は `from_env` の時点で断る（validate は env を読まない）。
#[test]
fn unknown_preset_fails_at_from_env() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    std::env::set_var("RAG_PRESET", "bogus");
    let error = Config::from_env().expect_err("unknown preset");
    assert!(error.contains("RAG_PRESET"), "error: {error}");
    std::env::set_var("RAG_PRESET", "gemini");
    assert!(Config::from_env().is_ok());
    std::env::remove_var("RAG_PRESET");
}

#[test]
fn preset_defaults_are_known_only() {
    assert!(preset_defaults("gemini").is_some());
    assert!(preset_defaults("opencode-go").is_some());
    assert!(preset_defaults("nvidia").is_some());
    assert!(preset_defaults("").is_none());
    assert!(preset_defaults("unknown").is_none());
}

#[test]
fn preset_nvidia_sets_both_input_types() {
    let preset = preset_defaults("nvidia").expect("known preset");
    assert_eq!(preset.input_type_query, Some("query"));
    assert_eq!(preset.input_type_passage, Some("passage"));
    assert!(preset.base_url.contains("integrate.api.nvidia.com"));
}

#[test]
fn preset_gemini_has_no_input_type() {
    let preset = preset_defaults("gemini").expect("known preset");
    assert!(preset.input_type_query.is_none());
    assert!(preset.input_type_passage.is_none());
    assert!(preset
        .base_url
        .contains("generativelanguage.googleapis.com"));
}

#[test]
fn collection_must_not_be_empty() {
    for value in ["", "   ", "\t\n"] {
        let mut config = base();
        config.collection = value.to_string();
        let err = config.validate().unwrap_err();
        assert!(err.contains("RAG_COLLECTION"), "missing name in: {err}");
    }
}

#[test]
fn embed_model_must_not_be_empty() {
    for value in ["", "   "] {
        let mut config = base();
        config.embed_model = value.to_string();
        let err = config.validate().unwrap_err();
        assert!(err.contains("EMBED_MODEL"), "missing name in: {err}");
    }
}

#[test]
fn chat_model_must_not_be_empty() {
    for value in ["", "   "] {
        let mut config = base();
        config.chat_model = value.to_string();
        let err = config.validate().unwrap_err();
        assert!(err.contains("CHAT_MODEL"), "missing name in: {err}");
    }
}

#[test]
fn rerank_prompt_style_must_be_strict_or_legacy() {
    for value in ["", "   ", "foo", "StrictX"] {
        let mut config = base();
        config.rerank_prompt_style = value.to_string();
        let err = config.validate().unwrap_err();
        assert!(
            err.contains("RAG_RERANK_PROMPT_STYLE"),
            "missing name in: {err}"
        );
    }
    for value in ["strict", "legacy", "  LEGACY \n", "Strict"] {
        let mut config = base();
        config.rerank_prompt_style = value.to_string();
        assert!(config.validate().is_ok(), "rejected valid style: {value}");
    }
}

#[test]
fn cloud_enabled_requires_non_empty_embed_model() {
    let mut config = base();
    config.cloud.enabled = true;
    config.allow_remote_endpoints = true;
    config.allowed_endpoint_hosts = vec!["opencode.ai".to_string()];
    config.cloud.embed_model = "   ".to_string();
    config.cloud.api_key = Some("dummy".to_string());
    let err = config.validate().unwrap_err();
    assert!(
        err.contains("RAG_CLOUD_EMBED_MODEL"),
        "missing name in: {err}"
    );
}
/// 接頭辞なしの設定変数は `RAG_` つきの別名でも設定できる。
///
/// 環境変数はプロセス全体で共有されるため、`config` を組み立てるテストは
/// `ENV_LOCK` で直列化する（並列実行で互いの値を壊すのを防ぐ）。
#[test]
fn unprefixed_settings_accept_rag_alias() {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // 純粋関数としての別名判定。
    assert_eq!(
        prefixed_alias("CHAT_MODEL"),
        Some("RAG_CHAT_MODEL".to_string())
    );
    assert_eq!(
        prefixed_alias("CHUNK_SIZE"),
        Some("RAG_CHUNK_SIZE".to_string())
    );
    assert_eq!(prefixed_alias("RAG_TOP_K"), None);
    assert_eq!(prefixed_alias("OPENCODE_API_KEY"), None);

    for (plain, alias, check) in [
        ("CHAT_MODEL", "RAG_CHAT_MODEL", "chat"),
        ("EMBED_MODEL", "RAG_EMBED_MODEL", "embed"),
    ] {
        env::remove_var(plain);
        env::set_var(alias, "777");
        let config = Config::from_env().expect("config");
        env::remove_var(alias);
        match check {
            "chat" => assert_eq!(config.chat_model, "777", "{alias}"),
            _ => assert_eq!(config.embed_model, "777", "{alias}"),
        }
    }

    // 認証系は別名を持たない（外部契約の名前）。
    env::set_var("RAG_OPENCODE_GO_API_KEY", "sk-should-be-ignored");
    let config = Config::from_env().expect("config");
    env::remove_var("RAG_OPENCODE_GO_API_KEY");
    assert_ne!(
        config.cloud.api_key.as_deref(),
        Some("sk-should-be-ignored"),
        "認証キーは RAG_ 別名を受け付けない"
    );
}

#[test]
fn endpoint_urls_reject_query_and_fragment() {
    for bad in [
        "http://127.0.0.1:8090?foo=bar",
        "http://127.0.0.1:8090#frag",
        "https://api.example.com/v1?token=leak",
        "https://api.example.com/v1#section",
    ] {
        let mut config = base();
        config.allow_remote_endpoints = true;
        config.allowed_endpoint_hosts = vec!["api.example.com".to_string()];
        config.llama_server_url = bad.to_string();
        let err = config.llama_endpoint().unwrap_err();
        assert!(
            err.contains("must not contain query or fragment"),
            "url={bad}, err={err}"
        );
    }
}

#[cfg(unix)]
#[test]
fn resolve_corpus_dir_rejects_symlink_escape_with_nonexistent_subdir() {
    use std::os::unix::fs::symlink;

    let base_dir = std::env::temp_dir().join(format!(
        "ragcore-corpus-symlink-escape-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base_dir);
    let repo = base_dir.join("repo");
    let outside = base_dir.join("outside");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    symlink(&outside, repo.join("escape_link")).unwrap();

    let config = base();
    let res =
        config.resolve_corpus_dir_with_root(Path::new("escape_link/nonexistent_sub"), &repo, None);
    let _ = std::fs::remove_dir_all(&base_dir);

    let err = res.expect_err("symlink escape with nonexistent leaf must be rejected");
    assert!(
        err.contains("RAG_CORPUS_DIR must be under the repository"),
        "err: {err}"
    );
}
