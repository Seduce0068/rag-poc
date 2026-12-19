//! 環境変数からの設定読み込みと検証（Python config.py の代替）。

use std::env;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// チェックポイントファイルの既定名（リポジトリ内の出力先に置く）。
/// コーパス内には置かないため、コーパスの fingerprint には影響しない。
pub const INGEST_CHECKPOINT_FILE: &str = "ingest-checkpoint.json";

/// 取得件数の上限。過大な取得でメモリ・Qdrant 負荷が跳ねるのを防ぐ。
pub const MAX_TOP_K: usize = 1000;

/// opencodeGO（クラウド）の設定。既定では一切有効化されない。
#[derive(Clone)]
pub struct CloudConfig {
    /// 埋め込みをクラウドで行う（`RAG_CLOUD_ENABLED=1`）。
    pub enabled: bool,
    /// 回答生成もクラウドで行う（`RAG_CLOUD_CHAT_ENABLED=1`。`enabled` が前提）。
    pub chat_enabled: bool,
    /// 埋め込み応答の形式（未設定ならプロバイダ既定）。
    pub encoding_format: Option<String>,
    /// 埋め込み要求の `input_type`（query 側）。None ならキーを送らない。
    pub input_type_query: Option<String>,
    /// 埋め込み要求の `input_type`（passage 側）。None ならキーを送らない。
    pub input_type_passage: Option<String>,
    /// API のベース URL（https 必須。loopback のみ http 可）。
    pub base_url: String,
    /// 埋め込みモデル名（クラウド利用時は必須）。
    pub embed_model: String,
    /// 埋め込み次元（未設定ならプリセット既定）。
    pub embed_dimension: Option<usize>,
    /// チャットモデル名（`chat_enabled` のとき必須）。
    pub model: String,
    /// クラウド HTTP のタイムアウト秒。
    pub timeout_secs: f64,
    /// API キー（`Debug` では伏せる）。
    pub api_key: Option<String>,
    /// API キーの環境変数名（設定由来を示すためだけに保持）。
    pub api_key_name: Option<&'static str>,
}

impl std::fmt::Debug for CloudConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudConfig")
            .field("enabled", &self.enabled)
            .field("chat_enabled", &self.chat_enabled)
            .field("encoding_format", &self.encoding_format)
            .field("input_type_query", &self.input_type_query)
            .field("input_type_passage", &self.input_type_passage)
            .field("base_url", &self.base_url)
            .field("embed_model", &self.embed_model)
            .field("embed_dimension", &self.embed_dimension)
            .field("model", &self.model)
            .field("timeout_secs", &self.timeout_secs)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("api_key_name", &self.api_key_name)
            .finish()
    }
}

/// 検証済みの接続先 URL。
///
/// 生成時点で `Config::validate_endpoint()` を通過していることが保証される。
#[derive(Debug, Clone)]
pub struct ValidatedEndpoint {
    url: String,
}

