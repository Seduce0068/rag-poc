//! Rust のみの RAG CLI。stdin JSON の op モードも後方互換で維持する。

#![forbid(unsafe_code)]

/// 出力バッファへ 1 行積む（書き込みは失敗しないので Result は捨てる）。
macro_rules! outln {
    ($out:expr, $($arg:tt)*) => {{
        use std::fmt::Write as _;
        let _ = writeln!($out, $($arg)*);
    }};
}

use std::path::Path;

/// CLI が読み込む JSON 成果物・stdin op 入力のサイズ上限（16 MiB）。
pub(crate) const MAX_CLI_JSON_BYTES: u64 = 16 * 1024 * 1024;
/// `--questions-file` のサイズ上限（4 MiB）。
const MAX_QUESTIONS_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// `gen-qrels` で見出し抽出に読むコーパスファイルの上限（16 MiB）。
pub(crate) const MAX_CORPUS_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;

use clap::{Parser, Subcommand};
use serde_json::{json, Value};

mod cli;
mod doctor;
#[cfg(test)]
#[path = "cli/tests.rs"]
mod init_tests;
mod render;

pub use cli::compare::{compare_artifacts, compare_ndcg, compare_recall};
use cli::compare::{
    print_evaluate_summary, read_json_file, run_compare, warn_incomparable_artifacts,
};
pub use cli::filters::results_csv;
use cli::filters::{
    rerender_saved, run_multi_mode, sort_hits, valid_iso_date, warn_missing_metadata,
    warn_truncated, HitFilters, MultiModeRequest,
};
pub use cli::init::preset_env;
use cli::init::{apply_collection, run_config_show, run_gen_qrels, run_init};
use cli::op::{fail, output_meta, run_op_mode};
use render::{effective_format_of, emit, ensure_known_format, first_line, write_hit_rows};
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
