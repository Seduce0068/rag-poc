//! コーパスをチャンク化し埋め込み Qdrant へ投入する。
//! 埋め込み器の選択・呼び出しは共通の `crate::embedder` に委譲する。
//!
//! # 状態機械の所有者
//!
//! checkpoint / staging / recreate の状態遷移はこのモジュールが所有する。
//! `doctor` と `main` は公開 API（`checkpoint_state`, `default_checkpoint_path`,
//! `read_checkpoint`）を読むだけで、遷移を自前で組み立てない。
//! staging 名の判定は表示用に `doctor` 側で行うが、命名規則
//! （`<collection>__staging`）はこのモジュールが決める。
//!
//! - 通常 ingest: 差分判定（checkpoint と一致するキーは埋め込みを省略）→ upsert →
//!   prune（列挙が打ち切られたら fail-close）→ checkpoint 書き込み。
//! - `--recreate`: 埋め込みながら staging へ投入（メモリに溜めない）→ 保存ベクトルの検証 → 元コレクションへ昇格 →
//!   古い point の prune → 全件一致の検証 → staging 削除 → checkpoint 書き込み。
//!   途中で失敗したら staging を残す。
//! - 排他: コレクション単位のロックを取り、並行実行は即エラーにする。
//! - payload スキーマ版が上がったら checkpoint は `Outdated` として扱い、1 回だけ全量再投入する。

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::config::Config;
use crate::embedder::{use_cloud_embedder, Embedder};
use crate::qdrant::QdrantClient;

mod checkpoint;
mod promote;
mod scan;
#[cfg(test)]
mod tests;

pub use checkpoint::{
    checkpoint_key, checkpoint_path_for, checkpoint_state, default_checkpoint_path,
    read_checkpoint, read_journal, CheckpointState,
};
pub use promote::prunable_point_ids;
pub use scan::{collect_markdown, collect_markdown_with, iter_chunks, ScanPolicy};

use checkpoint::{append_journal, journal_path, write_checkpoint_atomic};
use promote::{is_from_skipped_source, promote_staging, prune_stale_points, PromoteContext};
use scan::{acquire_ingest_lock, display_relative};

/// 文字（Unicode scalar value）単位のウィンドウで分割する。
///
/// Python `ingest._split_long_text` と同じウィンドウ幅・ステップを使う。
/// `overlap >= chunk_size` のときはステップが正にならないため `Err`。
/// 各断片は `trim` し、空文字は結果に含めない。
pub fn chunk_text(text: &str, chunk_size: usize, overlap: usize) -> Result<Vec<String>, String> {
    if overlap >= chunk_size {
        return Err(format!(
            "overlap ({overlap}) must be smaller than chunk_size ({chunk_size})"
        ));
    }
    let step = chunk_size - overlap;
    let chars: Vec<char> = text.chars().collect();
    let length = chars.len();

    if length <= chunk_size {
        let piece = text.trim();
        return Ok(if piece.is_empty() {
            Vec::new()
        } else {
            vec![piece.to_string()]
        });
    }

    let mut pieces = Vec::new();
    let mut start = 0;
    while start < length {
        let end = (start + chunk_size).min(length);
        let window: String = chars[start..end].iter().collect();
        let piece = window.trim();
        if !piece.is_empty() {
            pieces.push(piece.to_string());
        }
        if end >= length {
            break;
        }
        start += step;
    }
    Ok(pieces)
}

/// `source + "\\0" + chunk_index` の BLAKE2b 64bit digest を big-endian u64 にする。
/// Python `ingest._point_id` と同一値。
///
/// blake2 0.11 では `Blake2bVar` が廃止され、出力長を型パラメータで指定する
/// `Blake2b<OutSize>` に置き換わった。BLAKE2b は出力長をヘッダブロックの
/// パラメータとして扱うため、`Blake2b<U8>`（固定 8 バイト）は旧
/// `Blake2bVar::new(8)` と同じ digest を生成する（下の互換性テストで確認）。
pub fn point_id(source: &str, chunk_index: u64) -> u64 {
    use blake2::digest::consts::U8;
    use blake2::{Blake2b, Digest};

    let input = format!("{source}\0{chunk_index}");
    let digest = Blake2b::<U8>::digest(input.as_bytes());
    u64::from_be_bytes(digest.into())
}