impl ValidatedEndpoint {
    /// 検証済み URL 文字列への参照を返す。
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl From<ValidatedEndpoint> for String {
    fn from(endpoint: ValidatedEndpoint) -> Self {
        endpoint.url
    }
}

/// 環境変数から解決した実効設定。
#[derive(Debug, Clone)]
pub struct Config {
    /// コーパスのルート（相対指定はリポジトリルート基準）。
    pub corpus_dir: PathBuf,
    /// コーパスディレクトリがリポジトリ外の場合だけ許可する（既定は拒否）。
    pub allow_external_corpus: bool,
    /// ingest のチェックポイント再開／差分投入（既定は無効・全量再投入）。
    pub ingest_checkpoint: bool,
    /// コーパスから消えたファイルの chunk を削除する（既定で有効、`0` で無効）。
    pub ingest_prune: bool,
    /// keyword 検索で文字 n-gram も使う（日本語向け）。
    pub keyword_ngram: bool,
    /// クラウド chat のセッションヘッダに載せる識別子。
    pub chat_session_id: String,
    /// Qdrant のコレクション名。
    pub collection: String,
    /// 埋め込み・chat を提供するローカルサーバの URL。
    pub llama_server_url: String,
    /// ローカル chat の URL（未設定なら `llama_server_url`）。
    pub llama_chat_url: String,
    /// Qdrant のエンドポイント。
    pub qdrant_url: String,
    /// loopback 以外のエンドポイントを許可する（既定は拒否）。
    pub allow_remote_endpoints: bool,
    /// リモート接続を許可するホスト名の一覧。
    pub allowed_endpoint_hosts: Vec<String>,
    /// 埋め込みモデル名（クラウド利用時は必須）。
    pub embed_model: String,
    /// チャットモデル名。
    pub chat_model: String,
    /// 埋め込みベクトルの次元。
    pub vector_size: usize,
    /// チャンクの最大文字数（見出し行を含むため実長はこれを超えうる）。
    pub chunk_size: usize,
    /// 隣接チャンクで重ねる文字数。
    pub chunk_overlap: usize,
    /// 取得するヒット数（フィルタ適用後の上限）。
    pub top_k: usize,
    /// 質問文の最大文字数。
    pub question_max_chars: usize,
    /// rerank で LLM に渡す候補数。
    pub rerank_max_docs: usize,
    /// rerank の指示文スタイル（`strict` / `legacy`）。
    pub rerank_prompt_style: String,
    /// クエリ側の埋め込みプレフィックス。
    pub embed_prefix_query: String,
    /// passage 側の埋め込みプレフィックス。
    pub embed_prefix_passage: String,
    /// ローカルサーバへの HTTP タイムアウト秒。
    pub llama_timeout_secs: f64,
    /// Qdrant への HTTP タイムアウト秒。
    pub qdrant_timeout_secs: f64,
    /// 回答生成 1 回のタイムアウト秒。
    pub answer_timeout_secs: f64,
    /// クラウド（opencodeGO）の設定。
    pub cloud: CloudConfig,
}

/// `RAG_PRESET` の既知値が埋める既定値（純粋関数・env を読まない）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetDefaults {
    /// プリセットの既定ベース URL。
    pub base_url: &'static str,
    /// クエリ側 `input_type` の既定（None ならキーを送らない）。
    pub input_type_query: Option<&'static str>,
    /// passage 側 `input_type` の既定（None ならキーを送らない）。
    pub input_type_passage: Option<&'static str>,
}

/// プリセット名から既定値を解決する。未知・空は `None`。
pub fn preset_defaults(name: &str) -> Option<PresetDefaults> {
    match name.trim() {
        "gemini" => Some(PresetDefaults {
            base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
            input_type_query: None,
            input_type_passage: None,
        }),
        "opencode-go" => Some(PresetDefaults {
            base_url: "https://opencode.ai/inference/go/openai/v1",
            input_type_query: None,
            input_type_passage: None,
        }),
        "nvidia" => Some(PresetDefaults {
            base_url: "https://integrate.api.nvidia.com/v1",
            input_type_query: Some("query"),
            input_type_passage: Some("passage"),
        }),
        _ => None,
    }
}

/// `RAG_` 接頭辞なしの変数名に対する別名（`RAG_` つき）を返す。
///
/// 設定の大半は `RAG_` つきだが、`CHUNK_SIZE` / `CHAT_MODEL` / `EMBED_MODEL` /
/// `LLAMA_*` / `QDRANT_TIMEOUT` だけは歴史的に接頭辞なし。利用者は他の変数と揃えて
/// `RAG_CHAT_MODEL` のように書くため、**黙って無視されない**よう別名として受ける。
/// プロバイダ認証（`OPENCODE_*`）は別契約なので対象外。
fn prefixed_alias(name: &str) -> Option<String> {
    if name.starts_with("RAG_") || name.starts_with("OPENCODE_") {
        return None;
    }
    Some(format!("RAG_{name}"))
}

/// 別名（`RAG_` つき）が設定されていればその値と名前を返す。
fn alias_value(name: &str) -> Option<(String, String)> {
    let alias = prefixed_alias(name)?;
    match env::var(&alias) {
        Ok(value) if !value.trim().is_empty() => Some((alias, value)),
        _ => None,
    }
}

fn env_str(name: &str, default: &str) -> String {
    if let Some((_, value)) = alias_value(name) {
        return value.trim().to_string();
    }
    env::var(name).unwrap_or_else(|_| default.to_string())
}

fn env_flag(name: &str) -> bool {
    env::var(name).map(|v| v == "1").unwrap_or(false)
}

/// 空・未設定を `None` にする任意トークン（`RAG_CLOUD_INPUT_TYPE_*` 用）。
fn env_opt_token(name: &str) -> Option<String> {
    match env::var(name) {
        Ok(value) if !value.trim().is_empty() => Some(value.trim().to_string()),
        _ => None,
    }
}

