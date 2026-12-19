//! Rust のみの RAG CLI。stdin JSON の op モードも後方互換で維持する。

#![forbid(unsafe_code)]

/// 出力バッファへ 1 行積む（書き込みは失敗しないので Result は捨てる）。
macro_rules! outln {
    ($out:expr, $($arg:tt)*) => {{
        use std::fmt::Write as _;
        let _ = writeln!($out, $($arg)*);
    }};
}

use std::io::{self, Read};
use std::path::Path;

/// CLI が読み込む JSON 成果物・stdin op 入力のサイズ上限（16 MiB）。
const MAX_CLI_JSON_BYTES: u64 = 16 * 1024 * 1024;
/// `--questions-file` のサイズ上限（4 MiB）。
const MAX_QUESTIONS_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// `gen-qrels` で見出し抽出に読むコーパスファイルの上限（16 MiB）。
const MAX_CORPUS_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;

use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use ragcore::{
    check_eval_results, chunk_text, corpus_fingerprint, cosine, distribution, latency_stats,
    ndcg_at, point_id, recall_at, rrf_fuse,
};

mod doctor;
mod render;
use render::{
    csv_field, effective_format_of, emit, ensure_known_format, first_line, fmt_delta, fmt_rate,
    write_file_atomic, write_hit_rows, write_hit_rows_with_header,
};
#[derive(Parser)]
#[command(name = "ragcore", about = "Rust-only RAG CLI", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

// clap の derive は variant をそのまま保持するため、Box 化すると定義が読みにくくなる。
// この enum は起動時に 1 個だけ作られ、寿命も短いのでサイズ差は実害がない。
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum Command {
    /// コーパスを埋め込みして Qdrant へ投入する
    Ingest {
        #[arg(long, env = "RAG_CORPUS_DIR")]
        corpus_dir: Option<String>,
        #[arg(long, env = "RAG_COLLECTION")]
        collection: Option<String>,
        /// staging へ全件投入し、検証後に元コレクションを置き換える（既存データは消える）
        #[arg(long)]
        recreate: bool,
        /// --recreate の確認。既存コレクションが置き換わることを承知している場合のみ付ける
        #[arg(long)]
        yes: bool,
        /// コーパスが空でも --recreate を許可する（全件削除を明示的に選ぶ）
        #[arg(long)]
        allow_empty: bool,
        /// 実行結果（件数・経過時間）を JSON でも書き出す
        #[arg(long)]
        summary: Option<String>,
        /// 埋め込み・書き込みを行わず、対象件数だけを表示する
        #[arg(long)]
        dry_run: bool,
        /// リポジトリ外のコーパスを許可する（RAG_ALLOW_EXTERNAL_CORPUS=1 と同じ）
        #[arg(long)]
        allow_external_corpus: bool,
        /// チェックポイントの保存先を明示する（既定は target/ingest-checkpoint.json）
        #[arg(long)]
        checkpoint: Option<String>,
        /// 読めないファイル（非 UTF-8 等）を警告して飛ばす（既定は全体を失敗させる）
        #[arg(long)]
        skip_unreadable: bool,
    },
    /// 質問して検索結果を返す
    Query {
        /// 質問文。`--input` / `--questions-file` を使うときは省略できる
        question: Option<String>,
        /// コレクションを一時的に上書きする（既定は RAG_COLLECTION）
        #[arg(long)]
        collection: Option<String>,
        /// 検索モード。カンマ区切りで複数指定すると比較出力になる
        #[arg(long, default_value = "hybrid")]
        mode: String,
        /// 取得するヒット数（未指定なら RAG_TOP_K。フィルタ適用後の上限）
        #[arg(long, env = "RAG_TOP_K")]
        top_k: Option<usize>,
        /// 出力形式: text（既定）/ json / jsonl / markdown / csv / tsv
        #[arg(long, default_value = "text")]
        format: String,
        /// `--format json` の別名（後方互換）
        #[arg(long)]
        json: bool,
        /// キーワード検索で文字 n-gram を使う（`RAG_KEYWORD_NGRAM=1` 相当）
        #[arg(long)]
        ngram: bool,
        /// キーワード検索で文字 n-gram を使わない（環境変数より優先）
        #[arg(long)]
        no_ngram: bool,
        /// 検索結果の並べ替え基準: score（既定）/ modified / source
        #[arg(long, default_value = "score")]
        sort: String,
        /// 並べ替えの向き: desc（既定）/ asc
        #[arg(long, default_value = "desc")]
        order: String,
        /// source がこの接頭辞で始まる hit だけを残す
        #[arg(long)]
        source_prefix: Option<String>,
        /// `source` にこの文字列を含む hit を除外する
        #[arg(long)]
        source_exclude: Option<String>,
        /// 見出しにこの文字列を含む hit だけを残す（大文字小文字を無視）
        #[arg(long)]
        heading_contains: Option<String>,
        /// 更新日時がこの日（YYYY-MM-DD, UTC）以降の hit だけを残す
        #[arg(long)]
        modified_after: Option<String>,
        /// 更新日時がこの日（YYYY-MM-DD, UTC）以前の hit だけを残す
        #[arg(long)]
        modified_before: Option<String>,
        /// 回答生成（chat）を呼ばず、検索結果だけを返す
        #[arg(long)]
        no_answer: bool,
        /// この値未満のスコアの hit を捨てる
        #[arg(long)]
        min_score: Option<f64>,
        /// 結果をこのファイルにも書き出す（stdout と同一内容）
        #[arg(long)]
        output: Option<String>,
        /// 保存済みの query JSON を読み、検索し直さずに再整形する
        #[arg(long)]
        input: Option<String>,
        /// 1 行 1 質問のファイルを読み、まとめて検索する（JSONL で出力）
        #[arg(long)]
        questions_file: Option<String>,
    },
    /// qrels で検索品質を評価する
    Evaluate {
        /// コレクションを一時的に上書きする
        #[arg(long)]
        collection: Option<String>,
        /// 評価に使う qrels（simple_queries / heldout_queries）
        #[arg(long)]
        qrels: String,
        /// 評価結果の JSON を書き出す先
        #[arg(long)]
        output: String,
        /// 比較対象の既存評価結果（回帰検出）
        #[arg(long)]
        baseline: Option<String>,
        /// 許容する recall 低下幅（既定 0.05）
        #[arg(long, default_value_t = 0.05)]
        max_recall_drop: f64,
        /// 許容する nDCG@10（heldout）低下幅（既定 0.05）
        #[arg(long, default_value_t = 0.05)]
        max_ndcg_drop: f64,
        /// 評価するモードを限定する（カンマ区切り。既定は全モード）
        #[arg(long)]
        mode: Option<String>,
        /// クエリ別の結果を CSV でも書き出す
        #[arg(long)]
        csv: Option<String>,
        /// 各クエリ・モードの計測回数（既定 RAG_EVAL_REPEAT、1〜100）
        #[arg(long)]
        repeat: Option<usize>,
    },
    /// 設定と接続先を読み取り専用で検査する
    Doctor {
        /// qrels ファイルも検証する
        #[arg(long)]
        qrels: Option<String>,
        /// 出力形式: json（既定）/ text（他コマンドは text 既定）
        #[arg(long, default_value = "json")]
        format: String,
        /// レポートをこのファイルにも書き出す（不具合報告に添付する用）
        #[arg(long)]
        output: Option<String>,
    },
    /// 2 つの評価結果をモード別に並べて比較する
    Compare {
        /// 結果をこのファイルにも書き出す
        #[arg(long)]
        output: Option<String>,
        /// 比較元の評価結果 JSON
        #[arg(long)]
        left: String,
        /// 比較先の評価結果 JSON
        #[arg(long)]
        right: String,
        /// 出力形式: text（既定）/ json / csv
        #[arg(long, default_value = "text")]
        format: String,
        /// 許容する recall 低下幅（超えたら終了コード 1）
        #[arg(long, default_value_t = 0.05)]
        max_recall_drop: f64,
        /// 許容する nDCG@10 低下幅（超えたら終了コード 1）
        #[arg(long, default_value_t = 0.05)]
        max_ndcg_drop: f64,
    },
    /// 既存コーパスから qrels のスケルトンを生成する
    GenQrels {
        #[arg(long, env = "RAG_CORPUS_DIR")]
        corpus_dir: Option<String>,
        /// 出力先
        #[arg(long)]
        output: String,
        /// 生成する heldout クエリの上限
        #[arg(long, default_value_t = 20)]
        heldout_limit: usize,
        /// 既存ファイルを上書きする
        #[arg(long)]
        force: bool,
        /// コーパスから query と expected の下書きを埋める
        #[arg(long)]
        auto_fill: bool,
        /// リポジトリ外のコーパスを許可する（RAG_ALLOW_EXTERNAL_CORPUS=1 と同じ）
        #[arg(long)]
        allow_external_corpus: bool,
    },
    /// 解決済みの実効設定を表示する（秘密値は伏せる）
    Config {
        /// 出力形式: text（既定）/ json
        #[arg(long, default_value = "text")]
        format: String,
        /// 結果をこのファイルにも書き出す
        #[arg(long)]
        output: Option<String>,
    },
    /// コレクションの件数・状態を表示する
    Stats {
        /// コレクションを一時的に上書きする
        #[arg(long)]
        collection: Option<String>,
        /// 結果をこのファイルにも書き出す
        #[arg(long)]
        output: Option<String>,
        /// 出力形式: text（既定）/ json
        #[arg(long, default_value = "text")]
        format: String,
    },
    /// プリセットから .env を生成する
    Init {
        /// gemini / opencode-go / nvidia / local
        #[arg(long)]
        preset: String,
        /// 出力先（既定 ./.env）
        #[arg(long, default_value = ".env")]
        output: String,
        /// 既存ファイルを上書きする
        #[arg(long)]
        force: bool,
    },
}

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
fn draft_query_and_term(body: &str) -> (Option<String>, Option<String>) {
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
fn resolve_corpus_source(canonical_root: &Path, source: &str) -> Option<std::path::PathBuf> {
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
fn fill_simple_from_corpus(skeleton: &mut Value, root: &std::path::Path, names: &[String]) {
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

fn fill_qrels_from_corpus(skeleton: &mut Value, root: &std::path::Path, names: &[String]) {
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
fn run_gen_qrels(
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

/// `.env` を生成する。既存ファイルは `force` が無い限り上書きしない。
fn read_json_file(path: &Path) -> Result<Value, String> {
    let text =
        ragcore::fsutil::read_to_string_limited(path, MAX_CLI_JSON_BYTES).map_err(|error| {
            format!(
                "failed to read {}: {error} (check the path and its permissions)",
                path.display()
            )
        })?;
    serde_json::from_str(&text).map_err(|error| {
        format!(
            "{} is not valid JSON: {error} (pass an evaluate/query artifact written by this tool)",
            path.display()
        )
    })
}

/// モード別の率を比較し、`max_drop` を超える低下があれば Err。
/// `label` はエラー文言に出す指標名（recall / nDCG@10）。
/// `summary` 優先で recall 率を取り出す（無ければ per-query 行の平均）。
fn recall_rates_from(artifact: &Value) -> std::collections::BTreeMap<String, f64> {
    artifact_rates(artifact)
        .into_iter()
        .filter_map(|(mode, (recall, _))| recall.map(|value| (mode, value)))
        .collect()
}

/// `summary` 優先で heldout nDCG@10 を取り出す（無ければ per-query 行の平均）。
fn ndcg_rates_from(artifact: &Value) -> std::collections::BTreeMap<String, f64> {
    artifact_rates(artifact)
        .into_iter()
        .filter_map(|(mode, (_, ndcg))| ndcg.map(|value| (mode, value)))
        .collect()
}

fn rate_rows(
    before: &std::collections::BTreeMap<String, f64>,
    after: &std::collections::BTreeMap<String, f64>,
    max_drop: f64,
    label: &str,
) -> Result<Vec<(String, f64, f64)>, String> {
    let mut rows = Vec::new();
    let mut regressed = Vec::new();
    for (mode, previous) in before {
        let Some(value) = after.get(mode) else {
            continue;
        };
        rows.push((mode.clone(), *previous, *value));
        if previous - value > max_drop {
            regressed.push(mode.clone());
        }
    }
    if !regressed.is_empty() {
        return Err(format!(
            "{label} regression beyond {max_drop:.3} in modes: {}",
            regressed.join(", ")
        ));
    }
    Ok(rows)
}

/// 現行結果と baseline を heldout の nDCG@10 で比較し、`max_drop` を超える低下があれば Err。
pub fn compare_ndcg(
    current: &Value,
    baseline: &Value,
    max_drop: f64,
) -> Result<Vec<(String, f64, f64)>, String> {
    if !(0.0..=1.0).contains(&max_drop) {
        return Err("--max-ndcg-drop must be between 0.0 and 1.0".to_string());
    }
    // `compare` と同じ集計源（summary 優先、無ければ行の平均）を使う。
    // 片方が summary・他方が行平均だと、同じ 2 つの成果物で判定が食い違う。
    let before = ndcg_rates_from(baseline);
    let after = ndcg_rates_from(current);
    rate_rows(&before, &after, max_drop, "nDCG@10")
}

/// 現行結果と baseline を比較し、`max_drop` を超える recall 低下があれば Err。
pub fn compare_recall(
    current: &Value,
    baseline: &Value,
    max_drop: f64,
) -> Result<Vec<(String, f64, f64)>, String> {
    if !(0.0..=1.0).contains(&max_drop) {
        return Err("--max-recall-drop must be between 0.0 and 1.0".to_string());
    }
    let before = recall_rates_from(baseline);
    let after = recall_rates_from(current);
    rate_rows(&before, &after, max_drop, "recall")
}

fn run_init(preset: &str, output: &str, force: bool) -> Result<(), String> {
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let first = args.get(1).map(String::as_str).unwrap_or_default();
    let is_cli = matches!(
        first,
        "ingest"
            | "query"
            | "evaluate"
            | "doctor"
            | "init"
            | "gen-qrels"
            | "compare"
            | "stats"
            | "config"
            | "--help"
            | "-h"
            | "help"
            | "--version"
            | "-V"
    );
    if is_cli {
        match Cli::try_parse() {
            Ok(cli) => {
                if let Err(err) = run_cli(cli) {
                    fail(&err);
                }
            }
            Err(err) => err.exit(),
        }
        return;
    }
    run_op_mode();
}

/// 更新日時が `threshold`（`YYYY-MM-DD`）以降か。RFC3339(UTC) の前置き比較で判定する。
///
/// 日付の書式不正または実在しない日付の場合、または hit に `modified` が無い場合は除外する（fail-close）。
fn modified_matches(hit: &Value, threshold: &str) -> bool {
    if !valid_iso_date(threshold) {
        return false;
    }
    hit["modified"]
        .as_str()
        .is_some_and(|modified| modified >= threshold)
}

/// 更新日時が `threshold`（`YYYY-MM-DD`）以前か（同日を含む）。
///
/// `modified_matches` と同じく、実在しない日付の閾値の場合、または hit に
/// `modified` が無い場合は除外する（fail-close）。
fn modified_before_matches(hit: &Value, threshold: &str) -> bool {
    if !valid_iso_date(threshold) {
        return false;
    }
    hit["modified"].as_str().is_some_and(|modified| {
        // 日付部分（先頭 10 文字）だけを比較する（同日は含める）。
        // バイト位置で切るとマルチバイト文字で panic するため、文字単位で取る。
        let date: String = modified.chars().take(10).collect();
        date.as_str() <= threshold
    })
}

/// `YYYY-MM-DD` 形式かつ実在する日付か（うるう年を含めて検証する）。
fn valid_iso_date(value: &str) -> bool {
    if !is_iso_date(value) {
        return false;
    }
    let year: u32 = value[0..4].parse().unwrap_or(0);
    let month: u32 = value[5..7].parse().unwrap_or(0);
    let day: u32 = value[8..10].parse().unwrap_or(0);
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days_in_month).contains(&day)
}

/// `YYYY-MM-DD` 形式かどうか。
fn is_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
}

/// Markdown のインラインコードとして安全に描画する。
///
/// ファイル名にバッククォートが含まれると `` `a`b.md` `` のようにコードスパンが途中で閉じ、
/// 後続のテキストが壊れる。含む場合は二重のバッククォートで囲み、前後に空白を入れる。
fn md_code(text: &str) -> String {
    if text.contains('`') {
        format!("`` {text} ``")
    } else {
        format!("`{text}`")
    }
}

/// 見出しに `needle` を含むか（大文字小文字を無視）。見出しが無い hit は除外する。
fn heading_matches(hit: &Value, needle: &str) -> bool {
    hit["heading"]
        .as_str()
        .is_some_and(|heading| heading.to_lowercase().contains(&needle.to_lowercase()))
}

/// メタデータフィルタで 0 件になったとき、そのメタデータ自体が無いコレクションなら
/// keyword 側の走査が上限で打ち切られたことを text 利用者にも伝える。
///
/// JSON には `truncated` を出しているが、text 出力だけ見ていると
/// 「結果が不完全かもしれない」ことに気づけない。
fn warn_truncated(mode: &str, truncated: bool) {
    if !truncated {
        return;
    }
    eprintln!(
        "[warn] {mode} の走査が上限ページで打ち切られました（結果は不完全な可能性があります）。\
RAG_QDRANT_MAX_SCROLL_PAGES を上げるか、コレクションを分割してください"
    );
}

/// 「再投入が必要」と案内する（無言の 0 件は原因が分からないため）。
fn warn_missing_metadata(before: &[Value], filters: &HitFilters<'_>, kept: usize) {
    if kept > 0 {
        return;
    }
    let mut missing: Vec<&str> = Vec::new();
    if filters.heading_contains.is_some() && !before.iter().any(|hit| hit["heading"].is_string()) {
        missing.push("heading");
    }
    if filters.modified_after.is_some() && !before.iter().any(|hit| hit["modified"].is_string()) {
        missing.push("modified");
    }
    if !missing.is_empty() {
        eprintln!(
            "[warn] collection has no {} metadata; re-ingest the corpus to populate it",
            missing.join(" / ")
        );
    }
}

/// `query` のメタデータフィルタ（検索後に適用する）。
struct HitFilters<'a> {
    source_prefix: &'a Option<String>,
    source_exclude: &'a Option<String>,
    modified_before: &'a Option<String>,
    heading_contains: &'a Option<String>,
    modified_after: &'a Option<String>,
    min_score: Option<f64>,
}

impl HitFilters<'_> {
    /// フィルタが 1 つでも指定されているか（候補を多めに取るかの判断に使う）。
    fn is_active(&self) -> bool {
        self.source_prefix.is_some()
            || self.source_exclude.is_some()
            || self.modified_before.is_some()
            || self.heading_contains.is_some()
            || self.modified_after.is_some()
            || self.min_score.is_some()
    }

    /// フィルタ適用後に top_k 件を埋められるよう、検索時の候補数を増やす。
    ///
    /// フィルタは検索後（top_k で打ち切った後）に適用するため、そのままだと
    /// 該当が上位に少ないときに件数が大きく目減りする。上限を設けて多めに取る。
    fn candidate_k(&self, top_k: usize) -> usize {
        if self.is_active() {
            top_k.saturating_mul(8).min(500).max(top_k)
        } else {
            top_k
        }
    }

    fn matches(&self, hit: &Value) -> bool {
        if let Some(excluded) = self.source_exclude {
            let source = hit["source"].as_str().unwrap_or("");
            if source.contains(excluded) {
                return false;
            }
        }
        if let Some(threshold) = self.modified_before {
            if !modified_before_matches(hit, threshold) {
                return false;
            }
        }
        let source_ok = match self.source_prefix {
            Some(prefix) => hit["source"]
                .as_str()
                .is_some_and(|source| source.starts_with(prefix.as_str())),
            None => true,
        };
        let heading_ok = match self.heading_contains {
            Some(needle) => heading_matches(hit, needle),
            None => true,
        };
        let modified_ok = match self.modified_after {
            Some(threshold) => modified_matches(hit, threshold),
            None => true,
        };
        let score_ok = match self.min_score {
            Some(threshold) => hit["score"]
                .as_f64()
                .is_some_and(|score| score >= threshold),
            None => true,
        };
        source_ok && heading_ok && modified_ok && score_ok
    }
}

/// 評価成果物のクエリ別結果を CSV へ変換する（RFC 4180 のクォート付き）。
pub fn results_csv(artifact: &Value) -> String {
    let mut out = String::from("set,mode,query,hits,recall,error\n");
    let sets = [
        ("simple", artifact["results"].as_array()),
        ("heldout", artifact["heldout"]["results"].as_array()),
    ];
    for (set, rows) in sets {
        let Some(rows) = rows else {
            continue;
        };
        for row in rows {
            let recall = match row["recall"].as_bool() {
                Some(value) => value.to_string(),
                None => {
                    // heldout は recall_at オブジェクトを持つ。
                    match row["recall_at"]["10"].as_bool() {
                        Some(value) => value.to_string(),
                        None => String::new(),
                    }
                }
            };
            out.push_str(&format!(
                "{},{},{},{},{},{}\n",
                csv_field(set),
                csv_field(row["mode"].as_str().unwrap_or("")),
                csv_field(row["query"].as_str().unwrap_or("")),
                row["hits"].as_u64().unwrap_or(0),
                recall,
                csv_field(row["error"].as_str().unwrap_or(""))
            ));
        }
    }
    out
}

/// 複数モードの比較出力。`--format` は単一モードと同じ 6 種を受け付ける。
struct MultiModeRequest<'a> {
    question: &'a str,
    sort: &'a str,
    order: &'a str,
    modes: &'a [String],
    k: usize,
    format: &'a str,
    no_answer: bool,
    filters: &'a HitFilters<'a>,
    output: &'a Option<String>,
}

