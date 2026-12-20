use std::path::Path;

use serde_json::{json, Value};

use crate::render::{emit, write_file_atomic};
use crate::MAX_CORPUS_PREVIEW_BYTES;

/// `init --preset` が生成する `.env` の本文（純粋関数）。
///
/// 認証情報は `<SET_ME>` プレースホルダだけを書き、実際の値は書かない。
pub fn preset_env(preset: &str) -> Result<String, String> {
    let body = match preset {
        "local" => "RAG_CORPUS_DIR=corpus-subset\nQDRANT_URL=http://127.0.0.1:6333\nLLAMA_SERVER_URL=http://127.0.0.1:8090\nEMBED_MODEL=qwen2.5:3b\nCHAT_MODEL=qwen2.5:3b\nRAG_VECTOR_SIZE=2048\nCHUNK_SIZE=800\nCHUNK_OVERLAP=100\n",
        "gemini" => "RAG_CORPUS_DIR=corpus-subset\nQDRANT_URL=http://127.0.0.1:6333\nRAG_CLOUD_ENABLED=1\nRAG_CLOUD_CHAT_ENABLED=1\nRAG_PRESET=gemini\nRAG_CLOUD_EMBED_MODEL=gemini-embedding-2\nRAG_CLOUD_EMBED_DIMENSION=3072\nRAG_VECTOR_SIZE=3072\nCHUNK_SIZE=800\nCHUNK_OVERLAP=100\nRAG_ALLOW_REMOTE_ENDPOINTS=1\nRAG_ALLOWED_ENDPOINT_HOSTS=generativelanguage.googleapis.com\nOPENCODE_API_KEY=\"<SET_ME>\"\n",
        "nvidia" => "RAG_CORPUS_DIR=corpus-subset\nQDRANT_URL=http://127.0.0.1:6333\nRAG_CLOUD_ENABLED=1\nRAG_CLOUD_CHAT_ENABLED=1\nRAG_PRESET=nvidia\nRAG_CLOUD_EMBED_MODEL=nvidia/nemotron-3.5-embed-1b\nRAG_CLOUD_EMBED_DIMENSION=2048\nRAG_VECTOR_SIZE=2048\nCHUNK_SIZE=800\nCHUNK_OVERLAP=100\nRAG_ALLOW_REMOTE_ENDPOINTS=1\nRAG_ALLOWED_ENDPOINT_HOSTS=integrate.api.nvidia.com\nOPENCODE_API_KEY=\"<SET_ME>\"\n",
        // OpenCode Go は埋め込みを提供しないため、埋め込みは別プロバイダ（既定は NVIDIA NIM）に置く。
        // 埋め込み側の次元に合わせて RAG_VECTOR_SIZE を揃えないと設定検証で止まる。
        "opencode-go" => "RAG_CORPUS_DIR=corpus-subset\nQDRANT_URL=http://127.0.0.1:6333\nRAG_CLOUD_ENABLED=1\nRAG_CLOUD_CHAT_ENABLED=1\nRAG_PRESET=opencode-go\nRAG_CLOUD_MODEL=deepseek-v4.1-flash\n# 埋め込みは OpenCode Go では提供されない。例: NVIDIA NIM の無料枠を使う\nRAG_CLOUD_EMBED_MODEL=nvidia/nemotron-3.5-embed-1b\nRAG_CLOUD_EMBED_DIMENSION=2048\nRAG_VECTOR_SIZE=2048\nRAG_ALLOW_REMOTE_ENDPOINTS=1\nRAG_ALLOWED_ENDPOINT_HOSTS=opencode.ai,integrate.api.nvidia.com\nOPENCODE_GO_API_KEY=\"<SET_ME>\"\nOPENCODE_API_KEY=\"<SET_ME>\"\n",
        _ => return Err("unknown preset for init: use local | gemini | nvidia | opencode-go".to_string()),
    };
    Ok(body.to_string())
}