fn env_usize(name: &str, default: usize) -> Result<usize, String> {
    let (name, value) = match alias_value(name) {
        Some((alias, value)) => (alias, Some(value)),
        None => (name.to_string(), env::var(name).ok()),
    };
    let name = name.as_str();
    match value {
        // 空文字は「未設定」として既定値を使う（数値系の他の env と揃える）。
        Some(value) if value.trim().is_empty() => Ok(default),
        Some(value) => value
            .trim()
            .parse::<usize>()
            .map_err(|_| format!("{name} must be a non-negative integer")),
        None => Ok(default),
    }
}

/// 既定が有効のフラグ（opt-out）。`0/false/no/off` だけを無効とし、
/// それ以外の非空値は解釈できずエラーにする（`false` のつもりが有効になる事故を防ぐ）。
fn env_opt_out_flag(name: &str) -> Result<bool, String> {
    match env::var(name) {
        Ok(value) if value.trim().is_empty() => Ok(true),
        Ok(value) => match value.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "no" | "off" => Ok(false),
            "1" | "true" | "yes" | "on" => Ok(true),
            _ => Err(format!(
                "{name} must be one of 0/1/false/true/no/yes/off/on"
            )),
        },
        Err(_) => Ok(true),
    }
}

fn env_usize_opt(name: &str) -> Result<Option<usize>, String> {
    match env::var(name) {
        Ok(value) if value.trim().is_empty() => Ok(None),
        Ok(value) => value
            .trim()
            .parse::<usize>()
            .map(Some)
            .map_err(|_| format!("{name} must be a positive integer")),
        Err(_) => Ok(None),
    }
}

fn env_f64(name: &str, default: f64) -> Result<f64, String> {
    let (name, value) = match alias_value(name) {
        Some((alias, value)) => (alias, Some(value)),
        None => (name.to_string(), env::var(name).ok()),
    };
    let name = name.as_str();
    match value {
        // 空文字は未設定として扱う。
        Some(value) if value.trim().is_empty() => Ok(default),
        Some(value) => match value.trim().parse::<f64>() {
            Ok(number) if number.is_finite() => Ok(number),
            // 数値として読めない値は黙って既定へ落とさない（打ち間違いに気づけないため）。
            Ok(_) => Err(format!("{name} must be a finite number")),
            Err(_) => Err(format!("{name} must be a number")),
        },
        None => Ok(default),
    }
}

/// 既知のクラウド埋め込みモデルの期待次元。
fn known_cloud_dimension(model: &str) -> Option<usize> {
    match model {
        "text-embedding-3-small" => Some(1536),
        "qwen3-embedding-8b" => Some(4096),
        "gemini-embedding-2" => Some(3072),
        _ => None,
    }
}

/// コンパイル時に埋め込まれた CARGO_MANIFEST_DIR（ragcore/）の親 = rag_poc ルート。
fn compile_time_repo_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap_or(manifest).to_path_buf()
}

/// Python の `Path.expanduser()` 相当（先頭の `~` を HOME に置換する）。
/// `~user` 形式は pwd 参照を避けるため未対応。
fn expand_tilde(path: &Path, home: Option<&OsStr>) -> PathBuf {
    let mut components = path.components();
    match (components.next(), home) {
        (Some(Component::Normal(first)), Some(home)) if first.to_str() == Some("~") => {
            let rest: PathBuf = components.collect();
            PathBuf::from(home).join(rest)
        }
        _ => path.to_path_buf(),
    }
}

/// ファイルシステムに触れずに `.` / `..` を解決する。
/// Python の `Path.resolve(strict=False)` 相当（シンボリックリンクは展開しない）。
/// 存在しない葉コンポーネントを保持したまま、最深の既存祖先を `canonicalize` する。
fn canonicalize_existing_ancestor(path: &Path) -> Option<PathBuf> {
    if let Ok(real) = std::fs::canonicalize(path) {
        return Some(real);
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = path;
    while let Some(name) = cursor.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            break;
        };
        if let Ok(mut real_parent) = std::fs::canonicalize(parent) {
            for part in tail.into_iter().rev() {
                real_parent.push(part);
            }
            return Some(real_parent);
        }
        cursor = parent;
    }
    None
}

fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// リポジトリルート。CLI の CWD に依存しないよう、環境変数 `RAG_REPO_ROOT` を
/// 優先し、無ければコンパイル時の CARGO_MANIFEST_DIR の親を使う。
pub fn repo_root() -> PathBuf {
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"));
    match env::var_os("RAG_REPO_ROOT") {
        Some(value) if !value.is_empty() => {
            let expanded = expand_tilde(&PathBuf::from(value), home.as_deref());
            if expanded.is_absolute() {
                normalize_lexically(&expanded)
            } else {
                normalize_lexically(&env::current_dir().unwrap_or_default().join(expanded))
            }
        }
        _ => normalize_lexically(&compile_time_repo_root()),
    }
}

/// 旧 Python `resolve_corpus_dir()` 相当の純粋パス判定。
/// 相対パスは `root` 基準で絶対化し、`root` 配下でなければ
/// `allow_external` が true のときだけ許可する。エラーにはパスを出さない。
fn resolve_corpus_dir_inner(
    raw: &Path,
    root: &Path,
    allow_external: bool,
    home: Option<&OsStr>,
) -> Result<PathBuf, String> {
    let expanded = expand_tilde(raw, home);
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        root.join(expanded)
    };
    let resolved = normalize_lexically(&absolute);
    let root = normalize_lexically(root);
    if !resolved.starts_with(&root) && !allow_external {
        return Err(
            "RAG_CORPUS_DIR must be under the repository; set RAG_ALLOW_EXTERNAL_CORPUS=1"
                .to_string(),
        );
    }
    Ok(resolved)
}