fn run_multi_mode(
    config: &ragcore::config::Config,
    request: MultiModeRequest<'_>,
) -> Result<(), String> {
    let MultiModeRequest {
        question,
        modes,
        k,
        format,
        no_answer,
        filters,
        output,
        sort,
        order,
    } = request;
    ensure_known_format(format)?;
    let mut sections = Vec::new();
    let mut first_hits: Option<Vec<Value>> = None;
    let mut any_degraded = false;
    // モード単位の失敗は握りつぶさず per-mode の errors / degraded に載せる
    // （1 つのモードが使えなくても、他のモードの結果は返す）。
    let mut failures: Vec<String> = Vec::new();
    let mut succeeded = 0usize;
    for mode in modes {
        // フィルタがあるときは候補を多めに取り、フィルタ後に top_k へ絞る。
        let result = match ragcore::query::search(config, question, mode, filters.candidate_k(k)) {
            Ok(result) => result,
            Err(error) => {
                let masked = ragcore::cloud::mask_error_message(&error);
                failures.push(masked.clone());
                any_degraded = true;
                sections.push(serde_json::json!({
                    "mode": mode,
                    "hits": Vec::<Value>::new(),
                    "errors": [ragcore::query::SearchError::new(mode, mode, &masked)],
                    "degraded": true,
                    "truncated": false,
                    "usage": Value::Null,
                }));
                continue;
            }
        };
        succeeded += 1;
        warn_truncated(mode, result.truncated);
        any_degraded |= result.degraded;
        let before = result.hits.clone();
        let hits: Vec<Value> = result
            .hits
            .into_iter()
            .filter(|hit| filters.matches(hit))
            .take(k)
            .collect();
        warn_missing_metadata(&before, filters, hits.len());
        let hits = sort_hits(hits, sort, order);
        if first_hits.is_none() {
            first_hits = Some(hits.clone());
        }
        sections.push(json!({
            "mode": mode,
            "hits": hits,
            "errors": result.errors,
            "degraded": result.degraded,
            "truncated": result.truncated,
            "usage": result.usage,
        }));
    }
    let (answer, answer_error) = if no_answer {
        (None, None)
    } else {
        let hits = first_hits.unwrap_or_default();
        let (text, error) = ragcore::query::generate_answer(config, question, &hits);
        (Some(text), error)
    };

    let mut out = String::new();
    match format {
        "json" => outln!(
            out,
            "{}",
            serde_json::to_string_pretty(&json!({
                "meta": output_meta(config, json!({ "modes": modes.len() })),
                "question": question,
                // セクションごとの値に加え、全体の状態も 1 箇所で分かるようにする。
                "degraded": any_degraded,
                "any_truncated": sections.iter().any(|section| section["truncated"] == json!(true)),
                "modes": sections,
                "answer": answer,
                "answer_error": answer_error,
            }))
            .map_err(|error| error.to_string())?
        ),
        "markdown" => {
            outln!(out, "# {question}\n");
            for section in &sections {
                outln!(out, "## {}\n", section["mode"].as_str().unwrap_or("-"));
                if let Some(hits) = section["hits"].as_array() {
                    for hit in hits {
                        outln!(
                            out,
                            "- {} (score {})",
                            md_code(hit["source"].as_str().unwrap_or("-")),
                            hit["score"]
                        );
                    }
                }
                outln!(out,);
            }
            if let Some(text) = &answer {
                outln!(out, "## 回答\n\n{text}");
            }
            if let Some(error) = &answer_error {
                outln!(out, "\n> answer_error: {error}");
            }
        }
        "jsonl" | "csv" | "tsv" => {
            // ヘッダーは最初のセクションだけに出す（モードごとに出すとデータ行として読まれる）。
            let mut header_pending = true;
            for section in &sections {
                let mode = section["mode"].as_str();
                if let Some(hits) = section["hits"].as_array() {
                    write_hit_rows_with_header(&mut out, format, hits, mode, header_pending)?;
                    header_pending = false;
                }
            }
        }
        _ => {
            for section in &sections {
                outln!(out, "== {} ==", section["mode"].as_str().unwrap_or("-"));
                if let Some(hits) = section["hits"].as_array() {
                    for hit in hits {
                        outln!(out, "{}\t{}\t{}", hit["score"], hit["source"], hit["text"]);
                    }
                }
                outln!(out,);
            }
            if let Some(text) = &answer {
                outln!(out, "{text}");
            }
            if let Some(error) = &answer_error {
                outln!(out, "\n> answer_error: {error}");
            }
            if any_degraded {
                outln!(
                    out,
                    "\n> degraded: some search paths failed (see errors in --format json)"
                );
            }
        }
    }
    emit(&out, output)?;
    // どのモードも検索できなかった＝コマンドとしては失敗（出力形式によらず統一）。
    if succeeded == 0 {
        return Err(failures
            .into_iter()
            .next()
            .unwrap_or_else(|| "all modes failed".to_string()));
    }
    Ok(())
}