const EMBED_BATCH_SIZE: usize = 16;
const UPSERT_BATCH_SIZE: usize = 64;

/// 実行結果を JSON 1 行で書き出す（`--summary` 指定時のみ）。パスや本文は含めない。
#[allow(clippy::too_many_arguments)]
fn write_run_summary(
    path: Option<&Path>,
    collection: &str,
    chunks: usize,
    embedded: usize,
    skipped: usize,
    pruned: usize,
    recreated: bool,
    elapsed: std::time::Duration,
) -> Result<(), String> {
    let Some(path) = path else {
        return Ok(());
    };
    let body = serde_json::to_string(&json!({
        "collection": collection,
        "chunks": chunks,
        // 増分投入の実効値（再実行時にどれだけ省けたかが分かる）。
        "embedded": embedded,
        "skipped": skipped,
        "pruned": pruned,
        "recreated": recreated,
        "elapsed_ms": elapsed.as_millis() as u64,
    }))
    .map_err(|_| "summary serialization failed".to_string())?;
    // 親ディレクトリは他コマンドの `--output` と同じく「利用者が用意する」前提
    // （黙って作るとパスの打ち間違いに気付きにくい）。存在確認は走査前に済ませてある。
    // 書き込みは他の出力と同じく原子的に置換する（中断時に半端な JSON を残さない）。
    crate::fsutil::write_file_atomic(path, &body)
        .map_err(|error| format!("summary write failed: {error}"))
}

/// payload の text に空白以外が含まれるか（クラウド経路の空チャンク除外判定）。
fn has_text(point: &Value) -> bool {
    point["payload"]["text"]
        .as_str()
        .is_some_and(|text| !text.trim().is_empty())
}

/// クラウド埋め込みのとき、空テキストのチャンクを埋め込みに回さない。
///
/// クラウド API は空入力を 400 で拒否するため、通常経路と `--recreate` の
/// 昇格経路で同じ判定を使い、件数の期待値（`total`）も同じ規則で揃える。
fn skips_blank_chunk(cloud_embed: bool, point: &Value) -> bool {
    cloud_embed && !has_text(point)
}