impl Config {
    /// 環境変数から設定を読み、プリセット適用と検証まで行う。
    pub fn from_env() -> Result<Self, String> {
        let llama_server_url = env_str("LLAMA_SERVER_URL", "http://127.0.0.1:8090");
        let llama_chat_url = env_str("LLAMA_CHAT_URL", &llama_server_url);
        let embed_model = env_str("EMBED_MODEL", "qwen2.5:3b");
        // RAG_PRESET: クラウド埋め込みの接続先 / input_type の既定値を埋める。
        // 個別 env が設定されている場合はそちらが優先される。
        let rag_preset = env::var("RAG_PRESET")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        // 未知のプリセットはここで断る（`validate()` で env を読み直すと、手組みの Config が
        // 周囲の環境変数に左右されてしまう）。
        let preset = match rag_preset.as_deref() {
            Some(name) => match preset_defaults(name) {
                Some(defaults) => Some(defaults),
                None => {
                    return Err(
                        "RAG_PRESET must be a known preset: gemini, opencode-go, nvidia"
                            .to_string(),
                    )
                }
            },
            None => None,
        };
        let preset_base_url = preset.map(|value| value.base_url);
        let preset_input_type_query = preset
            .and_then(|value| value.input_type_query)
            .map(str::to_string);
        let preset_input_type_passage = preset
            .and_then(|value| value.input_type_passage)
            .map(str::to_string);
        let (default_query, default_passage) = if embed_model.to_lowercase().contains("ruri") {
            ("クエリ: ", "文章: ")
        } else {
            ("", "")
        };

        // API キーは値をログへ出さず、参照した環境変数名だけを保持する。
        let (api_key, api_key_name) = match env::var("OPENCODE_GO_API_KEY") {
            Ok(value) if !value.is_empty() => (Some(value), Some("OPENCODE_GO_API_KEY")),
            _ => match env::var("OPENCODE_API_KEY") {
                Ok(value) if !value.is_empty() => (Some(value), Some("OPENCODE_API_KEY")),
                _ => (None, None),
            },
        };
        let cloud = CloudConfig {
            enabled: env_flag("RAG_CLOUD_ENABLED"),
            chat_enabled: env_flag("RAG_CLOUD_CHAT_ENABLED"),
            // 空文字は未設定として扱い、プリセット → 既定の順でフォールバックする。
            base_url: env_opt_token("RAG_CLOUD_BASE_URL")
                .or_else(|| preset_base_url.map(str::to_string))
                .unwrap_or_else(|| "https://opencode.ai/inference/go/openai/v1".to_string()),
            embed_model: env_str("RAG_CLOUD_EMBED_MODEL", ""),
            embed_dimension: env_usize_opt("RAG_CLOUD_EMBED_DIMENSION")?
                .or(env_usize_opt("RAG_CLOUD_DIMENSIONS")?),
            model: env_str("RAG_CLOUD_MODEL", "deepseek-v4.1-flash"),
            timeout_secs: env_f64("RAG_CLOUD_TIMEOUT", 60.0)?,
            api_key,
            api_key_name,
            encoding_format: match env::var("RAG_CLOUD_ENCODING_FORMAT") {
                Ok(value) if !value.trim().is_empty() => Some(value.trim().to_string()),
                _ => None,
            },
            input_type_query: env_opt_token("RAG_CLOUD_INPUT_TYPE_QUERY")
                .or(preset_input_type_query),
            input_type_passage: env_opt_token("RAG_CLOUD_INPUT_TYPE_PASSAGE")
                .or(preset_input_type_passage),
        };

        let config = Self {
            corpus_dir: PathBuf::from(env_str("RAG_CORPUS_DIR", "corpus-subset")),
            allow_external_corpus: env_flag("RAG_ALLOW_EXTERNAL_CORPUS"),
            // bool なので validate() は不要（値が不正なら単に無効として扱う）。
            // 既定は有効（opt-out）。壊れたチェックポイントは ingest 側で fail-open。
            ingest_checkpoint: env_opt_out_flag("RAG_INGEST_CHECKPOINT")?,
            ingest_prune: env_opt_out_flag("RAG_INGEST_PRUNE")?,
            keyword_ngram: env_flag("RAG_KEYWORD_NGRAM"),
            chat_session_id: env_str("RAG_CHAT_SESSION_ID", "ragcore-session"),
            collection: env_str("RAG_COLLECTION", "rag_poc_docs"),
            llama_server_url,
            llama_chat_url,
            qdrant_url: env_str("QDRANT_URL", "http://127.0.0.1:6333"),
            allow_remote_endpoints: env_flag("RAG_ALLOW_REMOTE_ENDPOINTS"),
            allowed_endpoint_hosts: env_str("RAG_ALLOWED_ENDPOINT_HOSTS", "")
                .split(',')
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .map(str::to_lowercase)
                .collect(),
            embed_model,
            chat_model: env_str("CHAT_MODEL", "qwen2.5:3b"),
            vector_size: env_usize("RAG_VECTOR_SIZE", 2048)?,
            chunk_size: env_usize("CHUNK_SIZE", 800)?,
            chunk_overlap: env_usize("CHUNK_OVERLAP", 100)?,
            top_k: env_usize("RAG_TOP_K", 10)?,
            question_max_chars: env_usize("RAG_QUESTION_MAX_CHARS", 2000)?,
            rerank_max_docs: env_usize("RAG_RERANK_MAX_DOCS", 5)?,
            rerank_prompt_style: env_str("RAG_RERANK_PROMPT_STYLE", "strict"),
            embed_prefix_query: env_str("RAG_EMBED_PREFIX_QUERY", default_query),
            embed_prefix_passage: env_str("RAG_EMBED_PREFIX_PASSAGE", default_passage),
            llama_timeout_secs: env_f64("LLAMA_TIMEOUT", 300.0)?,
            qdrant_timeout_secs: env_f64("QDRANT_TIMEOUT", 300.0)?,
            answer_timeout_secs: env_f64("RAG_ANSWER_TIMEOUT", 60.0)?,
            cloud,
        };
        config.validate()?;
        Ok(config)
    }

    /// 回答生成の実効タイムアウト（クラウド側の上限を超えない）。
    pub fn effective_answer_timeout(&self) -> f64 {
        self.answer_timeout_secs.min(self.cloud.timeout_secs)
    }

    /// クラウド埋め込みの期待次元を解決する（明示 > 既知モデル表）。
    pub fn cloud_embed_dimension(&self) -> Option<usize> {
        self.cloud
            .embed_dimension
            .or_else(|| known_cloud_dimension(&self.cloud.embed_model))
    }

    /// ingest 経路専用: コーパス dir を解決し、リポジトリ外を既定で拒否する。
    /// `validate()` は query/evaluate も通るため、ここには含めない。
    pub fn resolve_corpus_dir(&self, raw: &Path) -> Result<PathBuf, String> {
        let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"));
        let root = repo_root();
        self.resolve_corpus_dir_with_root(raw, &root, home.as_deref())
    }