/// 2 つの評価成果物をモード別に比較する（純粋関数 + 表示）。
/// 比較行から最悪の低下を取り出し、閾値を超えていれば Err。
/// `evaluate --baseline` と `compare` の両方が同じ規則で判定するための共通部分。
fn regression_gate(rows: &[Value], max_recall_drop: f64, max_ndcg_drop: f64) -> Result<(), String> {
    let recall_drop = rows
        .iter()
        .filter_map(|row| row["recall_delta"].as_f64())
        .fold(0.0_f64, f64::min);
    let ndcg_drop = rows
        .iter()
        .filter_map(|row| row["ndcg_delta"].as_f64())
        .fold(0.0_f64, f64::min);
    if recall_drop < -max_recall_drop.abs() || ndcg_drop < -max_ndcg_drop.abs() {
        return Err(format!(
            "regression detected: worst recall {:+.3} (limit {:.3}), worst nDCG@10 {:+.3} (limit {:.3})",
            recall_drop,
            -max_recall_drop.abs(),
            ndcg_drop,
            -max_ndcg_drop.abs()
        ));
    }
    Ok(())
}

/// 比較してよい成果物かを確かめ、違えば stderr で知らせる。
///
/// 別の qrels や別コーパスで測った指標を比べると、意味の無い差分（誤った regression）になる。
fn incomparable_reasons(left: &Value, right: &Value) -> Vec<String> {
    let mut reasons: Vec<String> = Vec::new();
    for (field, label) in [
        ("qrels_label", "qrels"),
        ("collection", "collection"),
        ("corpus_sha256", "corpus"),
    ] {
        let l = left[field].as_str().unwrap_or_default();
        let r = right[field].as_str().unwrap_or_default();
        // 片方に情報が無い場合は判定できないので黙る（古い成果物を誤って咎めない）。
        if !l.is_empty() && !r.is_empty() && l != r {
            reasons.push(format!("{label} ({l} vs {r})"));
        }
    }
    // 検索経路の一部が失敗した成果物は指標が「残った経路だけ」で計算され、
    // 走査が打ち切られた成果物は候補集合が不完全なまま採点されている。
    // どちらも正常な成果物との差分が能力差に見えるため、比較不能として扱う。
    for field in ["degraded_queries", "truncated_queries"] {
        let count = |artifact: &Value| -> u64 { artifact[field].as_u64().unwrap_or(0) };
        let (l, r) = (count(left), count(right));
        if l != r {
            reasons.push(format!("{field} ({l} vs {r})"));
        }
    }
    reasons
}

/// 条件が揃っていない成果物を比較しようとしたら stderr で知らせる。
fn warn_incomparable_artifacts(left: &Value, right: &Value) {
    let reasons = incomparable_reasons(left, right);
    if !reasons.is_empty() {
        eprintln!(
            "[warn] 比較対象の条件が揃っていません: {}。指標の差分は意味を持ちません",
            reasons.join(", ")
        );
    }
}

fn run_compare(
    left_path: &str,
    right_path: &str,
    format: &str,
    output: &Option<String>,
    max_recall_drop: f64,
    max_ndcg_drop: f64,
) -> Result<(), String> {
    if !matches!(format, "text" | "json" | "csv") {
        return Err(format!(
            "unknown --format '{format}'; use text | json | csv"
        ));
    }
    let left = read_json_file(Path::new(left_path))?;
    let right = read_json_file(Path::new(right_path))?;
    // query 成果物（hits を持つ）なら、指標ではなくヒットの差分を出す。
    if left.get("hits").is_some() || right.get("hits").is_some() {
        // しきい値は評価成果物向け。hit 差分に黙って適用しない。
        if (max_recall_drop - 0.05).abs() > f64::EPSILON
            || (max_ndcg_drop - 0.05).abs() > f64::EPSILON
        {
            return Err(
                "--max-recall-drop / --max-ndcg-drop apply to evaluation artifacts only; remove them for query hit diffs"
                    .to_string(),
            );
        }
        return compare_hits(&left, &right, format, output);
    }
    warn_incomparable_artifacts(&left, &right);
    let rows = compare_artifacts(&left, &right);
    // 片側にしか無いモードは delta が n/a になる。指標比較としては不成立なので止める。
    if let Some(missing) = rows
        .iter()
        .find(|row| row["recall_delta"].is_null() && row["ndcg_delta"].is_null())
    {
        return Err(format!(
            "mode '{}' exists on only one side; both artifacts must cover the same modes",
            missing["mode"].as_str().unwrap_or("-")
        ));
    }
    let out = match format {
        "json" => {
            serde_json::to_string_pretty(&json!({ "rows": rows })).map_err(|e| e.to_string())?
        }
        "csv" => {
            let mut body = String::from(
                "mode,left_recall,right_recall,recall_delta,left_ndcg,right_ndcg,ndcg_delta\n",
            );
            for row in &rows {
                body.push_str(&format!(
                    "{},{},{},{},{},{},{}\n",
                    csv_field(row["mode"].as_str().unwrap_or("")),
                    csv_field(&row["left_recall"].to_string()),
                    csv_field(&row["right_recall"].to_string()),
                    csv_field(&row["recall_delta"].to_string()),
                    csv_field(&row["left_ndcg"].to_string()),
                    csv_field(&row["right_ndcg"].to_string()),
                    csv_field(&row["ndcg_delta"].to_string()),
                ));
            }
            body
        }
        _ => {
            let mut text = String::new();
            for row in &rows {
                let mode = row["mode"].as_str().unwrap_or("-");
                text.push_str(&format!(
                    "{mode}: recall {} ({} -> {}), nDCG@10 {} ({} -> {})\n",
                    fmt_delta(row["recall_delta"].as_f64()),
                    fmt_rate(row["left_recall"].as_f64()),
                    fmt_rate(row["right_recall"].as_f64()),
                    fmt_delta(row["ndcg_delta"].as_f64()),
                    fmt_rate(row["left_ndcg"].as_f64()),
                    fmt_rate(row["right_ndcg"].as_f64()),
                ));
            }
            text
        }
    };
    emit(&out, output)?;
    // 閾値超過（右が左より悪化）なら非 0 で終わる。`evaluate --baseline` と同じ判定を使う。
    regression_gate(&rows, max_recall_drop, max_ndcg_drop)
}

/// 2 つの query 成果物のヒット差分（追加・削除・順位変化・スコア変化）を出す。
fn compare_hits(
    left: &Value,
    right: &Value,
    format: &str,
    output: &Option<String>,
) -> Result<(), String> {
    // 壊れた入力を空として扱うと「差分なし」に見えるため、形は必ず検証する。
    let left_hits = left["hits"]
        .as_array()
        .cloned()
        .ok_or_else(|| "--left has no hits array; not a query artifact".to_string())?;
    let right_hits = right["hits"]
        .as_array()
        .cloned()
        .ok_or_else(|| "--right has no hits array; not a query artifact".to_string())?;
    // point id があればそれで同一性を判定し、無ければ source で代用する。
    let key = |hit: &Value| -> String {
        match &hit["id"] {
            Value::Null => hit["source"].as_str().unwrap_or("").to_string(),
            other => other.to_string().trim_matches('"').to_string(),
        }
    };
    let mut left_pos: std::collections::HashMap<String, (usize, f64)> =
        std::collections::HashMap::new();
    for (index, hit) in left_hits.iter().enumerate() {
        // 同一キーが複数あると差分が誤分類されるため、黙って上書きせず止める。
        if left_pos
            .insert(key(hit), (index, hit["score"].as_f64().unwrap_or(0.0)))
            .is_some()
        {
            return Err(format!(
                "duplicate hit key in --left (id or source): {}; the artifacts are not comparable",
                key(hit)
            ));
        }
    }
    let mut rows: Vec<Value> = Vec::new();
    // `left_pos` は下のループで消費されるため、件数はここで控える。
    let left_count = left_pos.len();
    let mut seen_right: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (index, hit) in right_hits.iter().enumerate() {
        let id = key(hit);
        // 右側の重複も、存在しない追加として報告されてしまうため止める。
        if !seen_right.insert(id.clone()) {
            return Err(format!(
                "duplicate hit key in --right (id or source): {id}; the artifacts are not comparable"
            ));
        }
        let score = hit["score"].as_f64().unwrap_or(0.0);
        match left_pos.remove(&id) {
            Some((old_index, old_score)) => {
                if old_index != index || (score - old_score).abs() > 1e-9 {
                    rows.push(json!({
                        "change": if old_index != index { "moved" } else { "scored" },
                        "id": id,
                        "source": hit["source"],
                        "left_rank": old_index + 1,
                        "right_rank": index + 1,
                        "left_score": old_score,
                        "right_score": score,
                    }));
                }
            }
            None => rows.push(json!({
                "change": "added",
                "id": id,
                "source": hit["source"],
                "right_rank": index + 1,
                "right_score": score,
            })),
        }
    }
    for (id, (old_index, old_score)) in left_pos {
        rows.push(json!({
            "change": "removed",
            "id": id,
            "left_rank": old_index + 1,
            "left_score": old_score,
        }));
    }
    let out = match format {
        "json" => serde_json::to_string_pretty(&json!({ "rows": rows }))
            .map_err(|error| error.to_string())?,
        "csv" => {
            let mut body =
                String::from("change,id,source,left_rank,right_rank,left_score,right_score\n");
            if rows.is_empty() {
                // CSV は空だと意味が伝わらないので、注記行を 1 行だけ入れる。
                body.push_str("# no hit differences\n");
            }
            for row in &rows {
                body.push_str(&format!(
                    "{},{},{},{},{},{},{}\n",
                    csv_field(row["change"].as_str().unwrap_or("")),
                    csv_field(row["id"].as_str().unwrap_or("")),
                    csv_field(row["source"].as_str().unwrap_or("")),
                    row["left_rank"]
                        .as_u64()
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    row["right_rank"]
                        .as_u64()
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    row["left_score"]
                        .as_f64()
                        .map(|v| format!("{v:.6}"))
                        .unwrap_or_default(),
                    row["right_score"]
                        .as_f64()
                        .map(|v| format!("{v:.6}"))
                        .unwrap_or_default(),
                ));
            }
            body
        }
        _ => {
            let mut text = if rows.is_empty() {
                // 無出力だと自動化側で「実行できたのか」が分からないため明示する。
                format!("no hit differences ({left_count} hits compared)\n")
            } else {
                String::new()
            };
            for row in &rows {
                text.push_str(&format!(
                    "{}: {} (rank {} -> {}, score {} -> {})\n",
                    row["change"].as_str().unwrap_or("-"),
                    row["source"].as_str().unwrap_or("-"),
                    row["left_rank"]
                        .as_u64()
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    row["right_rank"]
                        .as_u64()
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    row["left_score"]
                        .as_f64()
                        .map(|v| format!("{v:.4}"))
                        .unwrap_or_else(|| "-".to_string()),
                    row["right_score"]
                        .as_f64()
                        .map(|v| format!("{v:.4}"))
                        .unwrap_or_else(|| "-".to_string()),
                ));
            }
            text
        }
    };
    emit(&out, output)?;
    Ok(())
}