/// heldout の下書きをコーパスから埋める。query は見出し、expected は最初の語を使う。
/// 本文から query 候補（最初の見出し）と expected 候補（最初の内容語）を取り出す。
pub(crate) fn draft_query_and_term(body: &str) -> (Option<String>, Option<String>) {
    let heading = body
        .lines()
        .find(|line| line.trim_start().starts_with('#'))
        .map(|line| line.trim_start_matches('#').trim().to_string())
        .filter(|line| !line.is_empty());
    let term = body
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(|line| line.split_whitespace())
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .find(|word| word.chars().count() >= 2)
        .map(str::to_string);
    (heading, term)
}

/// コーパス内の相対パス `source` を検証し、`canonical_root` 配下の通常ファイルへ解決する。
///
/// `..` による親ディレクトリ走査、絶対パス、NUL バイト、および symlink（途中ディレクトリを含む）は
/// すべて拒否し、`canonicalize` 後も `canonical_root` 配下に収まることを確認する。
pub(crate) fn resolve_corpus_source(
    canonical_root: &Path,
    source: &str,
) -> Option<std::path::PathBuf> {
    use std::path::Component;

    if source.is_empty()
        || source.contains('\0')
        || source.starts_with('/')
        || source.starts_with('\\')
    {
        return None;
    }
    let mut cursor = canonical_root.to_path_buf();
    let mut has_normal = false;
    for component in Path::new(source).components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(part) => {
                has_normal = true;
                cursor.push(part);
                let meta = std::fs::symlink_metadata(&cursor).ok()?;
                if meta.file_type().is_symlink() {
                    return None;
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if !has_normal {
        return None;
    }
    let meta = std::fs::symlink_metadata(&cursor).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let canonical_target = std::fs::canonicalize(&cursor).ok()?;
    if !canonical_target.starts_with(canonical_root) {
        return None;
    }
    Some(canonical_target)
}

/// simple_queries は検索結果に対して `expected` が source の部分一致になる必要があるため、
/// ファイル名（拡張子なし）を expected にする。
pub(crate) fn fill_simple_from_corpus(
    skeleton: &mut Value,
    root: &std::path::Path,
    names: &[String],
) {
    let Ok(canonical_root) = std::fs::canonicalize(root) else {
        return;
    };
    let Some(entries) = skeleton["simple_queries"].as_array_mut() else {
        return;
    };
    let mut filled = 0usize;
    for entry in entries {
        let query_is_placeholder = entry["query"]
            .as_str()
            .map(|value| value.contains("<FILL_QUERY>") || value.trim().is_empty())
            .unwrap_or(true);
        let expected_is_placeholder = entry["expected"]
            .as_array()
            .map(|values| {
                values.is_empty()
                    || values.iter().all(|value| {
                        value
                            .as_str()
                            .map(|v| v.contains("<FILL_TERM>"))
                            .unwrap_or(false)
                    })
            })
            .unwrap_or(true);
        // simple_queries はコーパスとの対応を持たないので、無ければ先頭ファイルを使う。
        let source = entry["relevant_sources"][0]
            .as_str()
            .or_else(|| entry["source"].as_str())
            .map(str::to_string)
            .or_else(|| names.first().cloned());
        let Some(source) = source else {
            continue;
        };
        let Some(path) = resolve_corpus_source(&canonical_root, &source) else {
            continue;
        };
        let Ok(body) = ragcore::fsutil::read_to_string_limited(&path, MAX_CORPUS_PREVIEW_BYTES)
        else {
            continue;
        };
        let (heading, _) = draft_query_and_term(&body);
        let mut did_fill = false;
        if query_is_placeholder {
            if let Some(heading) = heading {
                entry["query"] = json!(heading);
                did_fill = true;
            }
        }
        if expected_is_placeholder {
            // `expected` はヒットの source への部分一致。ファイル名を使う。
            let stem = std::path::Path::new(&source)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&source)
                .to_string();
            entry["expected"] = json!([stem]);
            did_fill = true;
        }
        if did_fill {
            entry["auto_filled"] = json!(true);
            filled += 1;
        }
    }
    if filled > 0 {
        eprintln!("[gen-qrels] auto-fill: filled {filled} simple_queries");
    }
}

pub(crate) fn fill_qrels_from_corpus(
    skeleton: &mut Value,
    root: &std::path::Path,
    names: &[String],
) {
    fill_simple_from_corpus(skeleton, root, names);
    let Ok(canonical_root) = std::fs::canonicalize(root) else {
        return;
    };
    let Some(entries) = skeleton["heldout_queries"].as_array_mut() else {
        return;
    };
    let mut filled = 0usize;
    let mut skipped = 0usize;
    for entry in entries {
        // 既に手で書かれた値は上書きしない（プレースホルダのみ埋める）。
        let query_is_placeholder = entry["query"]
            .as_str()
            .map(|value| value.contains("<FILL_QUERY>") || value.trim().is_empty())
            .unwrap_or(true);
        let Some(source) = entry["relevant_sources"][0].as_str().map(str::to_string) else {
            skipped += 1;
            continue;
        };
        let Some(path) = resolve_corpus_source(&canonical_root, &source) else {
            skipped += 1;
            continue;
        };
        let Ok(body) = ragcore::fsutil::read_to_string_limited(&path, MAX_CORPUS_PREVIEW_BYTES)
        else {
            skipped += 1;
            continue;
        };
        // 見出し行（# で始まる）を query 候補にし、無ければ先頭行を使う。
        let heading = body
            .lines()
            .find(|line| line.trim_start().starts_with('#'))
            .map(|line| line.trim_start_matches('#').trim().to_string())
            .filter(|line| !line.is_empty());
        let mut did_fill = false;
        if let Some(heading) = heading {
            if query_is_placeholder {
                entry["query"] = json!(heading);
                did_fill = true;
            }
        }
        // heldout は `relevant_sources` だけで採点するので `expected` は書かない
        // （書くと「こちらも効く」と誤解させる）。
        let _ = &body;
        if did_fill {
            entry["auto_filled"] = json!(true);
            filled += 1;
        } else {
            skipped += 1;
        }
    }
    eprintln!("[gen-qrels] auto-fill: filled {filled}, left as-is {skipped}");
}

/// qrels のスケルトンを書き出す。
pub(crate) fn run_gen_qrels(
    config: &ragcore::config::Config,
    output: &str,
    heldout_limit: usize,
    force: bool,
    auto_fill: bool,
) -> Result<(), String> {
    if heldout_limit == 0 {
        return Err("--heldout-limit must be positive".to_string());
    }
    let path = std::path::Path::new(output);
    if path.exists() && !force {
        return Err(format!(
            "{output} already exists; pass --force to overwrite"
        ));
    }
    let root = config.resolve_corpus_dir(&config.corpus_dir)?;
    let files = ragcore::ingest::collect_markdown(&root)?;
    let names: Vec<String> = files
        .iter()
        .filter_map(|file| {
            file.strip_prefix(&root)
                .ok()
                .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    if names.is_empty() {
        return Err("corpus has no Markdown files; refusing to write an empty qrels".to_string());
    }
    let mut skeleton = ragcore::evaluate::qrels_skeleton(&names, heldout_limit);
    if auto_fill {
        // コーパスだけから下書きを作る（検索は使わない）。人手確認が前提である旨は出力に残す。
        fill_qrels_from_corpus(&mut skeleton, &root, &names);
    }
    let text = serde_json::to_string_pretty(&skeleton).map_err(|error| error.to_string())?;
    write_file_atomic(output, &format!("{text}\n"))?;
    let heldout = skeleton["heldout_queries"]
        .as_array()
        .map(Vec::len)
        .unwrap_or(0);
    let hint = if auto_fill {
        "auto-fill drafted queries for simple and heldout (simple additionally gets expected); review them before trusting the scores"
    } else {
        "fill <FILL_QUERY> and <FILL_TERM> (heldout and simple), then run evaluate"
    };
    println!("wrote {output} with {heldout} heldout entries; {hint}");
    Ok(())
}

pub(crate) fn run_init(preset: &str, output: &str, force: bool) -> Result<(), String> {
    let body = preset_env(preset)?;
    let path = std::path::Path::new(output);
    if path.exists() && !force {
        return Err(format!(
            "{output} already exists; pass --force to overwrite"
        ));
    }
    write_file_atomic(output, &body)?;
    if body.contains("<SET_ME>") {
        println!("wrote {output} for preset {preset}; replace <SET_ME> with your API key");
    } else {
        // local プリセットのようにキー不要な場合は、存在しないプレースホルダを探させない。
        println!("wrote {output} for preset {preset} (no API key required)");
    }
    // 生成物は自動で読み込まれないため、次の 2 手を必ず案内する。
    println!("next: set -a; source {output}; set +a   # load the env into this shell");
    println!("then: ragcore doctor --format text       # fix any [error] before ingest");
    Ok(())
}

/// CLI の `--collection` を設定へ反映する（環境変数より優先）。
pub(crate) fn apply_collection(config: &mut ragcore::config::Config, collection: Option<&str>) {
    if let Some(name) = collection {
        config.collection = name.to_string();
    }
}

/// 実効設定を表示する。`Config` の Debug は API キーを redacted にするため、そのまま使う。
pub(crate) fn run_config_show(
    config: &ragcore::config::Config,
    format: &str,
    output: &Option<String>,
) -> Result<(), String> {
    if !matches!(format, "text" | "json") {
        return Err(format!("unknown --format '{format}'; use text | json"));
    }
    let out = if format == "json" {
        serde_json::to_string_pretty(&json!({
            "collection": config.collection,
            "corpus_dir": config.corpus_dir.display().to_string(),
            "vector_size": config.vector_size,
            "chunk_size": config.chunk_size,
            "chunk_overlap": config.chunk_overlap,
            "top_k": config.top_k,
            "keyword_ngram": config.keyword_ngram,
            "checkpoint": config.ingest_checkpoint,
            "prune": config.ingest_prune,
            // 検索・評価の挙動を左右する値も出す（秘密値は含めない）。
            "rerank_max_docs": config.rerank_max_docs,
            "rerank_prompt_style": config.rerank_prompt_style,
            "embed_model": config.embed_model,
            "chat_model": config.chat_model,
            "question_max_chars": config.question_max_chars,
            "llama_timeout_secs": config.llama_timeout_secs,
            "qdrant_timeout_secs": config.qdrant_timeout_secs,
            "answer_timeout_secs": config.answer_timeout_secs,
            // 挙動の切り分けに効くフラグ類（秘密値は含めない）。
            "allow_external_corpus": config.allow_external_corpus,
            "allow_remote_endpoints": config.allow_remote_endpoints,
            "allowed_endpoint_hosts": config.allowed_endpoint_hosts,
            "chat_session_id": config.chat_session_id,
            "cloud": {
                "enabled": config.cloud.enabled,
                "chat_enabled": config.cloud.chat_enabled,
                "base_url": config.cloud.base_url,
                "embed_model": config.cloud.embed_model,
                "model": config.cloud.model,
                "timeout_secs": config.cloud.timeout_secs,
                "encoding_format": config.cloud.encoding_format,
            },
        }))
        .map_err(|error| error.to_string())?
    } else {
        format!(
            "collection: {}\ncorpus_dir: {}\nvector_size: {}\nchunk_size: {} (overlap {})\ntop_k: {}\nkeyword_ngram: {}\nrerank_max_docs: {} (style {})\nllama_timeout_secs: {}\nqdrant_timeout_secs: {}\nanswer_timeout_secs: {}\ncloud.enabled: {}\ncloud.base_url: {}\ncloud.embed_model: {}\ncloud.model: {}\ncheckpoint: {}\nprune: {}\n",
            config.collection,
            config.corpus_dir.display(),
            config.vector_size,
            config.chunk_size,
            config.chunk_overlap,
            config.top_k,
            config.keyword_ngram,
            config.rerank_max_docs,
            config.rerank_prompt_style,
            config.llama_timeout_secs,
            config.qdrant_timeout_secs,
            config.answer_timeout_secs,
            config.cloud.enabled,
            config.cloud.base_url,
            config.cloud.embed_model,
            config.cloud.model,
            config.ingest_checkpoint,
            config.ingest_prune,
        )
    };
    emit(&out, output)?;
    Ok(())
}