    fn resolve_corpus_dir_with_root(
        &self,
        raw: &Path,
        root: &Path,
        home: Option<&std::ffi::OsStr>,
    ) -> Result<PathBuf, String> {
        let resolved = resolve_corpus_dir_inner(raw, root, self.allow_external_corpus, home)?;
        // 相対パスはリポジトリルート基準で解決する（`--qrels` などの cwd 基準と混在しやすい）。
        // 実行ディレクトリ基準なら別の場所を指す場合だけ、取り違えを警告する。
        if !raw.is_absolute() {
            if let Ok(cwd) = std::env::current_dir() {
                let from_cwd = cwd.join(raw);
                if from_cwd.exists() && from_cwd.canonicalize().ok() != resolved.canonicalize().ok()
                {
                    eprintln!(
                        "[warn] --corpus-dir is resolved from the repository root: {} (current directory would be {})",
                        resolved.display(),
                        from_cwd.display()
                    );
                }
            }
        }
        // 実体（または最深の既存親ディレクトリ）の symlink を解決して範囲を再確認する。
        // 葉ディレクトリが未作成でも、途中の symlink によるリポジトリ外脱出を検出する。
        if let (Some(real_path), Ok(real_root)) = (
            canonicalize_existing_ancestor(&resolved),
            std::fs::canonicalize(root),
        ) {
            if !real_path.starts_with(&real_root) && !self.allow_external_corpus {
                return Err(
                    "RAG_CORPUS_DIR must be under the repository; set RAG_ALLOW_EXTERNAL_CORPUS=1"
                        .to_string(),
                );
            }
            return Ok(real_path);
        }
        Ok(resolved)
    }