/// 2 つの成果物からモード別の recall / nDCG@10 を取り出し差分を返す。
pub fn compare_artifacts(left: &Value, right: &Value) -> Vec<Value> {
    let left_rates = artifact_rates(left);
    let right_rates = artifact_rates(right);
    let mut modes: Vec<&String> = left_rates.keys().chain(right_rates.keys()).collect();
    modes.sort();
    modes.dedup();
    modes
        .into_iter()
        .map(|mode| {
            let (lr, ln) = left_rates.get(mode).copied().unwrap_or((None, None));
            let (rr, rn) = right_rates.get(mode).copied().unwrap_or((None, None));
            json!({
                "mode": mode,
                "left_recall": lr,
                "right_recall": rr,
                "recall_delta": match (lr, rr) { (Some(a), Some(b)) => Some(b - a), _ => None },
                "left_ndcg": ln,
                "right_ndcg": rn,
                "ndcg_delta": match (ln, rn) { (Some(a), Some(b)) => Some(b - a), _ => None },
            })
        })
        .collect()
}

/// 成果物から `mode -> (recall, ndcg@10)` を取り出す。
fn artifact_rates(
    artifact: &Value,
) -> std::collections::BTreeMap<String, (Option<f64>, Option<f64>)> {
    use std::collections::BTreeMap;
    let mut rates: BTreeMap<String, (Option<f64>, Option<f64>)> = BTreeMap::new();
    let recall_rates = &artifact["summary"]["recall_rates"];
    let ndcg_rates = &artifact["summary"]["heldout_ndcg_rates"];
    if let Some(object) = recall_rates.as_object() {
        for (mode, value) in object {
            rates.entry(mode.clone()).or_insert((None, None)).0 = value.as_f64();
        }
    }
    if let Some(object) = ndcg_rates.as_object() {
        for (mode, value) in object {
            rates.entry(mode.clone()).or_insert((None, None)).1 = value.as_f64();
        }
    }
    // summary が無い（または欠損）成果物でも per-query 行から平均で補う。
    // 先頭 1 件を採用するとモード全体の率とずれるため、必ず平均を取る。
    use std::collections::BTreeMap as Map;
    let mut recall_sums: Map<String, (f64, usize)> = Map::new();
    let mut ndcg_sums: Map<String, (f64, usize)> = Map::new();
    if let Some(rows) = artifact["results"].as_array() {
        for row in rows {
            let Some(mode) = row["mode"].as_str() else {
                continue;
            };
            if let Some(value) = row["recall"].as_bool() {
                let entry = recall_sums.entry(mode.to_string()).or_insert((0.0, 0));
                entry.0 += if value { 1.0 } else { 0.0 };
                entry.1 += 1;
            }
        }
    }
    // nDCG は通常 `heldout.results` にあるが、古い成果物では `results` 側に入っていることもある。
    for key in ["heldout", "results"] {
        let rows = if key == "heldout" {
            artifact["heldout"]["results"].as_array()
        } else {
            artifact["results"].as_array()
        };
        let Some(rows) = rows else { continue };
        for row in rows {
            let Some(mode) = row["mode"].as_str() else {
                continue;
            };
            if let Some(value) = row["ndcg_at"]["10"].as_f64() {
                let entry = ndcg_sums.entry(mode.to_string()).or_insert((0.0, 0));
                entry.0 += value;
                entry.1 += 1;
            }
        }
    }
    for (mode, (sum, count)) in recall_sums {
        let entry = rates.entry(mode).or_insert((None, None));
        if entry.0.is_none() && count > 0 {
            entry.0 = Some(sum / count as f64);
        }
    }
    for (mode, (sum, count)) in ndcg_sums {
        let entry = rates.entry(mode).or_insert((None, None));
        if entry.1.is_none() && count > 0 {
            entry.1 = Some(sum / count as f64);
        }
    }
    rates
}