/// 埋め込み対象バッチをまとめて embed し、point に vector を設定する。
fn embed_points(embedder: &Embedder, config: &Config, batch: &mut [Value]) -> Result<(), String> {
    let texts: Vec<String> = batch
        .iter()
        .map(|point| {
            point["payload"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    let inputs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let vectors = embedder.embed(
        &inputs,
        Some(&config.embed_prefix_passage),
        crate::embedder::validate_dim_for(config),
        crate::embedder::EmbedRole::Passage,
    )?;
    if vectors.len() != batch.len() {
        return Err("embedded vector count mismatch".to_string());
    }
    for (point, vector) in batch.iter_mut().zip(vectors) {
        point["vector"] = json!(vector);
    }
    Ok(())
}

/// 埋め込みコストの目安（バッチ数と概算所要時間）を返す。
/// 時間は 1 バッチあたりの往復を仮定した**粗い見積り**（実測ではない）。
///
/// クラウド埋め込みは 1 バッチ 300ms 程度かかるが、ローカルの llama-server は数十 ms で、
/// スタブなら数 ms のこともある（41,311 チャンクで 775s 見積りに対し実測 14.3s という例がある）。
/// 単一値だと「そんなにかかるのか」と誤解されるため、下限と上限の幅で示す。
fn embed_estimate(to_embed: usize) -> String {
    let batches = to_embed.div_ceil(EMBED_BATCH_SIZE);
    let fast = batches as f64 * 0.02;
    let slow = batches as f64 * 0.3;
    format!(
        "embed_batches={batches} est_time~{fast:.0}s..{slow:.0}s \
(assumes 20-300ms/batch; local llama-server is fast, cloud is slow. not a measurement)"
    )
}

/// Qdrant コレクションの次元。クラウド経路では解決済み次元を優先する。
fn resolved_vector_size(config: &Config) -> usize {
    if use_cloud_embedder(config) {
        config.cloud_embed_dimension().unwrap_or(config.vector_size)
    } else {
        config.vector_size
    }
}

/// コーパスを Qdrant へ投入する（`--recreate` や空コーパス許可も含む入口）。
pub fn run(
    config: &Config,
    corpus_dir: &Path,
    recreate: bool,
    yes: bool,
    allow_empty: bool,
) -> Result<(), String> {
    let checkpoint_path = config
        .ingest_checkpoint
        .then(|| checkpoint_path_for(&config.collection));
    run_with_checkpoint(
        config,
        corpus_dir,
        recreate,
        yes,
        checkpoint_path.as_deref(),
        allow_empty,
    )
}

/// チェックポイントの出力先を直接指定できる ingest 本体。
/// `None` を渡すとチェックポイント機能を明示的に無効化する（`run` は
/// `config.ingest_checkpoint` が有効なときだけ既定パスを渡す）。
pub fn run_with_checkpoint(
    config: &Config,
    corpus_dir: &Path,
    recreate: bool,
    yes: bool,
    checkpoint_path: Option<&Path>,
    allow_empty: bool,
) -> Result<(), String> {
    run_with_summary(
        config,
        corpus_dir,
        recreate,
        yes,
        checkpoint_path,
        allow_empty,
        None,
    )
}

/// `ingest` の実行オプション。引数が増えたため構造体で渡す。
pub struct IngestOptions<'a> {
    /// staging へ作ってから昇格する（既存コレクションを守る）。
    pub recreate: bool,
    /// 確認プロンプトを省略する（`--recreate` と併用）。
    pub yes: bool,
    /// チェックポイントの保存先（未指定ならコレクション別の既定）。
    pub checkpoint_path: Option<&'a Path>,
    /// チャンクが 0 件でも recreate を許可する。
    pub allow_empty: bool,
    /// 実行結果の JSON を書き出す先。
    pub summary_path: Option<&'a Path>,
    /// 埋め込みも書き込みもせず件数だけ返す。
    pub dry_run: bool,
    /// 読めないファイル（非 UTF-8 等）を警告して飛ばす（既定は fail-close）。
    pub skip_unreadable: bool,
}

/// オプション構造体を受け取る入口。
pub fn run_with_options(
    config: &Config,
    corpus_dir: &Path,
    options: IngestOptions<'_>,
) -> Result<(), String> {
    // 明示指定が無ければ既定の（コレクション別）パスを使う。
    // ここで補わないと、CLI からは checkpoint が常に無効になる。
    let checkpoint = options.checkpoint_path.map(Path::to_path_buf).or_else(|| {
        config
            .ingest_checkpoint
            .then(|| checkpoint_path_for(&config.collection))
    });
    run_with_summary_inner(
        config,
        corpus_dir,
        options.recreate,
        options.yes,
        checkpoint.as_deref(),
        options.allow_empty,
        options.summary_path,
        options.dry_run,
        options.skip_unreadable,
    )
}

/// `summary_path` に機械可読な実行結果（JSON 1 行）を書く版。
#[allow(clippy::too_many_arguments)]
pub fn run_with_summary(
    config: &Config,
    corpus_dir: &Path,
    recreate: bool,
    yes: bool,
    checkpoint_path: Option<&Path>,
    allow_empty: bool,
    summary_path: Option<&Path>,
) -> Result<(), String> {
    run_with_summary_inner(
        config,
        corpus_dir,
        recreate,
        yes,
        checkpoint_path,
        allow_empty,
        summary_path,
        false,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_with_summary_inner(
    config: &Config,
    corpus_dir: &Path,
    recreate: bool,
    yes: bool,
    checkpoint_path: Option<&Path>,
    allow_empty: bool,
    summary_path: Option<&Path>,
    dry_run: bool,
    skip_unreadable: bool,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    let mut pruned_total = 0usize;
    // 旧 Python resolve_corpus_dir() 相当の範囲制限。main.rs は --corpus-dir の
    // 上書き値を config.corpus_dir へ反映してから渡すため、実効パスをここで検証
    // すれば環境変数由来・CLI 上書き由来の両方をカバーできる。
    let corpus_dir = config.resolve_corpus_dir(corpus_dir)?;
    if recreate && !yes {
        return Err("--recreate には --yes が必要です".to_string());
    }
    if !corpus_dir.is_dir() {
        return Err(
            "corpus directory not found; set --corpus-dir or RAG_CORPUS_DIR to an existing directory"
                .to_string(),
        );
    }
    // 入力検証を通った後に排他する（不正な引数でロックを残さない）。
    let _lock = acquire_ingest_lock(config)?;

    // 走査・読み取り・チャンク化は HTTP リクエストより前に完了させる。
    // 失敗した場合は collection 変更も埋め込みも行わない。
    let files = collect_markdown(&corpus_dir)?;
    // dry-run は件数だけ分かればよいので、チャンクを保持せず数える
    // （数十万チャンクのテキストをメモリに残さない）。
    // === pass 1: 件数・id・キーだけを集める（チャンク本文は保持しない）===
    // 数十万チャンクのテキストを丸ごと持つと 1 GB を超えるため、
    // ここでは数と識別子だけを残し、本文はその場で捨てる。
    let embedder = Embedder::from_config(config)?;
    let vector_size = resolved_vector_size(config);
    let original = QdrantClient::new(
        &config.qdrant_endpoint()?,
        &config.collection,
        config.qdrant_timeout_secs,
    )?;

    // 既存コレクションの次元が設定と違うまま埋め込みを始めると、1 バッチ分を無駄にした
    // うえで失敗する（dry-run でも同じ検査をして、走らせる前に知らせる）。
    if !recreate {
        if let Ok(Some(existing)) = original.collection_vector_size() {
            if existing != config.vector_size {
                return Err(format!(
                    "collection '{}' has vector size {existing} but RAG_VECTOR_SIZE is {}; \
fix RAG_VECTOR_SIZE or use --recreate to rebuild the collection",
                    config.collection, config.vector_size
                ));
            }
        }
    }

    // チェックポイントによる差分スキップは opt-in かつ `--recreate` なしの通常 ingest のみ適用する。
    // `--recreate` は staging で全 point のベクトル検証を fail-close で行うため、
    // 未変更チャンクの埋め込みをスキップすると検証契約が変わる。recreate は
    // 従来どおり全件再埋め込みし、完了時にチェックポイントを全キーで更新する。
    let checkpoint_enabled = checkpoint_path.is_some() && config.ingest_checkpoint;
    let mut use_checkpoint = checkpoint_enabled && !recreate;
    if use_checkpoint {
        // チェックポイントだけが残り Qdrant 側のコレクションが消えている場合、
        // 全件スキップして空コレクションを作らないよう無視する。
        match original.collection_exists() {
            Ok(true) => {}
            Ok(false) => {
                eprintln!("[ingest] checkpoint ignored: collection is missing");
                use_checkpoint = false;
            }
            Err(_) => {
                eprintln!("[ingest] checkpoint ignored: collection check failed");
                use_checkpoint = false;
            }
        }
    }
    let checkpoint = if use_checkpoint {
        // use_checkpoint が真なら path は必ず Some。
        let path = checkpoint_path.expect("checkpoint path is required when enabled");
        let mut loaded = read_checkpoint(path);
        // 中断した実行の追記があれば統合する（完了時に畳み込む）。
        let journaled = read_journal(path);
        if !journaled.is_empty() {
            eprintln!(
                "[ingest] journal: {} chunks from a previous run",
                journaled.len()
            );
            loaded.get_or_insert_with(HashSet::new).extend(journaled);
        }
        if loaded.is_none() {
            eprintln!("[ingest] checkpoint ignored: full re-ingest");
        }
        loaded
    } else {
        None
    };
    // チェックポイントに載っているチャンクか（埋め込みを省略できる）。
    let is_unchanged = |point: &Value| -> bool {
        match (
            checkpoint.as_ref(),
            point["payload"]["source"].as_str(),
            point["payload"]["chunk_index"].as_u64(),
            point["payload"]["text"].as_str(),
        ) {
            (Some(keys), Some(source), Some(index), Some(text)) => {
                keys.contains(&checkpoint_key(source, index, text))
            }
            _ => false,
        }
    };
    let cloud_embed = crate::embedder::use_cloud_embedder(config);
    // dry-run でも「何件スキップされるか」を出すため、チェックポイントが有効なら
    // キーを集める。recreate は差分を使わないが、promote が完了時に
    // チェックポイントを全キーで書き直すため、ここでも全キーが必要。
    let collect_keys = checkpoint_path.is_some() && config.ingest_checkpoint;
    let mut total = 0usize;
    let mut blank_total = 0usize;
    // スキップ数は「キーのユニーク数」ではなく「スキップされるチャンク数」で数える。
    // 同一本文のチャンクが複数あるとキーが 1 つに潰れ、件数がずれるため。
    let mut skipped_chunks = 0usize;
    let mut skipped_unreadable = 0usize;
    // 読めなかっただけのファイルを prune で「消えたファイル」と誤判定しないため控える。
    let mut skipped_sources: HashSet<String> = HashSet::new();
    let mut readable_files: Vec<std::path::PathBuf> = Vec::with_capacity(files.len());
    let mut current_ids: HashSet<u64> = HashSet::new();
    let mut updated_keys: HashSet<String> = HashSet::new();
    for path in &files {
        // どのファイルで失敗したか分からないと、数万件のコーパスでは復旧できない。
        match iter_chunks(path, &corpus_dir, config.chunk_size, config.chunk_overlap) {
            Ok(chunks) => {
                total += chunks.len();
                if cloud_embed {
                    blank_total += chunks.iter().filter(|point| !has_text(point)).count();
                }
                for point in &chunks {
                    if let Some(id) = point["id"].as_u64() {
                        current_ids.insert(id);
                    }
                    // pass2 と同じ順序で判定する（blank → unchanged）。
                    if skips_blank_chunk(cloud_embed, point) {
                        continue;
                    }
                    if use_checkpoint && is_unchanged(point) {
                        skipped_chunks += 1;
                    }
                    if collect_keys {
                        if let (Some(source), Some(index), Some(text)) = (
                            point["payload"]["source"].as_str(),
                            point["payload"]["chunk_index"].as_u64(),
                            point["payload"]["text"].as_str(),
                        ) {
                            updated_keys.insert(checkpoint_key(source, index, text));
                        }
                    }
                }
                readable_files.push(path.clone());
            }
            Err(error) => {
                let name = display_relative(path, &corpus_dir);
                if skip_unreadable {
                    skipped_unreadable += 1;
                    skipped_sources.insert(name.clone());
                    eprintln!("[ingest] skipped {name}: {error}");
                } else {
                    return Err(format!("{error} [{name}]"));
                }
            }
        }
    }
    if skipped_unreadable > 0 {
        eprintln!("[ingest] skipped {skipped_unreadable} unreadable files");
    }
    eprintln!(
        "[ingest] files={} chunks={} blank_skipped={}",
        files.len(),
        total,
        blank_total
    );

    // 空コーパスで --recreate すると既存コレクションを空で置き換えてしまう。
    // 設定ミスで起きやすいため、明示許可（--allow-empty）が無い限り止める。
    if total == 0 && recreate && !allow_empty && original.collection_exists()? {
        let scanned = original.scroll_all()?;
        if !scanned.points.is_empty() {
            return Err(format!(
                "corpus produced no chunks but the collection has {} points; refusing to recreate (pass --allow-empty to force, or fix RAG_CORPUS_DIR)",
                scanned.points.len()
            ));
        }
    }
    // クラウド経路では空チャンクを投入しないので、実投入数から差し引く。
    let embeddable = total.saturating_sub(blank_total);
    // skipped_chunks は pass1 でチャンク単位に数えている（重複キーでもずれない）。
    let skipped = skipped_chunks.min(embeddable);
    let to_embed = embeddable.saturating_sub(skipped);
    eprintln!("[ingest] embed={to_embed} skipped={skipped}");
    if dry_run {
        // 埋め込み API も Qdrant 書き込みも行わず、対象件数だけを返す。
        let pruned = if config.ingest_prune {
            // コレクションが無い（初回投入前）のは正常。scroll せず 0 件とする。
            if !original.collection_exists()? {
                write_run_summary(
                    summary_path,
                    &config.collection,
                    total,
                    to_embed,
                    skipped,
                    total,
                    recreate,
                    started.elapsed(),
                )?;
                eprintln!(
                    "[ingest] dry-run: chunks={total} to_embed={to_embed} skipped={skipped} to_prune=0 {} (collection does not exist yet; no changes made)",
                    embed_estimate(to_embed)
                );
                return Ok(());
            }
            let scanned = original.scroll_all()?;
            if scanned.truncated {
                return Err(
                    "dry-run aborted: the collection listing was truncated; re-run or set RAG_INGEST_PRUNE=0"
                        .to_string(),
                );
            }
            let existing: Vec<u64> = scanned
                .points
                .iter()
                .filter(|point| !is_from_skipped_source(point, &skipped_sources))
                .filter_map(|point| point["id"].as_u64())
                .collect();
            prunable_point_ids(&existing, &current_ids).len()
        } else {
            0
        };
        write_run_summary(
            summary_path,
            &config.collection,
            total,
            to_embed,
            skipped,
            pruned,
            recreate,
            started.elapsed(),
        )?;
        eprintln!(
            "[ingest] dry-run: chunks={} to_embed={} skipped={} to_prune={} {} (no changes made)",
            total,
            to_embed,
            skipped,
            pruned,
            embed_estimate(to_embed)
        );
        return Ok(());
    }
    // === pass 2: 埋め込みながら投入する（本文はバッチ単位で捨てる）===
    if !recreate {
        if !original.collection_exists()? {
            original.create_collection(vector_size)?;
        }
        // 差分削除のため、現コーパスの point id は pass 1 で控えてある。
        let journal = checkpoint_enabled
            .then(|| checkpoint_path.expect("checkpoint path is required when enabled"));
        let mut batch: Vec<Value> = Vec::with_capacity(EMBED_BATCH_SIZE);
        let mut progress = Progress::new();
        let mut done = 0usize;
        for path in &readable_files {
            let chunks = iter_chunks(path, &corpus_dir, config.chunk_size, config.chunk_overlap)?;
            for point in chunks {
                // クラウド経路は空チャンクを送らない（API が 400 で拒否する）。
                if skips_blank_chunk(cloud_embed, &point) {
                    continue;
                }
                if use_checkpoint && is_unchanged(&point) {
                    continue;
                }
                batch.push(point);
                if batch.len() >= EMBED_BATCH_SIZE {
                    done += flush_ingest_batch(
                        &mut batch,
                        &embedder,
                        config,
                        &original,
                        journal,
                        done,
                        to_embed,
                        &mut progress,
                    )?;
                }
            }
        }
        if !batch.is_empty() {
            done += flush_ingest_batch(
                &mut batch,
                &embedder,
                config,
                &original,
                journal,
                done,
                to_embed,
                &mut progress,
            )?;
        }
        if done != to_embed {
            return Err(format!(
                "ingest inserted {done} chunks but expected {to_embed}; the corpus changed during the run (re-run to converge)"
            ));
        }
        if config.ingest_prune {
            pruned_total += prune_stale_points(&original, &current_ids, &skipped_sources)?;
        } else {
            eprintln!("[ingest] prune disabled (RAG_INGEST_PRUNE=0)");
        }
        // prune が成功してからチェックポイントを進める（失敗時に幽霊ヒットを残さない）。
        if checkpoint_enabled {
            let path = checkpoint_path.expect("checkpoint path is required when enabled");
            match write_checkpoint_atomic(path, &updated_keys) {
                // 畳み込んだのでジャーナルは不要になる。
                Ok(()) => {
                    let _ = fs::remove_file(journal_path(path));
                }
                Err(err) => {
                    // チェックポイントは最適化なので、書き込み失敗で ingest は止めない。
                    eprintln!("[ingest] checkpoint write skipped: {err}");
                }
            }
        }
        write_run_summary(
            summary_path,
            &config.collection,
            total,
            done,
            skipped,
            pruned_total,
            false,
            started.elapsed(),
        )?;
        eprintln!("[ingest] done: {total} points");
        return Ok(());
    }

    promote_staging(PromoteContext {
        config,
        original: &original,
        embedder: &embedder,
        corpus_dir: &corpus_dir,
        files: &readable_files,
        total: embeddable,
        vector_size,
        checkpoint_enabled,
        checkpoint_path,
        updated_keys: &updated_keys,
        summary_path,
        pruned_total,
        started,
    })?;
    // 完了メッセージは promote_staging 側で 1 回だけ出す（二重表示を避ける）。
    Ok(())
}

/// バッチを埋め込み → upsert → ジャーナル追記まで行い、投入件数を返す。
///
/// `batch` は処理後に空になる（本文を保持し続けないための契約）。
/// 進捗行の間引き（チャンクごとに出さず、時間と件数で絞る）。
///
/// 16 チャンクごとに 1 行出すと 40 万チャンクで 2 万行を超え、端末も CI ログも埋まる。
struct Progress {
    started: std::time::Instant,
    last_report: std::time::Instant,
    next_count: usize,
}

impl Progress {
    /// 次の報告までの目標件数。最初は 1,000 件、以降は倍々で粗くする。
    const FIRST_COUNT: usize = 1_000;

    fn new() -> Self {
        let now = std::time::Instant::now();
        Self {
            started: now,
            last_report: now,
            next_count: Self::FIRST_COUNT,
        }
    }

    /// 報告すべきか（5 秒経過、目標件数到達、または完了時）。
    fn should_report(&mut self, done: usize, expected: usize, force: bool) -> bool {
        if done == expected || force {
            return true;
        }
        let elapsed = self.last_report.elapsed();
        if elapsed.as_secs_f64() >= 5.0 || done >= self.next_count {
            self.last_report = std::time::Instant::now();
            // 件数しきい値は倍々に伸ばす（ログの総量を対数に抑える）。
            self.next_count = done.saturating_mul(2).max(Self::FIRST_COUNT);
            return true;
        }
        false
    }

    fn elapsed_secs(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

// バッチ投入に必要な文脈（埋め込み・設定・接続・ジャーナル・進捗）を借りたまま渡すため、
// 引数が多くなる。構造体にまとめると所有権の取り回しが複雑になるので、関数のままとする。
#[allow(clippy::too_many_arguments)]
fn flush_ingest_batch(
    batch: &mut Vec<Value>,
    embedder: &Embedder,
    config: &Config,
    original: &QdrantClient,
    journal: Option<&Path>,
    done_before: usize,
    expected: usize,
    progress: &mut Progress,
) -> Result<usize, String> {
    if batch.is_empty() {
        return Ok(0);
    }
    embed_points(embedder, config, batch)?;
    original.upsert(batch)?;
    if let Some(path) = journal {
        let keys = batch.iter().filter_map(|point| {
            let source = point["payload"]["source"].as_str()?;
            let index = point["payload"]["chunk_index"].as_u64()?;
            let text = point["payload"]["text"].as_str()?;
            Some(checkpoint_key(source, index, text))
        });
        append_journal(path, keys);
    }
    let inserted = batch.len();
    batch.clear();
    let done = done_before + inserted;
    let finished = done >= expected;
    if progress.should_report(done, expected, finished) {
        eprintln!(
            "[ingest] embedded+upserted {done}/{expected} ({:.1}s, {:.0} chunks/s)",
            progress.elapsed_secs(),
            done as f64 / progress.elapsed_secs().max(0.001)
        );
    }
    Ok(inserted)
}