    /// 接続先 URL を検証する。loopback は既定許可、リモートは opt-in ＋ https ＋ 許可ホストが必須。
    fn validate_endpoint(&self, url: &str, name: &str) -> Result<(), String> {
        let parsed = url::Url::parse(url).map_err(|error| {
            format!("{name} is invalid ({error}); expected a full URL such as https://api.example.com/v1")
        })?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(format!("{name} must not contain credentials"));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(format!("{name} must not contain query or fragment"));
        }
        let scheme = parsed.scheme();
        let host = parsed.host_str().unwrap_or_default().to_lowercase();
        let loopback = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]");
        if loopback {
            if scheme != "http" && scheme != "https" {
                return Err(format!("{name} has invalid scheme"));
            }
            return Ok(());
        }
        if scheme != "https" {
            return Err(format!("{name} must use https for remote hosts"));
        }
        if !self.allow_remote_endpoints {
            return Err(format!(
                "{name} remote host requires RAG_ALLOW_REMOTE_ENDPOINTS=1"
            ));
        }
        let host_port = match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.clone(),
        };
        // 許可リストのホスト名だけの指定は既定ポートに限定する。
        // そうしないと同じホストの任意ポートへ API キーを送れてしまう。
        let default_port = if scheme == "https" { 443 } else { 80 };
        let port_matches_default = parsed.port().unwrap_or(default_port) == default_port;
        if !self
            .allowed_endpoint_hosts
            .iter()
            .any(|allowed| allowed == &host_port || (allowed == &host && port_matches_default))
        {
            return Err(format!("{name} host is not in RAG_ALLOWED_ENDPOINT_HOSTS"));
        }
        Ok(())
    }

    /// 共通検証を通過した `ValidatedEndpoint` を構築する。
    fn validated(&self, url: &str, name: &str) -> Result<ValidatedEndpoint, String> {
        self.validate_endpoint(url, name)?;
        Ok(ValidatedEndpoint {
            url: url.to_string(),
        })
    }

    /// Llama 埋め込み用 endpoint を検証して返す。
    pub fn llama_endpoint(&self) -> Result<ValidatedEndpoint, String> {
        self.validated(&self.llama_server_url, "LLAMA_SERVER_URL")
    }

    /// Llama チャット用 endpoint を検証して返す。
    pub fn llama_chat_endpoint(&self) -> Result<ValidatedEndpoint, String> {
        self.validated(&self.llama_chat_url, "LLAMA_CHAT_URL")
    }

    /// Qdrant endpoint を検証して返す。
    pub fn qdrant_endpoint(&self) -> Result<ValidatedEndpoint, String> {
        self.validated(&self.qdrant_url, "QDRANT_URL")
    }

    /// クラウド endpoint を検証して返す。
    ///
    /// 共通検証に加え、loopback であっても https を必須とする。
    pub fn cloud_endpoint(&self) -> Result<ValidatedEndpoint, String> {
        let endpoint = self.validated(&self.cloud.base_url, "RAG_CLOUD_BASE_URL")?;
        if !endpoint.url.starts_with("https://") {
            return Err(
                "RAG_CLOUD_BASE_URL must use https; set an https endpoint or use a loopback URL"
                    .to_string(),
            );
        }
        Ok(endpoint)
    }

    /// タイムアウトが有限かつ (0, 86400] の範囲にあることを検証する。
    /// エラーには変数名のみを含め、値は出さない。
    fn validate_timeout(&self, value: f64, name: &str) -> Result<(), String> {
        if !value.is_finite() || value <= 0.0 || value > 86_400.0 {
            return Err(format!(
                "{name} must be positive and within 86400 seconds; set {name} to a value in 1..86400"
            ));
        }
        Ok(())
    }

    /// 値の整合性を検証する（接続先・次元・タイムアウトなど）。
    pub fn validate(&self) -> Result<(), String> {
        // セッション ID はヘッダに載るため、長さと文字種を制限する（制御文字・空白を拒否）。
        if self.chat_session_id.is_empty()
            || self.chat_session_id.len() > 64
            || !self
                .chat_session_id
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
        {
            return Err(
                "RAG_CHAT_SESSION_ID must be 1-64 characters of [A-Za-z0-9._-]".to_string(),
            );
        }
        if let Some(format) = &self.cloud.encoding_format {
            if format != "base64" && format != "float" {
                return Err(
                    "RAG_CLOUD_ENCODING_FORMAT (encoding_format) must be 'base64' or 'float'"
                        .to_string(),
                );
            }
        }
        for (name, value) in [
            ("RAG_CLOUD_INPUT_TYPE_QUERY", &self.cloud.input_type_query),
            (
                "RAG_CLOUD_INPUT_TYPE_PASSAGE",
                &self.cloud.input_type_passage,
            ),
        ] {
            if let Some(token) = value {
                if token.is_empty()
                    || !token
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
                {
                    return Err(format!(
                        "{name} (input_type) must use only ASCII letters, digits, '_' or '-'"
                    ));
                }
            }
        }
        if self.collection.trim().is_empty() {
            return Err("RAG_COLLECTION (collection) must not be empty".to_string());
        }
        // `--recreate` は `{collection}__staging` を作って昇格する。設定名がこの
        // 接尾辞で終わると、別コレクションの staging と衝突して誤削除し得る。
        if self.collection.ends_with("__staging") {
            return Err(
                "RAG_COLLECTION must not end with '__staging' (reserved for --recreate)"
                    .to_string(),
            );
        }
        if self.embed_model.trim().is_empty() {
            return Err("EMBED_MODEL (embed_model) must not be empty".to_string());
        }
        if self.chat_model.trim().is_empty() {
            return Err("CHAT_MODEL (chat_model) must not be empty".to_string());
        }
        let style = self.rerank_prompt_style.trim().to_lowercase();
        if style != "strict" && style != "legacy" {
            return Err(
                "RAG_RERANK_PROMPT_STYLE (rerank_prompt_style) must be 'strict' or 'legacy'"
                    .to_string(),
            );
        }
        if self.chunk_size == 0 {
            return Err("CHUNK_SIZE must be positive".to_string());
        }
        if self.chunk_overlap >= self.chunk_size {
            return Err("CHUNK_OVERLAP must be smaller than CHUNK_SIZE".to_string());
        }
        if self.top_k == 0 {
            return Err("RAG_TOP_K must be positive".to_string());
        }
        if self.top_k > MAX_TOP_K {
            return Err(format!(
                "RAG_TOP_K must be at most {MAX_TOP_K}; set RAG_TOP_K to a smaller value"
            ));
        }
        if self.question_max_chars == 0 {
            return Err("RAG_QUESTION_MAX_CHARS must be positive".to_string());
        }
        if self.vector_size == 0 {
            return Err("RAG_VECTOR_SIZE must be positive".to_string());
        }
        // rerank_max_docs = 0 は旧 Python 互換で「再ランクなし」を表すため許容する。
        self.validate_timeout(self.llama_timeout_secs, "LLAMA_TIMEOUT")?;
        self.validate_timeout(self.qdrant_timeout_secs, "QDRANT_TIMEOUT")?;
        self.validate_timeout(self.cloud.timeout_secs, "RAG_CLOUD_TIMEOUT")?;
        self.validate_timeout(self.answer_timeout_secs, "RAG_ANSWER_TIMEOUT")?;
        if self.embed_model.to_lowercase().contains("ruri") {
            if self.vector_size != 768 {
                return Err("Ruri requires RAG_VECTOR_SIZE=768".to_string());
            }
            if self.chunk_size > 512 {
                return Err("Ruri requires CHUNK_SIZE<=512".to_string());
            }
        }
        // 既存の直接検証に加えて新しいアクセサも通す（二重検証だが副作用はない）。
        self.llama_endpoint()?;
        self.llama_chat_endpoint()?;
        self.qdrant_endpoint()?;
        self.validate_cloud_settings()?;
        Ok(())
    }

    /// クラウド経路の fail-closed 検証。既定（無効）では何も要求しない。
    fn validate_cloud_settings(&self) -> Result<(), String> {
        if !self.cloud.enabled && !self.cloud.chat_enabled {
            return Ok(());
        }
        if self.cloud.chat_enabled && !self.cloud.enabled {
            return Err("RAG_CLOUD_CHAT_ENABLED=1 requires RAG_CLOUD_ENABLED=1".to_string());
        }
        // cloud の https 必須は loopback にも適用する（既存の fail-closed 条件を維持）。
        let endpoint = url::Url::parse(&self.cloud.base_url)
            .map_err(|_| "RAG_CLOUD_BASE_URL is invalid".to_string())?;
        if endpoint.scheme() != "https" {
            return Err(
                "RAG_CLOUD_BASE_URL must use https; set an https endpoint or use a loopback URL"
                    .to_string(),
            );
        }
        // 実際の利用時と同じ endpoint 検証（remote 許可・許可ホスト・資格情報）を通す。
        // ここを通さないと、設定検証を通過した後に初めて失敗する構成が残る。
        self.cloud_endpoint()?;
        if self.cloud.embed_model.trim().is_empty() {
            return Err("RAG_CLOUD_EMBED_MODEL must be set explicitly".to_string());
        }
        // chat を使う構成ではモデル名も必須（空文字は env_str がそのまま通す）。
        if self.cloud.chat_enabled && self.cloud.model.trim().is_empty() {
            return Err("RAG_CLOUD_MODEL must be set when RAG_CLOUD_CHAT_ENABLED=1".to_string());
        }
        let Some(dim) = self.cloud_embed_dimension() else {
            return Err(
                "unknown RAG_CLOUD_EMBED_MODEL requires RAG_CLOUD_EMBED_DIMENSION".to_string(),
            );
        };
        if dim != self.vector_size {
            // どちらをいくつに合わせるかが分かる文言にする（秘密値は出さない）。
            return Err(format!(
                "RAG_VECTOR_SIZE ({}) must equal the cloud embedding dimension ({}); set RAG_VECTOR_SIZE={} or change RAG_CLOUD_EMBED_MODEL",
                self.vector_size, dim, dim
            ));
        }
        if self.cloud.api_key.is_none() {
            let name = self.cloud.api_key_name.unwrap_or("OPENCODE_GO_API_KEY");
            return Err(format!(
                "{name} is required because RAG_CLOUD_ENABLED=1; set the key, or unset RAG_CLOUD_ENABLED to stay local-only"
            ));
        }
        // `init` が書くプレースホルダのまま実行されると、後段で 401 になって原因が分かりにくい。
        if let Some(key) = self.cloud.api_key.as_deref() {
            if key.trim() == "<SET_ME>" {
                let name = self.cloud.api_key_name.unwrap_or("OPENCODE_GO_API_KEY");
                return Err(format!(
                    "{name} is still the placeholder <SET_ME>; replace it with your real API key (init の案内どおりに編集してください)"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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
        let res = config.resolve_corpus_dir_with_root(
            Path::new("escape_link/nonexistent_sub"),
            &repo,
            None,
        );
        let _ = std::fs::remove_dir_all(&base_dir);

        let err = res.expect_err("symlink escape with nonexistent leaf must be rejected");
        assert!(
            err.contains("RAG_CORPUS_DIR must be under the repository"),
            "err: {err}"
        );
    }
}