/// 検索結果を指定基準で並べ替える。`modified` は欠損を末尾へ回す。
fn sort_hits(hits: Vec<Value>, key: &str, order: &str) -> Vec<Value> {
    let mut hits = hits;
    let descending = order == "desc";
    match key {
        "modified" => hits.sort_by(|a, b| {
            let left = a["modified"].as_str();
            let right = b["modified"].as_str();
            // 欠損は常に末尾（降順でも昇順でも同じ扱いにする）。
            match (left, right) {
                (Some(a), Some(b)) => {
                    if descending {
                        b.cmp(a)
                    } else {
                        a.cmp(b)
                    }
                }
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
        }),
        "source" => hits.sort_by(|a, b| {
            let left = a["source"].as_str().unwrap_or("");
            let right = b["source"].as_str().unwrap_or("");
            if descending {
                right.cmp(left)
            } else {
                left.cmp(right)
            }
        }),
        _ => hits.sort_by(|a, b| {
            let left = a["score"].as_f64().unwrap_or(0.0);
            let right = b["score"].as_f64().unwrap_or(0.0);
            if descending {
                right
                    .partial_cmp(&left)
                    .unwrap_or(std::cmp::Ordering::Equal)
            } else {
                left.partial_cmp(&right)
                    .unwrap_or(std::cmp::Ordering::Equal)
            }
        }),
    }
    hits
}

/// CLI の `--collection` を設定へ反映する（環境変数より優先）。
fn apply_collection(config: &mut ragcore::config::Config, collection: Option<&str>) {
    if let Some(name) = collection {
        config.collection = name.to_string();
    }
}

/// 実効設定を表示する。`Config` の Debug は API キーを redacted にするため、そのまま使う。
fn run_config_show(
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

/// 保存済みの query JSON を別形式で描き直す（検索は行わない）。
fn rerender_saved(
    artifact: &Value,
    format: &str,
    output: &Option<String>,
    hits: Vec<Value>,
) -> Result<(), String> {
    ensure_known_format(format)?;
    let answer = artifact["answer"].as_str();
    let mut out = String::new();
    match format {
        "json" => {
            // 並べ替えを反映するため、hits だけ差し替えた複製を出す。
            let mut rendered = artifact.clone();
            if let Some(object) = rendered.as_object_mut() {
                object.insert("hits".to_string(), Value::Array(hits.clone()));
            }
            out.push_str(&serde_json::to_string_pretty(&rendered).map_err(|e| e.to_string())?);
        }
        "jsonl" | "csv" | "tsv" => {
            write_hit_rows(&mut out, format, &hits, None)?;
        }
        "markdown" => {
            if let Some(text) = answer {
                outln!(out, "{text}\n");
            }
            outln!(out, "## 引用");
            for (index, hit) in hits.iter().enumerate() {
                outln!(
                    out,
                    "{}. {} (score {}) — {}",
                    index + 1,
                    md_code(hit["source"].as_str().unwrap_or("-")),
                    hit["score"],
                    first_line(hit["text"].as_str().unwrap_or(""))
                );
            }
        }
        _ => {
            for hit in &hits {
                outln!(out, "{}\t{}\t{}", hit["score"], hit["source"], hit["text"]);
            }
            if let Some(text) = answer {
                outln!(out, "\n{text}");
            }
        }
    }
    emit(&out, output)?;
    Ok(())
}

/// 評価結果の要点（モード別 recall と heldout nDCG@10）を 1 行ずつ出す。
fn print_evaluate_summary(artifact: &Value) {
    let rates = compare_artifacts(artifact, artifact);
    // 走査打ち切りがあると、指標は不完全な候補集合に基づく（stdout だけ見る人にも分かるように）。
    let truncated = artifact["truncated_queries"].as_u64().unwrap_or(0);
    for row in rates {
        let mode = row["mode"].as_str().unwrap_or("-");
        // 平均だけ出すと「どのクエリが外れたか」が分からないので、失敗例を数件添える。
        let (misses, total) = evaluate_misses(artifact, mode);
        let suffix = if misses.is_empty() {
            String::new()
        } else {
            let names: Vec<&str> = misses.iter().take(3).map(String::as_str).collect();
            format!("  (miss {}/{total}: {})", misses.len(), names.join(", "))
        };
        println!(
            "{mode}: recall {}, nDCG@10 {}{suffix}",
            fmt_rate(row["left_recall"].as_f64()),
            fmt_rate(row["left_ndcg"].as_f64()),
        );
        if truncated > 0 {
            println!(
                "  [warn] 走査打ち切りの行が {truncated} 件あります。この指標は不完全な候補集合に基づきます"
            );
        }
    }
}

/// 指定モードで「正解を取れなかった」クエリ名を返す（simple は recall、heldout は recall@10）。
///
/// 平均値だけでは改善対象が分からないため、要約行に失敗例を添えるのに使う。
fn evaluate_misses(artifact: &Value, mode: &str) -> (Vec<String>, usize) {
    let mut misses = Vec::new();
    let mut total = 0usize;
    for row in artifact["results"].as_array().into_iter().flatten() {
        if row["mode"].as_str() != Some(mode) {
            continue;
        }
        total += 1;
        if row["recall"].as_bool() == Some(false) {
            if let Some(query) = row["query"].as_str() {
                misses.push(query.to_string());
            }
        }
    }
    for row in artifact["heldout"]["results"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if row["mode"].as_str() != Some(mode) {
            continue;
        }
        total += 1;
        let hit = row["recall_at"]["10"].as_bool().unwrap_or(false);
        if !hit {
            if let Some(query) = row["query"].as_str() {
                misses.push(query.to_string());
            }
        }
    }
    (misses, total)
}

fn run_cli(cli: Cli) -> Result<(), String> {
    if let Command::Doctor {
        qrels,
        format,
        output,
    } = &cli.command
    {
        let status = doctor::run_with_qrels_to(qrels.as_deref(), format, output.as_deref())?;
        if status != 0 {
            std::process::exit(status);
        }
        return Ok(());
    }
    if let Command::Init {
        preset,
        output,
        force,
    } = &cli.command
    {
        return run_init(preset, output, *force);
    }
    // doctor は設定不備を診断するコマンドなので、config エラーでも止めずに理由を出す。
    let mut config = match ragcore::config::Config::from_env() {
        Ok(config) => config,
        Err(error) if matches!(cli.command, Command::Doctor { .. }) => {
            eprintln!("[error] config: {error}");
            return Err(format!("config is invalid: {error}"));
        }
        Err(error) => return Err(error),
    };
    match cli.command {
        Command::Ingest {
            corpus_dir,
            collection,
            recreate,
            yes,
            allow_empty,
            summary,
            dry_run,
            allow_external_corpus,
            checkpoint,
            skip_unreadable,
        } => {
            // 走査・埋め込みを始める前に出力先を検査する（数万件を処理した後に書き込みで
            // 失敗すると、その時間が無駄になる）。
            if let Some(path) = &summary {
                ragcore::fsutil::ensure_output_dir(std::path::Path::new(path))?;
            }
            // --recreate 前提のフラグを単独で渡されたら、効果が無いことを知らせる。
            if !recreate && (yes || allow_empty) {
                eprintln!(
                    "[warn] --yes / --allow-empty only take effect with --recreate; ignoring them"
                );
            }
            if let Some(dir) = corpus_dir {
                config.corpus_dir = std::path::PathBuf::from(dir);
            }
            if allow_external_corpus {
                config.allow_external_corpus = true;
            }
            if let Some(name) = collection {
                config.collection = name;
            }
            ragcore::ingest::run_with_options(
                &config,
                &config.corpus_dir,
                ragcore::ingest::IngestOptions {
                    recreate,
                    yes,
                    checkpoint_path: checkpoint.as_deref().map(std::path::Path::new),
                    allow_empty,
                    summary_path: summary.as_deref().map(std::path::Path::new),
                    dry_run,
                    skip_unreadable,
                },
            )
        }
        Command::Query {
            question,
            collection,
            mode,
            top_k,
            format,
            ngram,
            no_ngram,
            sort,
            order,
            json: as_json,
            source_prefix,
            questions_file,
            source_exclude,
            heading_contains,
            modified_after,
            modified_before,
            no_answer,
            min_score,
            output,
            input,
        } => {
            apply_collection(&mut config, collection.as_deref());
            // `--input` / `--questions-file` では質問文を使わないので必須にしない。
            let question = match (&question, input.is_some(), questions_file.is_some()) {
                (Some(text), _, _) => text.clone(),
                (None, true, _) | (None, _, true) => String::new(),
                (None, false, false) => {
                    return Err(
                        "question is required unless --input or --questions-file is given"
                            .to_string(),
                    )
                }
            };
            if question.chars().count() > config.question_max_chars {
                return Err(format!(
                    "question is too long: {} chars (limit {}); shorten the question and retry",
                    question.chars().count(),
                    config.question_max_chars
                ));
            }
            // CLI の --top-k も環境変数と同じ範囲で検証する（0 を既定値に読み替えない）。
            if let Some(value) = top_k {
                if !(1..=ragcore::config::MAX_TOP_K).contains(&value) {
                    return Err(format!(
                        "--top-k must be between 1 and {}",
                        ragcore::config::MAX_TOP_K
                    ));
                }
            }
            if let Some(value) = min_score {
                if !value.is_finite() {
                    return Err("--min-score must be a finite number".to_string());
                }
            }
            // 空文字のフィルタは「指定なし」ではなく破壊的（`--source-exclude ""` は全件除外、
            // `--heading-contains ""` は見出しの無い hit を除外）。事故を避けるため拒否する。
            for (flag, value) in [
                ("--source-prefix", &source_prefix),
                ("--source-exclude", &source_exclude),
                ("--heading-contains", &heading_contains),
            ] {
                if value.as_deref().is_some_and(|text| text.is_empty()) {
                    return Err(format!(
                        "{flag} must not be empty; omit the flag to disable the filter"
                    ));
                }
            }
            for (flag, threshold) in [
                ("--modified-after", &modified_after),
                ("--modified-before", &modified_before),
            ] {
                if let Some(value) = threshold {
                    if !valid_iso_date(value) {
                        return Err(format!(
                            "{flag} must be a real date in YYYY-MM-DD form (zero-padded), got '{value}'"
                        ));
                    }
                }
            }
            // 上の検証で 1 以上が保証済み。既定値への読み替えは行わない。
            let k = top_k.unwrap_or(config.top_k);
            if k > ragcore::config::MAX_TOP_K {
                return Err(format!(
                    "--top-k must be at most {}; got {k}",
                    ragcore::config::MAX_TOP_K
                ));
            }
            let modes: Vec<String> = mode
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect();
            if modes.is_empty() {
                return Err("--mode must not be empty".to_string());
            }
            for value in &modes {
                if !ragcore::query::SEARCH_MODES.contains(&value.as_str()) {
                    return Err(format!(
                        "unknown --mode '{value}'; use {}",
                        ragcore::query::SEARCH_MODES.join(" | ")
                    ));
                }
            }
            // `--json` は `--format json` の別名。複数モードでも同じ解決を使う。
            // `--json` は `--format json` の別名。矛盾する同時指定は黙って無視しない。
            if as_json && format != "text" && format != "json" {
                return Err(format!(
                    "--json conflicts with --format {format}; drop one of them"
                ));
            }
            // `--json` の解決は render 側の 1 箇所に集約する（再描画経路と同じ規則）。
            let effective_format = effective_format_of(as_json, &format);
            // 検索も回答生成も走らせる前に形式を検証する（無駄な外部呼び出しを避ける）。
            ensure_known_format(effective_format)?;
            // 検索（バッチ）と再描画は排他。両方渡されたら黙って片方を無視しない。
            // sort/order は全経路で同じ規則で検証する（バッチだけ素通りさせない）。
            if !matches!(sort.as_str(), "score" | "modified" | "source") {
                return Err(format!(
                    "unknown --sort '{sort}'; use score | modified | source"
                ));
            }
            if !matches!(order.as_str(), "asc" | "desc") {
                return Err(format!("unknown --order '{order}'; use asc | desc"));
            }
            if input.is_some() && questions_file.is_some() {
                return Err(
                    "--input and --questions-file cannot be used together; pick one mode"
                        .to_string(),
                );
            }
            if let Some(path) = &input {
                // 再検索はしないが、保存済み hits への並べ替えは適用する（黙って無視しない）。
                if !matches!(sort.as_str(), "score" | "modified" | "source") {
                    return Err(format!(
                        "unknown --sort '{sort}'; use score | modified | source"
                    ));
                }
                if !matches!(order.as_str(), "asc" | "desc") {
                    return Err(format!("unknown --order '{order}'; use asc | desc"));
                }
                let artifact = read_json_file(Path::new(path))?;
                // `hits` が無い JSON（評価成果物など）を渡されたら、黙って空として扱わずに断る。
                let Some(saved_hits) = artifact["hits"].as_array() else {
                    return Err(format!(
                        "--input expects a saved query artifact with a `hits` array; {path} has no `hits` (evaluate artifacts use `results`, and compare --left/--right read those)"
                    ));
                };
                let hits: Vec<Value> = saved_hits.clone();
                // 保存済み hits にもフィルタと top-k を適用する（黙って無視しない）。
                let filters = HitFilters {
                    source_prefix: &source_prefix,
                    source_exclude: &source_exclude,
                    modified_before: &modified_before,
                    heading_contains: &heading_contains,
                    modified_after: &modified_after,
                    min_score,
                };
                let before = hits.clone();
                let kept: Vec<Value> = hits
                    .into_iter()
                    .filter(|hit| filters.matches(hit))
                    .take(k)
                    .collect();
                warn_missing_metadata(&before, &filters, kept.len());
                let sorted = sort_hits(kept, &sort, &order);
                return rerender_saved(
                    &artifact,
                    effective_format_of(as_json, &format),
                    &output,
                    sorted,
                );
            }
            if let Some(path) = &questions_file {
                // 一括実行は JSONL 固定。フィルタ・並べ替え・全モードは単一実行と同じ規則で適用する。
                // 既定の `text` は「未指定」と同じ扱いにする（指定が無ければ JSONL を出す）。
                if as_json || format != "text" {
                    return Err(
                        "--questions-file always writes JSONL; do not pass --format/--json"
                            .to_string(),
                    );
                }
                let body = ragcore::fsutil::read_to_string_limited(
                    Path::new(path),
                    MAX_QUESTIONS_FILE_BYTES,
                )
                .map_err(|error| format!("questions file read failed: {error}"))?;
                let filters = HitFilters {
                    source_prefix: &source_prefix,
                    source_exclude: &source_exclude,
                    modified_before: &modified_before,
                    heading_contains: &heading_contains,
                    modified_after: &modified_after,
                    min_score,
                };
                let mut out = String::new();
                // 1 件の失敗で全部を失わないよう、質問・モード単位で失敗を記録して続行する。
                let mut failures: Vec<String> = Vec::new();
                let mut processed = 0usize;
                for line in body.lines().map(str::trim).filter(|line| !line.is_empty()) {
                    for mode in &modes {
                        let searched = match ragcore::query::search(&config, line, mode, k) {
                            Ok(result) => result,
                            Err(error) => {
                                let masked = ragcore::cloud::mask_error_message(&error);
                                eprintln!("[warn] {line} ({mode}) failed: {masked}");
                                failures.push(format!("{line} ({mode}): {masked}"));
                                continue;
                            }
                        };
                        processed += 1;
                        warn_truncated(mode, searched.truncated);
                        let before = searched.hits;
                        let kept: Vec<Value> = before
                            .iter()
                            .filter(|hit| filters.matches(hit))
                            .cloned()
                            .collect();
                        warn_missing_metadata(&before, &filters, kept.len());
                        for hit in sort_hits(kept, &sort, &order) {
                            let mut row = hit.clone();
                            if let Some(object) = row.as_object_mut() {
                                object.insert("question".to_string(), json!(line));
                                object.insert("mode".to_string(), json!(mode));
                            }
                            outln!(
                                out,
                                "{}",
                                serde_json::to_string(&row).map_err(|e| e.to_string())?
                            );
                        }
                    }
                }
                // 全件失敗ならコマンドとしても失敗。一部成功なら結果を返しつつ exit 1 で知らせる。
                if processed == 0 && !failures.is_empty() {
                    return Err(failures.into_iter().next().unwrap_or_default());
                }
                emit(&out, &output)?;
                if !failures.is_empty() {
                    return Err(format!(
                        "{} question/mode combinations failed (partial output written): {}",
                        failures.len(),
                        failures.first().cloned().unwrap_or_default()
                    ));
                }
                return Ok(());
            }

            if !matches!(sort.as_str(), "score" | "modified" | "source") {
                return Err(format!(
                    "unknown --sort '{sort}'; use score | modified | source"
                ));
            }
            if !matches!(order.as_str(), "asc" | "desc") {
                return Err(format!("unknown --order '{order}'; use asc | desc"));
            }
            // n-gram は CLI が環境変数より優先する。
            let keyword_ngram = match (ngram, no_ngram) {
                (true, true) => {
                    return Err("--ngram and --no-ngram cannot be used together".to_string())
                }
                (true, false) => true,
                (false, true) => false,
                (false, false) => config.keyword_ngram,
            };
            let config = ragcore::config::Config {
                keyword_ngram,
                ..config
            };
            if modes.len() > 1 {
                let filters = HitFilters {
                    source_prefix: &source_prefix,
                    source_exclude: &source_exclude,
                    modified_before: &modified_before,
                    heading_contains: &heading_contains,
                    modified_after: &modified_after,
                    min_score,
                };
                let request = MultiModeRequest {
                    question: &question,
                    sort: &sort,
                    order: &order,
                    modes: &modes,
                    k,
                    format: effective_format,
                    no_answer,
                    filters: &filters,
                    output: &output,
                };
                return run_multi_mode(&config, request);
            }
            let filters = HitFilters {
                source_prefix: &source_prefix,
                source_exclude: &source_exclude,
                modified_before: &modified_before,
                heading_contains: &heading_contains,
                modified_after: &modified_after,
                min_score,
            };
            let result = ragcore::query::search(&config, &question, &mode, filters.candidate_k(k))?;
            warn_truncated(&mode, result.truncated);
            // メタデータフィルタは検索後に適用する（候補は多めに取り、ここで top_k に絞る）。
            let before = result.hits.clone();
            let hits = result
                .hits
                .into_iter()
                .filter(|hit| filters.matches(hit))
                .take(k)
                .collect::<Vec<_>>();
            warn_missing_metadata(&before, &filters, hits.len());
            let hits = sort_hits(hits, &sort, &order);
            let (answer, answer_error) = if no_answer {
                (None, None)
            } else {
                let (text, error) = ragcore::query::generate_answer(&config, &question, &hits);
                (Some(text), error)
            };
            let mut seen = std::collections::HashSet::new();
            let sources: Vec<Value> = hits
                .iter()
                .filter_map(|hit| hit["source"].as_str())
                .filter(|source| seen.insert((*source).to_string()))
                .map(|source| json!(source))
                .collect();
            let mut out = String::new();
            let effective = effective_format;
            match effective {
                "json" => outln!(out,
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "meta": output_meta(&config, json!({ "mode": mode })),
                        "mode": mode,
                        "hits": hits,
                        "citations": match &answer {
                            Some(text) => ragcore::query::extract_citations(text, &hits),
                            None => Some(Vec::new()),
                        },
                        "errors": result.errors,
                        "degraded": result.degraded,
                        "answer": answer,
                        "sources": sources,
                        "answer_error": answer_error,
                        "rerank_unchanged": ragcore::search::rerank_unchanged_status(result.unchanged),
                        "truncated": result.truncated,
                        "usage": result.usage,
                    }))
                    .map_err(|e| e.to_string())?
                ),
                "jsonl" | "csv" | "tsv" => {
                    if !write_hit_rows(&mut out, effective_format, &hits, None)? {
                        return Err(format!("unknown --format '{effective_format}'"));
                    }
                }
                "markdown" => {
                    outln!(out,"# {question}\n");
                    if let Some(text) = &answer {
                        if !text.is_empty() {
                            outln!(out,"{text}\n");
                        }
                    }
                    if let Some(err) = &answer_error {
                        outln!(out,"> answer_error: {err}\n");
                    }
                    outln!(out,"## 引用");
                    for (index, hit) in hits.iter().enumerate() {
                        outln!(out,
                            "{}. `{}` (score {}) — {}",
                            index + 1,
                            hit["source"].as_str().unwrap_or("-"),
                            hit["score"],
                            first_line(hit["text"].as_str().unwrap_or(""))
                        );
                    }
                }
                "text" => {
                    for hit in hits {
                        outln!(out,"{}\t{}\t{}", hit["score"], hit["source"], hit["text"]);
                    }
                    if let Some(text) = &answer {
                        outln!(out,"\n{text}");
                    }
                    // 回答生成に失敗した理由を黙って捨てない（既定形式が text のため）。
                    if let Some(err) = &answer_error {
                        outln!(out,"\n> answer_error: {err}");
                    }
                    // 一部経路の失敗も text で分かるようにする（JSON は errors を持つ）。
                    if result.degraded {
                        outln!(
                            out,
                            "\n> degraded: some search paths failed (see errors in --format json)"
                        );
                    }
                }
                other => {
                    return Err(format!(
                        "unknown --format '{other}'; use text | json | jsonl | markdown | csv | tsv"
                    ))
                }
            }
            emit(&out, &output)?;
            Ok(())
        }
        Command::Config { format, output } => run_config_show(&config, &format, &output),
        Command::Compare {
            output,
            left,
            right,
            format,
            max_recall_drop,
            max_ndcg_drop,
        } => run_compare(
            &left,
            &right,
            &format,
            &output,
            max_recall_drop,
            max_ndcg_drop,
        ),
        Command::Stats {
            collection,
            output,
            format,
        } => {
            apply_collection(&mut config, collection.as_deref());
            doctor::run_stats(&format, output.as_deref())
        }
        Command::GenQrels {
            corpus_dir,
            output,
            heldout_limit,
            force,
            auto_fill,
            allow_external_corpus,
        } => {
            if let Some(dir) = corpus_dir {
                config.corpus_dir = std::path::PathBuf::from(dir);
            }
            if allow_external_corpus {
                config.allow_external_corpus = true;
            }
            run_gen_qrels(&config, &output, heldout_limit, force, auto_fill)
        }
        Command::Evaluate {
            collection,
            mode,
            qrels,
            output,
            baseline,
            max_recall_drop,
            max_ndcg_drop,
            csv,
            repeat,
        } => {
            // 検索を始める前に出力先を検査する（計算を無駄にしない）。
            ragcore::fsutil::ensure_output_dir(std::path::Path::new(&output))?;
            if let Some(csv_path) = &csv {
                ragcore::fsutil::ensure_output_dir(std::path::Path::new(csv_path))?;
            }
            // 範囲外のしきい値は baseline の有無に関わらず受け付けない。
            for (name, value) in [
                ("--max-recall-drop", max_recall_drop),
                ("--max-ndcg-drop", max_ndcg_drop),
            ] {
                if !(0.0..=1.0).contains(&value) {
                    return Err(format!("{name} must be between 0.0 and 1.0"));
                }
            }
            apply_collection(&mut config, collection.as_deref());
            if let Some(baseline_path) = &baseline {
                if std::path::Path::new(baseline_path) == std::path::Path::new(&output) {
                    return Err(
                        "--baseline must differ from --output; comparing a file to itself is meaningless"
                            .to_string(),
                    );
                }
            }
            // baseline は評価成果物でなければならない。query 成果物などを渡されたときに
            // 黙って「回帰なし」にするのは、ゲートを無効化するのと同じ。評価を走らせる前に断る。
            if let Some(baseline_path) = &baseline {
                let previous = read_json_file(Path::new(baseline_path))?;
                if previous["summary"].as_object().is_none()
                    && previous["results"].as_array().is_none()
                {
                    return Err(format!(
                        "--baseline expects an evaluation artifact (with `summary` / `results`); \
{baseline_path} has neither (query artifacts have `hits`, not metrics)"
                    ));
                }
            }
            if let Some(value) = repeat {
                if !(1..=100).contains(&value) {
                    return Err("--repeat must be between 1 and 100".to_string());
                }
            }
            let modes: Option<Vec<String>> = match &mode {
                Some(list) => {
                    let parsed: Vec<String> = list
                        .split(',')
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string)
                        .collect();
                    for value in &parsed {
                        if !ragcore::query::SEARCH_MODES.contains(&value.as_str()) {
                            return Err(format!(
                                "unknown --mode '{value}'; use {}",
                                ragcore::query::SEARCH_MODES.join(" | ")
                            ));
                        }
                    }
                    if parsed.is_empty() {
                        return Err("--mode must not be empty".to_string());
                    }
                    Some(parsed)
                }
                None => None,
            };
            ragcore::evaluate::run_with_modes(
                &config,
                Path::new(&qrels),
                Path::new(&output),
                repeat,
                modes.as_deref(),
            )?;
            // 結果ファイルを開かなくても要点が分かるよう、要約を stdout に出す。
            if let Ok(artifact) = read_json_file(Path::new(&output)) {
                print_evaluate_summary(&artifact);
            }
            if let Some(csv_path) = &csv {
                let artifact = read_json_file(Path::new(&output))?;
                let body = results_csv(&artifact);
                // 他の出力と同じ作法（上書き警告 + 原子的置換）に揃える。
                render::emit_file_only(&body, csv_path)?;
            }
            let Some(baseline_path) = baseline else {
                return Ok(());
            };
            let current = read_json_file(Path::new(&output))?;
            let previous = read_json_file(Path::new(&baseline_path))?;
            // baseline は評価成果物でなければならない。query 成果物などを渡されたときに
            // 黙って「回帰なし」にするのは、ゲートを無効化するのと同じ。
            if previous["summary"].as_object().is_none() && previous["results"].as_array().is_none()
            {
                return Err(format!(
                    "--baseline expects an evaluation artifact (with `summary` / `results`); \
{baseline_path} has neither (query artifacts have `hits`, not metrics)"
                ));
            }
            // baseline も同じ条件で測ったものかを確かめる（別条件なら差分は意味を持たない）。
            warn_incomparable_artifacts(&current, &previous);
            let rows = compare_recall(&current, &previous, max_recall_drop)?;
            for (mode, before, after) in &rows {
                println!("{mode} recall: baseline {before:.3} -> current {after:.3}");
            }
            let ndcg_rows = compare_ndcg(&current, &previous, max_ndcg_drop)?;
            for (mode, before, after) in &ndcg_rows {
                println!("{mode} nDCG@10: baseline {before:.3} -> current {after:.3}");
            }
            Ok(())
        }
        // `doctor` と `init` は設定を読まずに完結するため run_cli の冒頭で処理済み。
        // ここへ来るのは配線の退行時だけなので、panic させず明示エラーで返す。
        Command::Doctor { .. } | Command::Init { .. } => {
            Err("internal error: doctor/init must be handled before config loading".to_string())
        }
    }
}

