//! `ragcore doctor` の読み取り専用診断。

use ragcore::config::Config;
use ragcore::ingest::{checkpoint_path_for, checkpoint_state, CheckpointState};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    pub status: String,
    pub message: String,
    pub suggestion: String,
}

const STATUS_OK: &str = "ok";

/// `--recreate` の staging コレクションに付く接尾辞（ingest 側と揃える）。
const STAGING_SUFFIX: &str = "__staging";
/// 終了コードには影響しないが、利用者が知っておくべき状態（結果が不完全になり得るなど）。
const STATUS_WARN: &str = "warn";
const STATUS_ERROR: &str = "error";
const STATUS_SKIP: &str = "skip";

pub fn make_check(
    name: impl Into<String>,
    status: &str,
    message: impl Into<String>,
    suggestion: impl Into<String>,
) -> Check {
    Check {
        name: name.into(),
        status: status.to_string(),
        message: message.into(),
        suggestion: suggestion.into(),
    }
}

pub fn has_error(checks: &[Check]) -> bool {
    checks.iter().any(|check| check.status == STATUS_ERROR)
}

/// 設定中のコレクションが存在するかと、未使用コレクション（設定以外）を返す。
/// 埋め込み接続確認に使う URL。cloud 有効時は base_url + `/models`、それ以外は
/// `LLAMA_SERVER_URL` + `/v1/models`。解決できなければ `None`。
pub fn embedding_check_url(config: &Config) -> Option<String> {
    if config.cloud.enabled {
        let endpoint = config.cloud_endpoint().ok()?;
        resolve_embedding_check_url(true, endpoint.url(), "")
    } else {
        let endpoint = config.llama_endpoint().ok()?;
        resolve_embedding_check_url(false, "", endpoint.url())
    }
}

/// `embedding_check_url` の純粋部分（テスト用に分離）。
pub fn resolve_embedding_check_url(
    cloud_enabled: bool,
    cloud_base_url: &str,
    llama_server_url: &str,
) -> Option<String> {
    let base = if cloud_enabled {
        cloud_base_url.trim_end_matches('/')
    } else {
        llama_server_url.trim_end_matches('/')
    };
    if base.is_empty() {
        return None;
    }
    Some(if cloud_enabled {
        format!("{base}/models")
    } else {
        format!("{base}/v1/models")
    })
}

/// embedding チェック失敗時の案内。クラウドとローカルで原因が違うため分ける。
fn embedding_failure_hint(cloud_enabled: bool, status: Option<u16>) -> &'static str {
    if cloud_enabled {
        match status {
            Some(401) | Some(403) => {
                "The cloud endpoint rejected the request; check the API key (OPENCODE_GO_API_KEY / OPENCODE_API_KEY) and RAG_ALLOWED_ENDPOINT_HOSTS."
            }
            Some(404) => {
                "The cloud endpoint path may be wrong; check RAG_CLOUD_BASE_URL and the model name."
            }
            Some(_) => {
                "Check the cloud endpoint: base URL, API key, allowed hosts, and the embedding model name."
            }
            None => {
                "The cloud endpoint is unreachable; check network access, RAG_CLOUD_BASE_URL, and RAG_ALLOW_REMOTE_ENDPOINTS / RAG_ALLOWED_ENDPOINT_HOSTS."
            }
        }
    } else {
        "Start the local embedding server (llama-server) or fix LLAMA_SERVER_URL."
    }
}

/// 表示用パス。リポジトリ配下なら相対、それ以外はファイル名だけにする。
pub fn display_path(path: &std::path::Path) -> String {
    let root = ragcore::config::repo_root();
    if let Ok(relative) = path.strip_prefix(&root) {
        return format!("./{}", relative.display());
    }
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| ".".to_string())
}

/// 未使用コレクションを「--recreate の残骸」と「その他」に分ける。
fn split_staging(unused: &[String]) -> (Vec<&String>, Vec<&String>) {
    let staging = unused
        .iter()
        .filter(|name| name.ends_with(STAGING_SUFFIX))
        .collect();
    let leftovers = unused
        .iter()
        .filter(|name| !name.ends_with(STAGING_SUFFIX))
        .collect();
    (staging, leftovers)
}

pub fn diff_collections(configured: &str, existing: &[String]) -> (bool, Vec<String>) {
    let present = existing.iter().any(|name| name == configured);
    let mut unused: Vec<String> = existing
        .iter()
        .filter(|name| name.as_str() != configured)
        .cloned()
        .collect();
    unused.sort();
    (present, unused)
}

pub fn exit_code(checks: &[Check]) -> i32 {
    if has_error(checks) {
        1
    } else {
        0
    }
}