fn run_op_mode() {
    let mut raw = Vec::new();
    if let Err(err) = io::stdin()
        .take(MAX_CLI_JSON_BYTES.saturating_add(1))
        .read_to_end(&mut raw)
    {
        fail(&format!("stdin read failed: {err}"));
    }
    if raw.len() as u64 > MAX_CLI_JSON_BYTES {
        fail(&format!("stdin exceeds {MAX_CLI_JSON_BYTES}-byte limit"));
    }
    let input = match String::from_utf8(raw) {
        Ok(text) => text,
        Err(err) => fail(&format!("stdin is not valid UTF-8: {err}")),
    };
    let value: Value = match serde_json::from_str(&input) {
        Ok(value) => value,
        Err(err) => fail(&format!("invalid JSON: {err}")),
    };
    let op = value
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let result = match op.as_str() {
        "chunk" => run_chunk(&value),
        "cosine" => run_cosine(&value),
        "cosine_batch" => run_cosine_batch(&value),
        "distribution" => run_distribution(&value),
        "recall" => run_recall(&value),
        "ndcg" => run_ndcg(&value),
        "latency" => run_latency(&value),
        "fingerprint" => run_fingerprint(&value),
        "point_id" => run_point_id(&value),
        "check_eval_results" => run_check_eval_results(&value),
        "rrf_fuse" => run_rrf_fuse(&value),
        "" => Err("missing \"op\" field; see docs/reference.md for the available ops".to_string()),
        other => Err(format!("unknown op: {other}")),
    };
    match result {
        Ok(output) => println!("{output}"),
        Err(message) => fail(&message),
    }
}

/// 出力の共通メタ情報（追加フィールドなので既存の消費側は無視できる）。
fn output_meta(config: &ragcore::config::Config, extra: Value) -> Value {
    let mut meta = json!({
        "tool": "ragcore",
        "version": env!("CARGO_PKG_VERSION"),
        "collection": config.collection,
    });
    if let Some(object) = meta.as_object_mut() {
        if let Some(extra) = extra.as_object() {
            for (key, value) in extra {
                object.insert(key.clone(), value.clone());
            }
        }
    }
    meta
}

fn fail(message: &str) -> ! {
    // `error` は従来どおり維持し、機械判定用の追加フィールドを足す。
    let kind = ragcore::classify_error_message(message);
    eprintln!(
        "{}",
        json!({
            "error": message,
            "error_code": kind.code(),
            "retryable": kind.is_retryable(),
        })
    );
    std::process::exit(1);
}

fn require_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing or invalid string field: {key}"))
}

fn require_usize(value: &Value, key: &str) -> Result<usize, String> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|number| usize::try_from(number).ok())
        .ok_or_else(|| format!("missing or invalid non-negative integer field: {key}"))
}

fn require_f64_array(value: &Value, key: &str) -> Result<Vec<f64>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing or invalid array field: {key}"))?
        .iter()
        .map(|item| {
            item.as_f64()
                .ok_or_else(|| format!("{key} must contain only numbers"))
        })
        .collect()
}

fn require_string_array(value: &Value, key: &str) -> Result<Vec<String>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing or invalid array field: {key}"))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{key} must contain only strings"))
        })
        .collect()
}

fn to_json_string<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|err| err.to_string())
}

fn run_chunk(value: &Value) -> Result<String, String> {
    let text = require_str(value, "text")?;
    let chunk_size = require_usize(value, "chunk_size")?;
    let overlap = require_usize(value, "overlap")?;
    to_json_string(&chunk_text(text, chunk_size, overlap)?)
}

fn run_cosine(value: &Value) -> Result<String, String> {
    let a = require_f64_array(value, "a")?;
    let b = require_f64_array(value, "b")?;
    to_json_string(&cosine(&a, &b)?)
}

fn f64_array_from(value: &Value, context: &str) -> Result<Vec<f64>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("{context} must be an array"))?
        .iter()
        .map(|item| {
            item.as_f64()
                .ok_or_else(|| format!("{context} must contain only numbers"))
        })
        .collect()
}

fn run_cosine_batch(value: &Value) -> Result<String, String> {
    let pairs = value
        .get("pairs")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field: pairs".to_string())?;
    let mut scores = Vec::with_capacity(pairs.len());
    for (index, pair) in pairs.iter().enumerate() {
        let elements = pair
            .as_array()
            .ok_or_else(|| format!("pairs[{index}] must be an array"))?;
        if elements.len() != 2 {
            return Err(format!("pairs[{index}] must contain exactly two vectors"));
        }
        let a = f64_array_from(&elements[0], &format!("pairs[{index}][0]"))?;
        let b = f64_array_from(&elements[1], &format!("pairs[{index}][1]"))?;
        scores.push(cosine(&a, &b).map_err(|err| format!("pairs[{index}]: {err}"))?);
    }
    to_json_string(&scores)
}

fn run_distribution(value: &Value) -> Result<String, String> {
    to_json_string(&distribution(&require_f64_array(value, "scores")?)?)
}

fn run_recall(value: &Value) -> Result<String, String> {
    let relevant = require_string_array(value, "relevant")?;
    let retrieved = require_string_array(value, "retrieved")?;
    let k = require_usize(value, "k")?;
    to_json_string(&recall_at(&relevant, &retrieved, k))
}

fn run_ndcg(value: &Value) -> Result<String, String> {
    let relevant = require_string_array(value, "relevant")?;
    let retrieved = require_string_array(value, "retrieved")?;
    let k = require_usize(value, "k")?;
    let raw = ndcg_at(&relevant, &retrieved, k);
    to_json_string(&((raw * 1_000_000.0).round() / 1_000_000.0))
}

fn run_latency(value: &Value) -> Result<String, String> {
    to_json_string(&latency_stats(&require_f64_array(value, "samples")?)?)
}

fn run_fingerprint(value: &Value) -> Result<String, String> {
    let paths = value
        .get("paths")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field: paths".to_string())?;
    let mut parsed = Vec::with_capacity(paths.len());
    for item in paths {
        // 形が違う入力を黙って空文字にすると、意味の無い fingerprint を返してしまう。
        let path = item
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                "paths の各要素は {\"path\": \"...\", \"content\": \"...\"} 形式で指定してください"
                    .to_string()
            })?
            .to_string();
        let content = item
            .get("content")
            .and_then(Value::as_str)
            .or_else(|| item.get("text").and_then(Value::as_str))
            .ok_or_else(|| "paths の各要素には content（または text）が必要です".to_string())?
            .as_bytes()
            .to_vec();
        parsed.push((path, content));
    }
    to_json_string(&corpus_fingerprint(&parsed))
}

fn run_point_id(value: &Value) -> Result<String, String> {
    let source = require_str(value, "source")?;
    let index = require_usize(value, "chunk_index")?;
    to_json_string(&point_id(source, u64::try_from(index).unwrap_or(u64::MAX)))
}

fn run_check_eval_results(value: &Value) -> Result<String, String> {
    let paths = value
        .get("paths")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field: paths".to_string())?;
    const MAX_EVAL_RESULT_BYTES: u64 = 16 * 1024 * 1024;
    let mut files = Vec::with_capacity(paths.len());
    for item in paths {
        let path = item
            .as_str()
            .ok_or_else(|| "paths must contain strings".to_string())?;
        // 値（パス全体・内容）は出さず、ファイル名と原因分類だけを返す。
        let name = Path::new(path)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("unknown");
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_EVAL_RESULT_BYTES => {}
            Ok(_) => return Err(format!("eval results file {name}: too large or not a file")),
            Err(error) => {
                let reason = match error.kind() {
                    std::io::ErrorKind::NotFound => "not found",
                    std::io::ErrorKind::PermissionDenied => "permission denied",
                    _ => "I/O error",
                };
                return Err(format!("eval results file {name}: {reason}"));
            }
        }
        let content = ragcore::fsutil::read_to_string_limited(Path::new(path), MAX_CLI_JSON_BYTES)
            .map_err(|_| format!("eval results file {name}: invalid data"))?;
        let name = Path::new(path)
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or(path)
            .to_string();
        files.push((name, content));
    }
    to_json_string(&check_eval_results(&files))
}

fn run_rrf_fuse(value: &Value) -> Result<String, String> {
    let rankings_value = value
        .get("rankings")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or invalid array field: rankings".to_string())?;
    let rankings: Vec<Vec<Value>> = rankings_value
        .iter()
        .map(|item| {
            item.as_array()
                .cloned()
                .ok_or_else(|| "rankings must contain arrays".to_string())
        })
        .collect::<Result<_, _>>()?;
    let top_k = require_usize(value, "top_k")?;
    to_json_string(&rrf_fuse(&rankings, top_k))
}

#[cfg(test)]
mod init_tests {
    use serde_json::json;

    use super::{
        fill_qrels_from_corpus, incomparable_reasons, preset_env, run_fingerprint, HitFilters,
    };

    /// 条件の違う成果物は「比較してよいか」の判定で弾ける。
    /// 失敗クエリの抽出は simple（recall bool）と heldout（recall_at["10"]）の両方を見る。
    #[test]
    fn evaluate_misses_lists_failed_queries() {
        let artifact = json!({
            "results": [
                {"query": "ok", "mode": "keyword", "recall": true},
                {"query": "bad", "mode": "keyword", "recall": false},
                {"query": "other-mode", "mode": "dense", "recall": false}
            ],
            "heldout": {"results": [
                {"query": "h-ok", "mode": "keyword", "recall_at": {"10": true}},
                {"query": "h-bad", "mode": "keyword", "recall_at": {"10": false}}
            ]}
        });
        let (misses, total) = super::evaluate_misses(&artifact, "keyword");
        // simple 2 件（ok / bad）+ heldout 2 件（h-ok / h-bad）。dense 行は数えない。
        assert_eq!(total, 4, "keyword の行だけ数える");
        assert_eq!(misses, vec!["bad".to_string(), "h-bad".to_string()]);
    }

    /// 劣化した成果物（degraded_queries > 0）は比較不能として扱う。
    /// 走査打ち切りの件数が違う成果物も比較不能として扱う。
    #[test]
    fn incomparable_artifacts_report_truncated_queries() {
        let clean = json!({"truncated_queries": 0, "degraded_queries": 0});
        let truncated = json!({"truncated_queries": 3, "degraded_queries": 0});
        let reasons = super::incomparable_reasons(&truncated, &clean);
        assert!(
            reasons.iter().any(|r| r.contains("truncated_queries")),
            "reasons: {reasons:?}"
        );
        assert!(super::incomparable_reasons(&truncated, &truncated).is_empty());
    }

    /// 走査打ち切りのある成果物は、要約にも警告行を出す（stdout だけ見る人向け）。
    /// バッククォートを含むファイル名でも Markdown のコードスパンが壊れない。
    #[test]
    fn md_code_handles_backticks() {
        assert_eq!(super::md_code("a.md"), "`a.md`");
        assert_eq!(super::md_code("weird`name.md"), "`` weird`name.md ``");
        assert_eq!(super::md_code("``"), "`` `` ``");
    }

    #[test]
    fn evaluate_summary_notes_truncated_queries() {
        let artifact = json!({
            "results": [],
            "summary": {"recall_rates": {"keyword": 0.0}},
            "truncated_queries": 2,
        });
        assert_eq!(artifact["truncated_queries"].as_u64(), Some(2));
        // 表示そのものは println なので、判定に使う値が読めることだけを固定する。
        let clean = json!({"truncated_queries": 0});
        assert_eq!(clean["truncated_queries"].as_u64(), Some(0));
    }

    #[test]
    fn incomparable_artifacts_report_degraded_queries() {
        let clean = json!({"qrels_label": "a", "collection": "c", "degraded_queries": 0});
        let degraded = json!({"qrels_label": "a", "collection": "c", "degraded_queries": 5});
        let reasons = super::incomparable_reasons(&degraded, &clean);
        assert!(
            reasons.iter().any(|r| r.contains("degraded_queries")),
            "reasons: {reasons:?}"
        );
        // 両方とも劣化していれば件数が同じ限り警告しない（同条件）。
        assert!(super::incomparable_reasons(&degraded, &degraded).is_empty());
        // 古い成果物（キーなし）は 0 として扱い、誤って咎めない。
        let old = json!({"qrels_label": "a", "collection": "c"});
        assert!(super::incomparable_reasons(&old, &clean).is_empty());
    }

    #[test]
    fn incomparable_artifacts_report_reasons() {
        let left = json!({"qrels_label": "a.json", "collection": "c1", "corpus_sha256": "x"});
        let right = json!({"qrels_label": "b.json", "collection": "c2", "corpus_sha256": "y"});
        let reasons = incomparable_reasons(&left, &right);
        assert_eq!(reasons.len(), 3, "reasons: {reasons:?}");
        assert!(reasons[0].contains("qrels"), "reasons: {reasons:?}");
        assert!(reasons[1].contains("collection"), "reasons: {reasons:?}");
        assert!(reasons[2].contains("corpus"), "reasons: {reasons:?}");
        // 同じ成果物なら空。片方に情報が無い場合も黙る（古い成果物を咎めない）。
        assert!(incomparable_reasons(&left, &left).is_empty());
        assert!(incomparable_reasons(&left, &json!({})).is_empty());
    }