/// qrels の `relevant_sources` がコーパスに実在するかを確認する check。
fn qrels_sources_check(path: &str) -> Check {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(_) => {
            return make_check(
                "qrels_sources",
                STATUS_SKIP,
                "skipped because config could not be loaded",
                "Fix config first.",
            )
        }
    };
    let root = match config.resolve_corpus_dir(&config.corpus_dir) {
        Ok(root) => root,
        Err(_) => {
            return make_check(
                "qrels_sources",
                STATUS_SKIP,
                "skipped because the corpus directory could not be resolved",
                "Fix RAG_CORPUS_DIR first.",
            )
        }
    };
    let files = match ragcore::ingest::collect_markdown(&root) {
        Ok(files) => files,
        Err(_) => {
            return make_check(
                "qrels_sources",
                STATUS_SKIP,
                "skipped because the corpus could not be scanned",
                "Fix the corpus directory first.",
            )
        }
    };
    let existing: std::collections::HashSet<String> = files
        .iter()
        .filter_map(|file| {
            file.strip_prefix(&root)
                .ok()
                .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    let sources = match ragcore::evaluate::qrels_relevant_sources(std::path::Path::new(path)) {
        Ok(sources) => sources,
        Err(error) => {
            // 同じ失敗を `qrels` チェックが既に報告しているので、ここは skip にする
            // （同じ文言を 2 行並べても利用者の助けにならない）。
            return make_check(
                "qrels_sources",
                STATUS_SKIP,
                format!("skipped because the qrels file could not be read: {error}"),
                "Fix the qrels file first.",
            );
        }
    };
    let mut missing: Vec<String> = sources
        .into_iter()
        .filter(|source| !existing.contains(source))
        .collect();
    if missing.is_empty() {
        return make_check(
            "qrels_sources",
            STATUS_OK,
            "all qrels relevant_sources exist in the corpus",
            "No action needed.",
        );
    }
    missing.sort();
    let shown: Vec<String> = missing.iter().take(5).cloned().collect();
    // どのコーパスを見たのかを必ず示す（別ディレクトリを指していて「無い」と言われる誤解を防ぐ）。
    let corpus_label = config.corpus_dir.display().to_string();
    make_check(
        "qrels_sources",
        STATUS_ERROR,
        format!(
            "{} qrels relevant_sources are missing from the corpus '{corpus_label}': {} \
(files are matched relative to that directory; set RAG_CORPUS_DIR to the corpus the qrels was generated from)",
            missing.len(),
            shown.join(", ")
        ),
        "Fix the paths in qrels, restore the files, or point RAG_CORPUS_DIR at the right corpus.",
    )
}

/// 1 チェックを人間向け 1 行にする（`text` 形式）。
pub fn check_line(check: &Check) -> String {
    let mut line = format!("[{}] {}: {}", check.status, check.name, check.message);
    // error は必ず、skip は「対応不要」以外のときだけ案内を出す。
    let show_hint = check.status == STATUS_ERROR
        || (check.status == STATUS_SKIP && check.suggestion != "No action needed.");
    if show_hint {
        line.push_str(&format!("\n  hint: {}", check.suggestion));
    }
    line
}

/// `stats` サブコマンド本体。コレクションの件数・状態を表示する（読み取りのみ）。
pub fn run_stats(format: &str, output: Option<&str>) -> Result<(), String> {
    if !matches!(format, "text" | "json") {
        return Err(format!("unknown --format '{format}'; use text | json"));
    }
    // 接続より先に出力先を検査する（接続できない環境でもパスの誤りにすぐ気付ける）。
    if let Some(path) = output {
        ragcore::fsutil::ensure_output_dir(std::path::Path::new(path))?;
    }
    let config = Config::from_env().and_then(|config| config.validate().map(|()| config))?;
    let endpoint = config.qdrant_endpoint()?;
    let info = fetch_collection(&endpoint, &config.collection, config.qdrant_timeout_secs)?;
    let Some(info) = info else {
        return Err(format!(
            "collection '{}' does not exist; run ingest first",
            config.collection
        ));
    };
    let points = info["result"]["points_count"].as_u64();
    let status = info["result"]["status"].as_str();
    let dimension = collection_dimension(&info);
    let payload = serde_json::json!({
        "collection": config.collection,
        "points_count": points,
        "status": status,
        "vector_size": dimension,
        "configured_vector_size": config.vector_size,
        "matches_configured": dimension == Some(config.vector_size),
    });
    let out = if format == "json" {
        serde_json::to_string_pretty(&payload).map_err(|error| error.to_string())?
    } else {
        format!(
            "collection: {}\npoints_count: {}\nstatus: {}\nvector_size: {} (configured {}){}\n",
            config.collection,
            points
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            status.unwrap_or("unknown"),
            dimension
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            config.vector_size,
            if dimension == Some(config.vector_size) {
                ""
            } else {
                "  <-- mismatch"
            }
        )
    };
    if let Some(path) = output {
        // 他のコマンドと同じ作法（上書き警告 + 原子的置換 + 分かりやすいエラー）に揃える。
        crate::render::emit_file_only(&out, path)?;
    }
    print!("{out}");
    Ok(())
}

/// doctor 本体。`Some` のときだけ qrels 検査を追加する。
/// `--output` 付きの入口。`path` があれば同じ内容をファイルにも書く。
pub fn run_with_qrels_to(
    qrels: Option<&str>,
    format: &str,
    output: Option<&str>,
) -> Result<i32, String> {
    if format != "json" && format != "text" {
        return Err(format!(
            "unknown --format '{format}' for doctor; use json | text"
        ));
    }
    let mut checks = run_checks();
    if let Some(path) = qrels {
        checks.push(
            match ragcore::evaluate::validate_qrels_file(std::path::Path::new(path)) {
                Ok(()) => {
                    // 形式は正しくても、正解が空だと該当クエリの指標は必ず 0 になる
                    // （simple は `expected`、heldout は `relevant_sources`）。
                    // 評価を回す前に知らせる（evaluate 側は警告するが、doctor は素通ししていた）。
                    match ragcore::evaluate::qrels_missing_targets(std::path::Path::new(path)) {
                        Ok((0, 0)) => make_check(
                            "qrels",
                            STATUS_OK,
                            "qrels file is valid",
                            "No action needed.",
                        ),
                        Ok((simple, heldout)) => {
                            let mut parts: Vec<String> = Vec::new();
                            if simple > 0 {
                                parts.push(format!(
                                    "{simple} simple {} no expected",
                                    if simple == 1 {
                                        "entry has"
                                    } else {
                                        "entries have"
                                    }
                                ));
                            }
                            if heldout > 0 {
                                parts.push(format!(
                                    "{heldout} heldout {} no relevant_sources",
                                    if heldout == 1 {
                                        "entry has"
                                    } else {
                                        "entries have"
                                    }
                                ));
                            }
                            make_check(
                                "qrels",
                                STATUS_WARN,
                                format!(
                                    "qrels file is valid, but {} (their metrics will be 0)",
                                    parts.join(", ")
                                ),
                                "simple_queries use `expected`, heldout_queries use \
`relevant_sources`; fill the empty ones.",
                            )
                        }
                        Err(_) => make_check(
                            "qrels",
                            STATUS_OK,
                            "qrels file is valid",
                            "No action needed.",
                        ),
                    }
                }
                Err(error) => make_check("qrels", STATUS_ERROR, error, "Fix the qrels file."),
            },
        );
        checks.push(qrels_sources_check(path));
    }
    let body = if format == "text" {
        let mut text = String::new();
        for check in &checks {
            text.push_str(&check_line(check));
            text.push('\n');
        }
        text
    } else {
        let payload = serde_json::json!({ "checks": checks });
        serde_json::to_string(&payload).map_err(|error| error.to_string())?
    };
    print!("{body}");
    if let Some(path) = output {
        // 他のコマンドと同じ作法（上書き警告 + 原子的置換）に揃える。
        crate::render::emit_file_only(&body, path)?;
    }
    Ok(exit_code(&checks))
}

pub fn run_checks() -> Vec<Check> {
    let mut checks = Vec::new();

    // 1. config
    let config = match Config::from_env() {
        Ok(config) => match config.validate() {
            Ok(()) => {
                checks.push(make_check(
                    "config",
                    STATUS_OK,
                    "configuration loaded and validated",
                    "No action needed.",
                ));
                Some(config)
            }
            Err(error) => {
                checks.push(make_check(
                    "config",
                    STATUS_ERROR,
                    error,
                    "Fix the reported value; run `ragcore init --preset <name>` for a valid baseline or see docs/reference.md.",
                ));
                None
            }
        },
        Err(error) => {
            checks.push(make_check(
                "config",
                STATUS_ERROR,
                error,
                "Fix the reported value; run `ragcore init --preset <name>` for a valid baseline or see docs/reference.md.",
            ));
            None
        }
    };

    // 2. corpus
    if let Some(config) = &config {
        match config.resolve_corpus_dir(&config.corpus_dir) {
            Ok(path) if path.is_dir() => {
                checks.push(make_check(
                    "corpus",
                    STATUS_OK,
                    format!("corpus directory exists: {}", display_path(&path)),
                    "No action needed.",
                ));
            }
            Ok(path) => {
                checks.push(make_check(
                    "corpus",
                    STATUS_ERROR,
                    format!("corpus directory does not exist: {}", display_path(&path)),
                    "Set RAG_CORPUS_DIR to an existing directory.",
                ));
            }
            Err(error) => {
                checks.push(make_check(
                    "corpus",
                    STATUS_ERROR,
                    error,
                    "Set RAG_CORPUS_DIR under the repository or enable external corpus access.",
                ));
            }
        }
    } else {
        checks.push(make_check(
            "corpus",
            STATUS_SKIP,
            "skipped because config check failed",
            "Fix config first.",
        ));
    }

    // 3. qdrant
    let mut existing_collections: Option<Vec<String>> = None;
    let qdrant_ok = if let Some(config) = &config {
        match config.qdrant_endpoint() {
            Ok(endpoint) => match list_collections(&endpoint, config.qdrant_timeout_secs) {
                Ok(names) => {
                    existing_collections = Some(names);
                    checks.push(make_check(
                        "qdrant",
                        STATUS_OK,
                        "Qdrant collection listing succeeded",
                        "No action needed.",
                    ));
                    true
                }
                Err(error) => {
                    checks.push(make_check(
                        "qdrant",
                        STATUS_ERROR,
                        error,
                        "Start Qdrant or fix QDRANT_URL and retry.",
                    ));
                    false
                }
            },
            Err(error) => {
                checks.push(make_check(
                    "qdrant",
                    STATUS_ERROR,
                    error,
                    "Fix QDRANT_URL and retry.",
                ));
                false
            }
        }
    } else {
        checks.push(make_check(
            "qdrant",
            STATUS_SKIP,
            "skipped because config check failed",
            "Fix config first.",
        ));
        false
    };

    // 4. collection
    if let Some(config) = &config {
        if !qdrant_ok {
            checks.push(make_check(
                "collection",
                STATUS_SKIP,
                "skipped because qdrant check failed",
                "Fix qdrant first.",
            ));
        } else {
            match config.qdrant_endpoint() {
                Ok(endpoint) => {
                    match fetch_collection(
                        &endpoint,
                        &config.collection,
                        config.qdrant_timeout_secs,
                    ) {
                        Ok(None) => {
                            checks.push(make_check(
                                "collection",
                                STATUS_ERROR,
                                format!("collection does not exist: {}", config.collection),
                                "Run ingest to create the collection.",
                            ));
                        }
                        Ok(Some(info)) => match collection_dimension(&info) {
                            Some(dimension) if dimension == config.vector_size => {
                                let points = info["result"]["points_count"].as_u64();
                                let limit = keyword_scan_limit();
                                match points {
                                    // 走査上限を超えると keyword / hybrid が黙って不完全になるため、
                                    // 事前に知らせる（dense は影響しない）。
                                    Some(count) if count > limit => checks.push(make_check(
                                        "collection",
                                        STATUS_WARN,
                                        format!(
                                            "collection has {count} points, above the keyword scan limit {limit}{}",
                                            collection_summary(&info)
                                        ),
                                        format!(
                                            // 「above N」だと N+1 必要に読めるが、実測では N ページで足りる
                                            // （43 万 point で 1689 は成功し 1688 は打ち切られる）。
                                            "keyword/hybrid results may be incomplete. Raise RAG_QDRANT_MAX_SCROLL_PAGES to at least {} or split the collection.",
                                            count.div_ceil(
                                                ragcore::qdrant::SCROLL_PAGE_SIZE as u64
                                            )
                                        ),
                                    )),
                                    _ => checks.push(make_check(
                                        "collection",
                                        STATUS_OK,
                                        format!(
                                            "collection exists with vector size {}{}",
                                            dimension,
                                            collection_summary(&info)
                                        ),
                                        "No action needed.",
                                    )),
                                }
                            }
                            Some(dimension) => {
                                checks.push(make_check(
                                    "collection",
                                    STATUS_ERROR,
                                    format!(
                                        "collection vector size {} does not match RAG_VECTOR_SIZE {}{}",
                                        dimension,
                                        config.vector_size,
                                        collection_summary(&info)
                                    ),
                                    "Recreate the collection with the configured vector size.",
                                ));
                            }
                            None => {
                                checks.push(make_check(
                                    "collection",
                                    STATUS_ERROR,
                                    "collection exists but vector size could not be determined",
                                    "Inspect the collection configuration.",
                                ));
                            }
                        },
                        Err(error) => {
                            checks.push(make_check(
                                "collection",
                                STATUS_ERROR,
                                error,
                                "Retry after Qdrant is reachable.",
                            ));
                        }
                    }
                }
                Err(error) => {
                    checks.push(make_check(
                        "collection",
                        STATUS_SKIP,
                        error,
                        "Fix QDRANT_URL first.",
                    ));
                }
            }
        }
    } else {
        checks.push(make_check(
            "collection",
            STATUS_SKIP,
            "skipped because config check failed",
            "Fix config first.",
        ));
    }

    // 4b. collections（設定コレクションの存在と未使用コレクション）
    if let Some(config) = &config {
        match &existing_collections {
            None => checks.push(make_check(
                "collections",
                STATUS_SKIP,
                "skipped because qdrant check failed",
                "Fix qdrant first.",
            )),
            Some(existing) => {
                let (configured_present, unused) = diff_collections(&config.collection, existing);
                if configured_present {
                    // `--recreate` が途中失敗すると `{collection}__staging` が残る。
                    // 単なる未使用コレクションと区別できるよう、名前で検出して案内する。
                    let (staging, leftovers) = split_staging(&unused);
                    // 数百のコレクションがあると 1 行が数千文字になり読めないので、
                    // 先頭だけ出して残りは件数で示す。
                    const SHOWN: usize = 10;
                    let mut message = if leftovers.is_empty() {
                        "configured collection exists; no unused collections".to_string()
                    } else {
                        let shown: Vec<&str> = leftovers
                            .iter()
                            .take(SHOWN)
                            .map(|name| name.as_str())
                            .collect();
                        let rest = leftovers.len().saturating_sub(shown.len());
                        let suffix = if rest == 0 {
                            String::new()
                        } else {
                            format!(" (+{rest} more)")
                        };
                        format!(
                            "configured collection exists; unused collections ({}): {}{suffix}",
                            leftovers.len(),
                            shown.join(", ")
                        )
                    };
                    if !staging.is_empty() {
                        message.push_str(&format!(
                            "; failed --recreate leftovers: {}",
                            staging
                                .iter()
                                .map(|name| name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    let suggestion = if staging.is_empty() {
                        "No action needed."
                    } else {
                        "Re-run ingest --recreate to rebuild them, or delete them if the data is no longer needed."
                    };
                    checks.push(make_check("collections", STATUS_OK, message, suggestion));
                } else {
                    checks.push(make_check(
                        "collections",
                        STATUS_ERROR,
                        format!("configured collection is missing: {}", config.collection),
                        "Run ingest for this collection, or set RAG_COLLECTION to an existing one.",
                    ));
                }
            }
        }
    } else {
        checks.push(make_check(
            "collections",
            STATUS_SKIP,
            "skipped because config check failed",
            "Fix config first.",
        ));
    }

    // 4c. embedding（接続先へ 1 回だけ問い合わせる）
    if let Some(config) = &config {
        match embedding_check_url(config) {
            None => checks.push(make_check(
                "embedding",
                STATUS_SKIP,
                "skipped because the embedding endpoint could not be resolved",
                "Fix RAG_CLOUD_BASE_URL or LLAMA_SERVER_URL.",
            )),
            Some(url) => {
                let client = reqwest::blocking::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(request_timeout(config.llama_timeout_secs))
                    .build();
                match client {
                    Ok(client) => match client.get(&url).send() {
                        Ok(response) if response.status().as_u16() < 400 => {
                            checks.push(make_check(
                                "embedding",
                                STATUS_OK,
                                "embedding endpoint responded",
                                "No action needed.",
                            ));
                        }
                        Ok(response) => {
                            let status = response.status().as_u16();
                            checks.push(make_check(
                                "embedding",
                                STATUS_ERROR,
                                format!("embedding endpoint returned HTTP {status}"),
                                embedding_failure_hint(config.cloud.enabled, Some(status)),
                            ));
                        }
                        Err(_) => checks.push(make_check(
                            "embedding",
                            STATUS_ERROR,
                            "embedding endpoint is unreachable",
                            embedding_failure_hint(config.cloud.enabled, None),
                        )),
                    },
                    Err(_) => checks.push(make_check(
                        "embedding",
                        STATUS_ERROR,
                        "embedding client could not be built",
                        "Check the timeout configuration.",
                    )),
                }
            }
        }
    } else {
        checks.push(make_check(
            "embedding",
            STATUS_SKIP,
            "skipped because config check failed",
            "Fix config first.",
        ));
    }

    // 4d. checkpoint（差分取り込みの前提が壊れていないか）
    if let Some(config) = &config {
        if !config.ingest_checkpoint {
            checks.push(make_check(
                "checkpoint",
                STATUS_SKIP,
                "checkpoint disabled (RAG_INGEST_CHECKPOINT is off)",
                "No action needed; every ingest will re-embed the whole corpus.",
            ));
        } else {
            let path = checkpoint_path_for(&config.collection);
            if !path.exists() {
                checks.push(make_check(
                    "checkpoint",
                    STATUS_OK,
                    "no checkpoint yet (the next ingest will embed every chunk)",
                    "No action needed.",
                ));
            } else {
                match checkpoint_state(&path) {
                    CheckpointState::Readable(count) => checks.push(make_check(
                        "checkpoint",
                        STATUS_OK,
                        format!("checkpoint is readable ({count} chunks tracked)"),
                        "No action needed.",
                    )),
                    CheckpointState::Outdated => checks.push(make_check(
                        "checkpoint",
                        STATUS_SKIP,
                        "checkpoint was written with an older payload schema; the next ingest re-embeds once",
                        "No action needed; the next ingest refreshes it automatically.",
                    )),
                    CheckpointState::Missing => checks.push(make_check(
                        "checkpoint",
                        STATUS_OK,
                        "no checkpoint yet (the next ingest will embed every chunk)",
                        "No action needed.",
                    )),
                    CheckpointState::Corrupt => checks.push(make_check(
                        "checkpoint",
                        STATUS_ERROR,
                        "checkpoint exists but could not be read or parsed; ingest will fall back to a full re-ingest",
                        "Delete the checkpoint file (or fix its permissions) to restore incremental ingest.",
                    )),
                }
            }
        }
    } else {
        checks.push(make_check(
            "checkpoint",
            STATUS_SKIP,
            "skipped because config check failed",
            "Fix config first.",
        ));
    }

    // 5. cloud
    if let Some(config) = &config {
        if !config.cloud.enabled {
            checks.push(make_check(
                "cloud",
                STATUS_SKIP,
                "cloud checks skipped (cloud is disabled by default)",
                "No action needed for local-only use; set RAG_CLOUD_ENABLED=1 only if you want cloud checks.",
            ));
        } else {
            match config.cloud_embed_dimension() {
                Some(dimension) if dimension == config.vector_size => {
                    checks.push(make_check(
                        "cloud",
                        STATUS_OK,
                        "cloud embedding dimension matches RAG_VECTOR_SIZE",
                        "No action needed.",
                    ));
                }
                Some(dimension) => {
                    checks.push(make_check(
                        "cloud",
                        STATUS_ERROR,
                        format!(
                            "cloud embedding dimension {} does not match RAG_VECTOR_SIZE {}",
                            dimension, config.vector_size
                        ),
                        "Set RAG_VECTOR_SIZE to the cloud embedding dimension.",
                    ));
                }
                None => {
                    checks.push(make_check(
                        "cloud",
                        STATUS_ERROR,
                        "cloud embedding dimension could not be determined",
                        "Set RAG_CLOUD_EMBED_DIMENSION for the selected model.",
                    ));
                }
            }
        }
    } else {
        checks.push(make_check(
            "cloud",
            STATUS_SKIP,
            "skipped because config check failed",
            "Fix config first.",
        ));
    }

    checks
}

pub fn parse_collections_response(value: &Value) -> Result<Vec<String>, String> {
    let result = value.get("result").unwrap_or(value);
    let collections = result
        .get("collections")
        .and_then(Value::as_array)
        .ok_or_else(|| "Qdrant collection listing response could not be parsed".to_string())?;
    let mut names = Vec::with_capacity(collections.len());
    for collection in collections {
        let name = collection
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "Qdrant collection listing response could not be parsed".to_string())?;
        names.push(name.to_string());
    }
    Ok(names)
}

/// keyword 検索が 1 回で走査できる件数（`RAG_QDRANT_MAX_SCROLL_PAGES` × ページサイズ）。
///
/// これを超えるコレクションでは keyword / hybrid の結果が不完全になり得るため、
/// doctor で先に知らせる。
fn keyword_scan_limit() -> u64 {
    // ページサイズと既定値は qdrant 側の定義を共有する（二重定義すると片方の変更で
    // 「doctor の上限表示」と実際の走査上限がずれる）。
    let pages = match ragcore::qdrant::scroll_page_limit() {
        Ok(pages) => pages,
        Err(_) => ragcore::qdrant::DEFAULT_SCROLL_PAGES,
    };
    (pages as u64) * (ragcore::qdrant::SCROLL_PAGE_SIZE as u64)
}

/// `GET /collections/{name}` の応答から points_count と status を 1 行にまとめる。
/// 取得できない項目は黙って省く（表示専用で、判定には使わない）。
fn collection_summary(info: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(count) = info["result"]["points_count"].as_u64() {
        parts.push(format!("points_count={count}"));
    }
    if let Some(status) = info["result"]["status"].as_str() {
        parts.push(format!("status={status}"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(", {}", parts.join(", "))
    }
}

pub fn collection_dimension(value: &Value) -> Option<usize> {
    let vectors = value
        .get("result")?
        .get("config")?
        .get("params")?
        .get("vectors")?;
    dimension_from_vectors(vectors)
}

fn dimension_from_vectors(value: &Value) -> Option<usize> {
    if let Some(size) = value.get("size").and_then(as_usize) {
        return Some(size);
    }
    if let Some(object) = value.as_object() {
        for (_, nested) in object {
            if let Some(size) = nested.get("size").and_then(as_usize) {
                return Some(size);
            }
        }
    }
    None
}

fn as_usize(value: &Value) -> Option<usize> {
    if let Some(number) = value.as_u64() {
        return usize::try_from(number).ok();
    }
    if let Some(number) = value.as_f64() {
        if number.is_finite()
            && number >= 0.0
            && number.fract() == 0.0
            && number <= usize::MAX as f64
        {
            return Some(number as usize);
        }
    }
    None
}

fn percent_encode_segment(value: &str) -> String {
    use std::fmt::Write as _;
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                output.push(byte as char);
            }
            _ => {
                let _ = write!(output, "%{byte:02X}");
            }
        }
    }
    output
}

const MAX_QDRANT_DOCTOR_RESPONSE_BYTES: usize = 1_048_576;

fn read_bounded_qdrant_json(
    response: reqwest::blocking::Response,
    read_err: &str,
    parse_err: &str,
) -> Result<Value, String> {
    use std::io::Read as _;

    if let Some(len) = response.content_length() {
        if len > MAX_QDRANT_DOCTOR_RESPONSE_BYTES as u64 {
            return Err("Qdrant 応答が大きすぎます".to_string());
        }
    }
    let mut buf = Vec::new();
    response
        .take(MAX_QDRANT_DOCTOR_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| read_err.to_string())?;
    if buf.len() > MAX_QDRANT_DOCTOR_RESPONSE_BYTES {
        return Err("Qdrant 応答が大きすぎます".to_string());
    }
    let text = std::str::from_utf8(&buf).map_err(|_| parse_err.to_string())?;
    if text.trim().is_empty() {
        return Err(parse_err.to_string());
    }
    serde_json::from_str::<Value>(text).map_err(|_| parse_err.to_string())
}

fn list_collections(
    endpoint: &ragcore::config::ValidatedEndpoint,
    timeout_secs: f64,
) -> Result<Vec<String>, String> {
    let url = format!("{}/collections", endpoint.url().trim_end_matches('/'));
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(request_timeout(timeout_secs))
        .build()
        .map_err(|_| {
            "Qdrant クライアントを構築できません（QDRANT_URL の形式を確認してください）".to_string()
        })?;
    let response = client
        .get(&url)
        .timeout(request_timeout(timeout_secs))
        .send()
        .map_err(|error| {
            let cause = if error.is_timeout() {
                "タイムアウト"
            } else if error.is_connect() {
                "接続を拒否されました"
            } else {
                "送信に失敗しました"
            };
            // 対処は hint 行に書くので、ここでは原因だけを述べる（同じ案内を二重に出さない）。
            format!("Qdrant への接続に失敗しました: {cause}")
        })?;
    let status = response.status().as_u16();
    if status >= 400 {
        return Err(format!("Qdrant collection listing failed: HTTP {status}"));
    }
    let value = read_bounded_qdrant_json(
        response,
        "Qdrant 応答の読み取りに失敗しました（応答が途中で切れた可能性があります。再実行してください）",
        "Qdrant collection listing response could not be parsed",
    )?;
    parse_collections_response(&value)
}

fn fetch_collection(
    endpoint: &ragcore::config::ValidatedEndpoint,
    collection: &str,
    timeout_secs: f64,
) -> Result<Option<Value>, String> {
    let url = format!(
        "{}/collections/{}",
        endpoint.url().trim_end_matches('/'),
        percent_encode_segment(collection)
    );
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(request_timeout(timeout_secs))
        .build()
        .map_err(|_| "Qdrant への接続に失敗しました".to_string())?;
    let response = client
        .get(&url)
        .timeout(request_timeout(timeout_secs))
        .send()
        .map_err(|_| "Qdrant への接続に失敗しました".to_string())?;
    let status = response.status().as_u16();
    if status == 404 {
        return Ok(None);
    }
    if status >= 400 {
        return Err(format!("Qdrant collection check failed: HTTP {status}"));
    }
    let value = read_bounded_qdrant_json(
        response,
        "Qdrant 応答の読み取りに失敗しました",
        "Qdrant collection response could not be parsed",
    )?;
    Ok(Some(value))
}

fn request_timeout(secs: f64) -> std::time::Duration {
    use std::time::Duration;
    if secs.is_finite() && secs > 0.0 && secs <= 86_400.0 {
        Duration::from_secs_f64(secs)
    } else {
        Duration::from_secs_f64(300.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// keyword の走査上限は RAG_QDRANT_MAX_SCROLL_PAGES × 256 で決まる。
    #[test]
    fn keyword_scan_limit_follows_env() {
        // 環境変数を触らない既定値（100 ページ = 25,600）。
        if std::env::var("RAG_QDRANT_MAX_SCROLL_PAGES").is_err() {
            assert_eq!(keyword_scan_limit(), 25_600);
        }
    }

    #[test]
    fn make_check_preserves_fields() {
        let check = make_check("config", "ok", "message", "suggestion");
        assert_eq!(check.name, "config");
        assert_eq!(check.status, "ok");
        assert_eq!(check.message, "message");
        assert_eq!(check.suggestion, "suggestion");
    }

    #[test]
    fn embedding_check_url_follows_backend() {
        assert_eq!(
            resolve_embedding_check_url(false, "https://ignored", "http://127.0.0.1:8090"),
            Some("http://127.0.0.1:8090/v1/models".to_string())
        );
        assert_eq!(
            resolve_embedding_check_url(true, "https://example.invalid/v1/", "http://ignored"),
            Some("https://example.invalid/v1/models".to_string())
        );
        assert_eq!(resolve_embedding_check_url(false, "x", ""), None);
    }

    #[test]
    fn embedding_failure_hint_distinguishes_cloud_http_statuses() {
        assert!(embedding_failure_hint(true, Some(401)).contains("API key"));
        assert!(embedding_failure_hint(true, Some(403)).contains("API key"));
        assert!(embedding_failure_hint(true, Some(404)).contains("RAG_CLOUD_BASE_URL"));
        assert!(embedding_failure_hint(true, Some(500)).contains("cloud endpoint"));
        assert!(embedding_failure_hint(true, None).contains("unreachable"));
        assert!(embedding_failure_hint(false, Some(500)).contains("llama-server"));
    }

    #[test]
    fn check_line_includes_hint_only_on_error() {
        let ok = make_check("config", STATUS_OK, "fine", "No action needed.");
        assert_eq!(check_line(&ok), "[ok] config: fine");
        let err = make_check("config", STATUS_ERROR, "bad", "Fix it.");
        assert!(check_line(&err).contains("hint: Fix it."));
    }

    #[test]
    fn split_staging_separates_recreate_leftovers() {
        let unused = vec![
            "docs__staging".to_string(),
            "other".to_string(),
            "x__staging".to_string(),
        ];
        let (staging, leftovers) = split_staging(&unused);
        assert_eq!(staging.len(), 2);
        assert_eq!(leftovers.len(), 1);
        assert_eq!(leftovers[0], "other");
    }

    #[test]
    fn diff_collections_reports_missing_and_unused() {
        let existing = vec!["a".to_string(), "b".to_string()];
        let (present, unused) = diff_collections("a", &existing);
        assert!(present);
        assert_eq!(unused, vec!["b".to_string()]);

        let (present, unused) = diff_collections("z", &existing);
        assert!(!present);
        assert_eq!(unused, vec!["a".to_string(), "b".to_string()]);

        let (present, unused) = diff_collections("a", &[]);
        assert!(!present);
        assert!(unused.is_empty());
    }

    #[test]
    fn exit_code_is_one_when_any_check_errors() {
        let checks = vec![
            make_check("config", "ok", "ok", "none"),
            make_check("corpus", "error", "missing", "fix"),
        ];
        assert_eq!(exit_code(&checks), 1);
        assert!(has_error(&checks));
    }

    #[test]
    fn exit_code_is_zero_without_errors() {
        let checks = vec![
            make_check("config", "ok", "ok", "none"),
            make_check("corpus", "skip", "skipped", "none"),
        ];
        assert_eq!(exit_code(&checks), 0);
        assert!(!has_error(&checks));
    }

    #[test]
    fn parse_collections_response_reads_names() {
        let value = json!({
            "result": {
                "collections": [
                    { "name": "rag_poc_docs" },
                    { "name": "other" }
                ]
            }
        });
        assert_eq!(
            parse_collections_response(&value).unwrap(),
            vec!["rag_poc_docs".to_string(), "other".to_string()]
        );
    }

    #[test]
    fn parse_collections_response_rejects_missing_collections() {
        let value = json!({ "result": {} });
        assert!(parse_collections_response(&value).is_err());
    }

    #[test]
    fn collection_summary_includes_points_and_status() {
        let info = json!({"result": {"points_count": 81, "status": "green"}});
        assert_eq!(collection_summary(&info), ", points_count=81, status=green");
        // 片方だけでも出す。
        let partial = json!({"result": {"points_count": 3}});
        assert_eq!(collection_summary(&partial), ", points_count=3");
        // 取得できない場合は空文字（メッセージを汚さない）。
        assert_eq!(collection_summary(&json!({"result": {}})), "");
    }

    #[test]
    fn collection_dimension_reads_unnamed_vector_size() {
        let value = json!({
            "result": {
                "config": {
                    "params": {
                        "vectors": {
                            "size": 1536,
                            "distance": "Cosine"
                        }
                    }
                }
            }
        });
        assert_eq!(collection_dimension(&value), Some(1536));
    }

    #[test]
    fn collection_dimension_reads_named_vector_size() {
        let value = json!({
            "result": {
                "config": {
                    "params": {
                        "vectors": {
                            "text": { "size": 768, "distance": "Cosine" }
                        }
                    }
                }
            }
        });
        assert_eq!(collection_dimension(&value), Some(768));
    }

    #[test]
    fn collection_dimension_returns_none_for_missing_size() {
        let value = json!({
            "result": {
                "config": {
                    "params": {
                        "vectors": { "distance": "Cosine" }
                    }
                }
            }
        });
        assert_eq!(collection_dimension(&value), None);
    }

    fn spawn_single_http_response(status_line: &str, body: Vec<u8>) -> String {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let status_line = status_line.to_string();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let header = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn list_collections_rejects_oversized_response() {
        let base =
            spawn_single_http_response("200 OK", vec![b' '; MAX_QDRANT_DOCTOR_RESPONSE_BYTES + 16]);
        let cfg = ragcore::config::Config {
            qdrant_url: base,
            ..ragcore::config::Config::from_env().expect("config")
        };
        let endpoint = cfg.qdrant_endpoint().expect("url");
        let err = list_collections(&endpoint, 2.0).expect_err("oversized response must fail");
        assert!(err.contains("大きすぎます"), "unexpected: {err}");
    }

    #[test]
    fn fetch_collection_rejects_oversized_response() {
        let base =
            spawn_single_http_response("200 OK", vec![b' '; MAX_QDRANT_DOCTOR_RESPONSE_BYTES + 16]);
        let cfg = ragcore::config::Config {
            qdrant_url: base,
            ..ragcore::config::Config::from_env().expect("config")
        };
        let endpoint = cfg.qdrant_endpoint().expect("url");
        let err =
            fetch_collection(&endpoint, "docs", 2.0).expect_err("oversized response must fail");
        assert!(err.contains("大きすぎます"), "unexpected: {err}");
    }

    #[test]
    fn embedding_check_url_enforces_endpoint_validation() {
        let mut cfg = ragcore::config::Config::from_env().expect("config");
        cfg.cloud.enabled = false;
        cfg.allow_remote_endpoints = false;
        cfg.llama_server_url = "https://untrusted.example.invalid:8090".to_string();
        assert_eq!(embedding_check_url(&cfg), None);

        cfg.llama_server_url = "http://127.0.0.1:8090".to_string();
        assert_eq!(
            embedding_check_url(&cfg),
            Some("http://127.0.0.1:8090/v1/models".to_string())
        );

        cfg.cloud.enabled = true;
        cfg.cloud.base_url = "http://127.0.0.1:8090/v1".to_string();
        assert_eq!(
            embedding_check_url(&cfg),
            None,
            "cloud endpoint must require https"
        );
    }
}