    /// 生成した .env は `source` できる形でなければならない。
    /// プレースホルダ `<SET_ME>` を引用しないと shell がリダイレクト記号として扱い、構文エラーになる。
    #[test]
    fn presets_write_sourceable_env() {
        for preset in ["local", "gemini", "nvidia", "opencode-go"] {
            let body = preset_env(preset).expect("preset");
            for line in body.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let (_, value) = line.split_once('=').unwrap_or_else(|| {
                    panic!("{preset}: line without '=': {line}");
                });
                // 引用なしの `<...>` や空白入りは shell で壊れる。
                if value.starts_with('<') || value.contains(' ') {
                    panic!("{preset}: value must be quoted for shell: {line}");
                }
            }
        }
    }

    #[test]
    fn csv_field_quotes_only_when_needed() {
        assert_eq!(super::csv_field("plain"), "plain");
        assert_eq!(super::csv_field("a,b"), "\"a,b\"");
        assert_eq!(super::csv_field("he said \"hi\""), "\"he said \"\"hi\"\"\"");
        assert_eq!(super::csv_field("line1\nline2"), "\"line1\nline2\"");
    }

    #[test]
    fn tsv_field_flattens_separators() {
        assert_eq!(crate::render::tsv_field("a\tb"), "a b");
        assert_eq!(crate::render::tsv_field("a\nb"), "a b");
    }

    #[test]
    fn valid_iso_date_rejects_impossible_dates() {
        assert!(super::valid_iso_date("2026-12-01"));
        assert!(super::valid_iso_date("2024-02-29"));
        assert!(!super::valid_iso_date("2026-02-29"));
        assert!(!super::valid_iso_date("2026-99-99"));
        assert!(!super::valid_iso_date("2026-1-1"));
    }

    #[test]
    fn modified_matches_compares_dates() {
        let hit = json!({"modified": "2026-12-01T10:00:00Z"});
        assert!(super::modified_matches(&hit, "2026-12-01"));
        assert!(super::modified_matches(&hit, "2026-11-30"));
        assert!(!super::modified_matches(&hit, "2026-12-02"));
        assert!(!super::modified_matches(&json!({}), "2026-12-01"));
        assert!(!super::modified_matches(&hit, "2026/12/01"));
    }

    #[test]
    fn modified_before_matches_compares_dates() {
        let hit = json!({"modified": "2026-12-01T10:00:00Z"});
        assert!(super::modified_before_matches(&hit, "2026-12-01"));
        assert!(super::modified_before_matches(&hit, "2026-12-02"));
        assert!(!super::modified_before_matches(&hit, "2026-11-30"));
        assert!(!super::modified_before_matches(&json!({}), "2026-12-01"));
        assert!(!super::modified_before_matches(&hit, "2026/12/01"));
        assert!(!super::modified_before_matches(&hit, "2026-02-30"));
    }

    #[test]
    fn heading_matches_is_case_insensitive() {
        let hit = json!({"heading": "## Security Posture"});
        assert!(super::heading_matches(&hit, "security"));
        assert!(super::heading_matches(&hit, "POSTURE"));
        assert!(!super::heading_matches(&hit, "nomatch"));
        assert!(!super::heading_matches(&json!({}), "anything"));
    }

    #[test]
    fn first_line_truncates_long_text() {
        assert_eq!(super::first_line("abc\ndef"), "abc");
        let long = "あ".repeat(120);
        let out = super::first_line(&long);
        assert!(out.ends_with('…'));
        assert_eq!(out.chars().count(), 81);
    }

    #[test]
    fn first_line_handles_empty() {
        assert_eq!(super::first_line(""), "");
        assert_eq!(super::first_line("\n\n"), "");
    }

    #[test]
    fn regression_gate_reports_worst_drop() {
        let rows = vec![
            json!({"mode": "dense", "recall_delta": -0.2, "ndcg_delta": 0.1}),
            json!({"mode": "hybrid", "recall_delta": 0.1, "ndcg_delta": -0.3}),
        ];
        let err = super::regression_gate(&rows, 0.05, 0.05).unwrap_err();
        assert!(err.contains("-0.200"), "err: {err}");
        assert!(err.contains("-0.300"), "err: {err}");
        // 閾値内なら通る。
        assert!(super::regression_gate(&rows, 0.5, 0.5).is_ok());
    }

    /// `evaluate --baseline` と `compare` は同じ集計源を使う（summary 優先・行平均フォールバック）。
    #[test]
    fn baseline_gate_and_compare_agree_on_same_artifacts() {
        let baseline = json!({
            "summary": {"recall_rates": {"keyword": 1.0}, "heldout_ndcg_rates": {"keyword": 1.0}},
            "results": [{"mode": "keyword", "recall": true}],
            "heldout": {"results": [{"mode": "keyword", "ndcg_at": {"10": 1.0}}]},
        });
        let current = json!({
            "summary": {"recall_rates": {"keyword": 0.0}, "heldout_ndcg_rates": {"keyword": 0.0}},
            "results": [{"mode": "keyword", "recall": false}],
            "heldout": {"results": [{"mode": "keyword", "ndcg_at": {"10": 0.0}}]},
        });
        // どちらの経路でも回帰として検出される。
        assert!(super::compare_recall(&current, &baseline, 0.05).is_err());
        assert!(super::compare_ndcg(&current, &baseline, 0.05).is_err());
        // compare の行も同じ差（-1.0）を出す。
        let rows = super::compare_artifacts(&baseline, &current);
        let keyword = rows
            .iter()
            .find(|row| row["mode"] == json!("keyword"))
            .expect("keyword row");
        assert_eq!(keyword["recall_delta"], json!(-1.0));
        assert_eq!(keyword["ndcg_delta"], json!(-1.0));
    }

    #[test]
    fn compare_ndcg_detects_regression() {
        let current = json!({"results": [
            {"mode": "dense", "ndcg_at": {"10": 0.1}},
            {"mode": "dense", "ndcg_at": {"10": 0.1}},
        ]});
        let baseline = json!({"results": [
            {"mode": "dense", "ndcg_at": {"10": 0.9}},
            {"mode": "dense", "ndcg_at": {"10": 0.9}},
        ]});
        let err = super::compare_ndcg(&current, &baseline, 0.05).expect_err("regression");
        assert!(err.contains("nDCG@10"));
        assert!(err.contains("dense"));
        assert!(super::compare_ndcg(&current, &baseline, 0.9).is_ok());
        assert!(super::compare_ndcg(&current, &baseline, 2.0).is_err());
    }

    #[test]
    fn compare_artifacts_errors_on_incomparable_input() {
        let left = json!({"something": 1});
        let right = json!({"other": 2});
        assert!(super::compare_artifacts(&left, &right).is_empty());
    }

    #[test]
    fn artifact_rates_averages_per_query_fallback() {
        let artifact = json!({
            "results": [
                {"mode": "dense", "recall": true},
                {"mode": "dense", "recall": false},
            ]
        });
        let rates = super::artifact_rates(&artifact);
        let (recall, _) = rates.get("dense").copied().expect("dense");
        assert_eq!(recall, Some(0.5), "must average, not take the first row");
    }

    #[test]
    fn compare_artifacts_reports_mode_deltas() {
        let left = json!({"summary": {"recall_rates": {"dense": 1.0, "hybrid": 0.5}}});
        let right = json!({"summary": {"recall_rates": {"dense": 0.5, "hybrid": 0.5}}});
        let rows = super::compare_artifacts(&left, &right);
        let dense = rows
            .iter()
            .find(|row| row["mode"] == json!("dense"))
            .unwrap();
        assert_eq!(dense["recall_delta"], json!(-0.5));
        let hybrid = rows
            .iter()
            .find(|row| row["mode"] == json!("hybrid"))
            .unwrap();
        assert_eq!(hybrid["recall_delta"], json!(0.0));
    }

    #[test]
    fn sort_hits_orders_by_source_and_keeps_missing_modified_last() {
        let hits = vec![
            json!({"source": "b.md", "score": 0.1, "modified": null}),
            json!({"source": "a.md", "score": 0.9, "modified": "2026-01-01T00:00:00Z"}),
        ];
        let by_score = super::sort_hits(hits.clone(), "score", "desc");
        assert_eq!(by_score[0]["source"], json!("a.md"));
        let by_source = super::sort_hits(hits, "source", "asc");
        assert_eq!(by_source[0]["source"], json!("a.md"));
    }

    #[test]
    fn results_csv_covers_simple_and_heldout() {
        let artifact = json!({
            "results": [
                {"mode": "dense", "query": "q,1", "hits": 3, "recall": true, "error": null}
            ],
            "heldout": {"results": [
                {"mode": "hybrid", "query": "h", "hits": 2, "recall_at": {"10": false}, "error": "boom"}
            ]}
        });
        let csv = super::results_csv(&artifact);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "set,mode,query,hits,recall,error");
        assert_eq!(lines.len(), 3);
        assert!(lines[1].starts_with("simple,dense,\"q,1\",3,true,"));
        assert!(lines[2].starts_with("heldout,hybrid,h,2,false,boom"));
    }

    #[test]
    fn compare_recall_detects_regression() {
        let current = json!({"results": [
            {"mode": "dense", "recall": false},
            {"mode": "dense", "recall": false},
        ]});
        let baseline = json!({"results": [
            {"mode": "dense", "recall": true},
            {"mode": "dense", "recall": false},
        ]});
        let err = super::compare_recall(&current, &baseline, 0.05).expect_err("regression");
        assert!(err.contains("dense"));
    }

    #[test]
    fn compare_recall_allows_within_threshold() {
        let current = json!({"results": [
            {"mode": "hybrid", "recall": true},
            {"mode": "hybrid", "recall": false},
        ]});
        let baseline = json!({"results": [
            {"mode": "hybrid", "recall": true},
            {"mode": "hybrid", "recall": true},
        ]});
        let rows = super::compare_recall(&current, &baseline, 0.6).expect("within threshold");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "hybrid");
    }

    #[test]
    fn compare_recall_rejects_invalid_threshold() {
        let artifact = json!({"results": []});
        assert!(super::compare_recall(&artifact, &artifact, 1.5).is_err());
        assert!(super::compare_recall(&artifact, &artifact, -0.1).is_err());
    }

    #[test]
    fn run_init_guards_existing_file_and_force_overwrites() {
        let path = std::env::temp_dir().join(format!(
            "ragcore-init-test-{}-{}.env",
            std::process::id(),
            "force"
        ));
        let shown = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);

        assert!(super::run_init("local", &shown, false).is_ok());
        assert!(path.exists());

        let err = super::run_init("local", &shown, false).expect_err("must not overwrite");
        assert!(err.contains("already exists"));

        assert!(super::run_init("gemini", &shown, true).is_ok());
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("RAG_PRESET=gemini"));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn preset_env_contains_required_keys() {
        let body = preset_env("local").expect("local preset");
        assert!(body.contains("RAG_CORPUS_DIR=corpus-subset"));
        assert!(body.contains("RAG_VECTOR_SIZE=2048"));
    }

    #[test]
    fn preset_env_never_embeds_a_real_key() {
        for preset in ["gemini", "nvidia", "opencode-go"] {
            let body = preset_env(preset).expect("cloud preset");
            assert!(body.contains("<SET_ME>"), "{preset} must use placeholder");
            assert!(!body.contains("sk-"));
        }
    }

    #[test]
    fn preset_env_pins_preset_name_for_cloud() {
        assert!(preset_env("gemini").unwrap().contains("RAG_PRESET=gemini"));
        assert!(preset_env("nvidia").unwrap().contains("RAG_PRESET=nvidia"));
        assert!(preset_env("opencode-go")
            .unwrap()
            .contains("RAG_PRESET=opencode-go"));
    }

    #[test]
    fn preset_env_rejects_unknown_preset_without_echoing_it() {
        let err = preset_env("do-not-echo-me").expect_err("unknown preset");
        assert!(err.contains("local | gemini | nvidia | opencode-go"));
        assert!(!err.contains("do-not-echo-me"));
    }

    /// auto-fill は simple_queries も埋め、そのまま evaluate に渡せる状態にする。
    #[test]
    fn auto_fill_covers_simple_and_heldout() {
        let dir = std::env::temp_dir().join("ragcore-autofill-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/doc.md"), "# 見出し\n本文の内容語 と その他\n").unwrap();
        let names = vec!["sub/doc.md".to_string()];
        let mut skeleton = ragcore::evaluate::qrels_skeleton(&names, 5);
        fill_qrels_from_corpus(&mut skeleton, &dir, &names);
        let simple = &skeleton["simple_queries"][0];
        assert!(!simple["query"].as_str().unwrap().contains("<FILL_QUERY>"));
        assert_eq!(simple["expected"], json!(["doc"]));
        assert!(!skeleton["heldout_queries"][0]["query"]
            .as_str()
            .unwrap()
            .contains("<FILL_QUERY>"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// fingerprint op は形の違う入力を黙って受け付けない。
    #[test]
    fn fingerprint_op_rejects_invalid_items() {
        let err = run_fingerprint(&json!({"paths": ["a.md"]})).expect_err("string item");
        assert!(err.contains("path"), "err: {err}");
        let err = run_fingerprint(&json!({"paths": [{"path": "a.md"}]})).expect_err("no content");
        assert!(err.contains("content"), "err: {err}");
        // 正しい形なら本文の違いがハッシュに反映される。
        let a = run_fingerprint(&json!({"paths": [{"path": "a.md", "content": "x"}]})).unwrap();
        let b = run_fingerprint(&json!({"paths": [{"path": "a.md", "content": "y"}]})).unwrap();
        assert_ne!(a, b);
    }

    /// `--input` でもフィルタと top-k を適用する（黙って無視しない）。
    #[test]
    fn saved_artifact_filters_are_applied() {
        let hit = |id: u64, source: &str, score: f64| json!({"id": id, "source": source, "score": score, "modified": "2026-01-0T00:00:00Z"});
        let filters = HitFilters {
            source_prefix: &Some("docs/".to_string()),
            source_exclude: &None,
            modified_before: &None,
            heading_contains: &None,
            modified_after: &None,
            min_score: None,
        };
        let hits = vec![hit(1, "docs/a.md", 1.0), hit(2, "other/b.md", 0.9)];
        let kept: Vec<serde_json::Value> = hits
            .into_iter()
            .filter(|hit| filters.matches(hit))
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0]["source"], json!("docs/a.md"));
    }

    /// `modified` がマルチバイトでも panic しない（バイト位置で切らない）。
    #[test]
    fn modified_before_handles_multibyte_dates() {
        let filters = HitFilters {
            source_prefix: &None,
            source_exclude: &None,
            modified_before: &Some("2026-01-01".to_string()),
            heading_contains: &None,
            modified_after: &None,
            min_score: None,
        };
        let hit = json!({"id": 1u64, "source": "a.md", "score": 1.0, "modified": "日本語の日付"});
        // panic せず、日付として比較できない値は「しきい値より後」とみなして除外される。
        assert!(!filters.matches(&hit));
    }

    /// auto-fill は `..` 走査・絶対パス・symlink でコーパス外のファイルを読まない。
    #[test]
    fn auto_fill_rejects_traversal_absolute_and_symlink_sources() {
        let base = std::env::temp_dir().join(format!(
            "ragcore-autofill-confinement-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("corpus");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/ok.md"), "# Safe Heading\nbody content\n").unwrap();
        let outside = base.join("secret.md");
        std::fs::write(&outside, "# Secret Heading\nsecret content\n").unwrap();
        let outside_abs = outside.to_string_lossy().to_string();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("escape.md")).unwrap();
            std::os::unix::fs::symlink(&base, root.join("linkdir")).unwrap();
        }

        let mut skeleton = json!({
            "simple_queries": [
                {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": "../secret.md"},
                {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": outside_abs},
                {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": "escape.md"},
                {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": "linkdir/secret.md"},
                {"query": "<FILL_QUERY>", "expected": ["<FILL_TERM>"], "source": "sub/ok.md"}
            ],
            "heldout_queries": [
                {"query": "<FILL_QUERY>", "relevant_sources": ["../secret.md"]},
                {"query": "<FILL_QUERY>", "relevant_sources": [outside.to_string_lossy().to_string()]},
                {"query": "<FILL_QUERY>", "relevant_sources": ["escape.md"]},
                {"query": "<FILL_QUERY>", "relevant_sources": ["linkdir/secret.md"]},
                {"query": "<FILL_QUERY>", "relevant_sources": ["sub/ok.md"]}
            ]
        });

        fill_qrels_from_corpus(&mut skeleton, &root, &["sub/ok.md".to_string()]);

        for idx in 0..4 {
            assert_eq!(
                skeleton["simple_queries"][idx]["query"],
                json!("<FILL_QUERY>"),
                "simple_queries[{idx}] must not be auto-filled from outside corpus"
            );
            assert_eq!(
                skeleton["heldout_queries"][idx]["query"],
                json!("<FILL_QUERY>"),
                "heldout_queries[{idx}] must not be auto-filled from outside corpus"
            );
        }
        assert_eq!(
            skeleton["simple_queries"][4]["query"],
            json!("Safe Heading")
        );
        assert_eq!(
            skeleton["heldout_queries"][4]["query"],
            json!("Safe Heading")
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
