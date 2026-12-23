use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::config::Config;
use crate::embedder::Embedder;
use crate::qdrant::QdrantClient;

use super::checkpoint::{journal_path, write_checkpoint_atomic};
use super::scan::iter_chunks;
use super::{
    embed_points, skips_blank_chunk, write_run_summary, EMBED_BATCH_SIZE, UPSERT_BATCH_SIZE,
};

/// recreate 昇格に必要な文脈。引数が増えすぎるため構造体で渡す。
pub(super) struct PromoteContext<'a> {
    pub(super) config: &'a Config,
    pub(super) original: &'a QdrantClient,
    pub(super) embedder: &'a Embedder,
    pub(super) corpus_dir: &'a Path,
    /// pass 1 で読めたファイル（読めなかったものは除く）。
    pub(super) files: &'a [std::path::PathBuf],
    pub(super) total: usize,
    pub(super) vector_size: usize,
    pub(super) checkpoint_enabled: bool,
    pub(super) checkpoint_path: Option<&'a Path>,
    pub(super) updated_keys: &'a HashSet<String>,
    pub(super) summary_path: Option<&'a Path>,
    pub(super) pruned_total: usize,
    pub(super) started: std::time::Instant,
}

/// `--recreate` の昇格本体。staging を作り、検証が通ったときだけ元コレクションを差し替える。
pub(super) fn promote_staging(context: PromoteContext<'_>) -> Result<(), String> {
    let PromoteContext {
        config,
        original,
        embedder,
        corpus_dir,
        files,
        total,
        vector_size,
        checkpoint_enabled,
        checkpoint_path,
        updated_keys,
        summary_path,
        pruned_total,
        started,
    } = context;
    // --recreate: 旧データを守るため、元コレクションは最後まで触らない。
    // まず staging に全件投入し、読戻しとベクトル照合が成功した時だけ
    // 元コレクションを差し替える。失敗時は staging を残して回収可能にする。
    let staging_name = staging_collection_name(&config.collection);
    let staging = QdrantClient::new(
        &config.qdrant_endpoint()?,
        &staging_name,
        config.qdrant_timeout_secs,
    )?;

    // 前回失敗の残骸を消してから作り直す（元コレクションには触れない）。
    staging
        .delete_collection()
        .map_err(|error| promote_failure_with(PromoteStage::CleanupStaging, &error))?;
    staging
        .create_collection(vector_size)
        .map_err(|error| promote_failure_with(PromoteStage::CreateStaging, &error))?;

    // 埋め込みながら staging へ入れる。全ベクトルをメモリに溜めると
    // 数十万チャンク・2048 次元で数 GB になるため、バッチごとに捨てる。
    let mut staging_upserted = true;
    let mut embedded_done = 0usize;
    let embed_total = total;
    // 通常経路と同じ判定で空チャンクを除外する。`total` は空チャンクを
    // 除いた件数なので、送ってしまうと件数不一致（または API の 400）で昇格が止まる。
    let cloud_embed = crate::embedder::use_cloud_embedder(config);
    'outer: for path in files {
        let chunks = match iter_chunks(path, corpus_dir, config.chunk_size, config.chunk_overlap) {
            Ok(chunks) => chunks,
            Err(_) => {
                staging_upserted = false;
                break;
            }
        };
        let mut batch: Vec<Value> = Vec::with_capacity(EMBED_BATCH_SIZE);
        for point in chunks {
            if skips_blank_chunk(cloud_embed, &point) {
                continue;
            }
            batch.push(point);
            if batch.len() >= EMBED_BATCH_SIZE {
                if let Err(error) = embed_points(embedder, config, &mut batch) {
                    eprintln!("[ingest] staging embed failed: {error}");
                    staging_upserted = false;
                    break 'outer;
                }
                if let Err(error) = staging.upsert(&batch) {
                    eprintln!("[ingest] staging upsert failed: {error}");
                    staging_upserted = false;
                    break 'outer;
                }
                embedded_done += batch.len();
                eprintln!("[ingest] embedded+staged {embedded_done}/{embed_total}");
                batch.clear();
            }
        }
        if !batch.is_empty() {
            if let Err(error) = embed_points(embedder, config, &mut batch) {
                eprintln!("[ingest] staging embed failed: {error}");
                staging_upserted = false;
                break;
            }
            if let Err(error) = staging.upsert(&batch) {
                eprintln!("[ingest] staging upsert failed: {error}");
                staging_upserted = false;
                break;
            }
            embedded_done += batch.len();
            eprintln!("[ingest] embedded+staged {embedded_done}/{embed_total}");
            batch.clear();
        }
    }
    if !staging_upserted {
        return Err(promote_failure(PromoteStage::PromoteUpsert));
    }

    // 全件を読み切る必要があるので、件数からページ数を見積もる
    // （既定の 100 ページ = 25,600 件で打ち切られると大きなコーパスで必ず失敗する）。
    let needed_pages = total.div_ceil(256) + 8;
    let scrolled = staging
        .scroll_all_with_vector_pages(true, needed_pages)
        .map_err(|error| promote_failure_with(PromoteStage::PromoteUpsert, &error))?;
    // ページ上限で打ち切られた場合は全件揃っていないので昇格しない。
    let scroll_complete = !scrolled.truncated;
    // 保存されたベクトルの次元・有限性・件数を検証する（メモリ上のベクトルは使わない）。
    let stored_vectors_ok = stored_vectors_valid(&scrolled.points, vector_size, total);
    let count_matched = scrolled.points.len() == total;
    let vectors_matched = stored_vectors_ok && count_matched;
    if !may_delete_original(staging_upserted, scroll_complete, vectors_matched) {
        // どの条件で止めたのかを出す（件数・打ち切り・ベクトル検証）。
        eprintln!(
            "[ingest] promote aborted: upserted={staging_upserted} scroll_complete={scroll_complete} \
vectors_ok={stored_vectors_ok} count_matched={count_matched} (expected={total}, got={})",
            scrolled.points.len()
        );
        return Err(promote_failure(PromoteStage::PromoteUpsert));
    }
    // staging から読み戻した point（payload + vector）をそのまま昇格に使う。
    // clone するとコーパス全体が二重にメモリへ載る（41k チャンクで +200MB 程度）ので、
    // ID だけ先に控えて本体は move して使う。
    let mut promoted = scrolled.points;
    let promoted_ids: Vec<u64> = promoted
        .iter()
        .filter_map(|point| point.get("id").and_then(Value::as_u64))
        .collect();

    // 元は削除せず上書きする。DELETE 後の create/upsert 失敗で旧データが
    // 完全に失われる経路を無くす（部分更新には留まるが復旧可能）。
    if !original
        .collection_exists()
        .map_err(|_| promote_failure(PromoteStage::PromoteUpsert))?
    {
        original
            .create_collection(vector_size)
            .map_err(|_| promote_failure(PromoteStage::PromoteUpsert))?;
    }
    for batch in promoted.chunks(UPSERT_BATCH_SIZE) {
        original
            .upsert(batch)
            .map_err(|_| promote_failure(PromoteStage::PromoteUpsert))?;
    }
    // 昇格が終わったら本体は捨てる（以降は ID だけあれば検証できる）。
    promoted = Vec::new();
    drop(promoted);
    let original_scrolled = original
        .scroll_all_unbounded()
        .map_err(|error| promote_failure_with(PromoteStage::PruneObsolete, &error))?;
    // 元コレクションの列挙が打ち切られていると古い point を取り残すため、
    // 削除を実行せず staging を残して失敗させる（安全側に倒す）。
    if original_scrolled.truncated {
        // 上限まで読んでも終端に届かない異常事態。削除はしない。
        eprintln!(
            "[ingest] promote aborted: original listing was truncated at {} points",
            original_scrolled.points.len()
        );
        return Err(promote_failure(PromoteStage::PruneObsolete));
    }
    let original_ids: Vec<u64> = original_scrolled
        .points
        .iter()
        .filter_map(|point| point.get("id").and_then(Value::as_u64))
        .collect();
    let to_delete = ids_to_delete(&original_ids, &promoted_ids);
    original
        .delete_points(&to_delete)
        .map_err(|_| promote_failure(PromoteStage::PruneObsolete))?;
    // 削除後に元コレクションを再度 scroll し、全件取得できたことと
    // 残存 ID が昇格済み ID のサブセットであることを検証する。
    // 1 件でも昇格に含まれない ID が残ったら staging を残して Err にする。
    // 削除後の全件確認も終端まで読む（既定の上限で打ち切られると必ず不合格になる）。
    let after_delete = original
        .scroll_all_unbounded()
        .map_err(|error| promote_failure_with(PromoteStage::VerifyRemaining, &error))?;
    // 数値 ID だけでなく文字列 ID も検証対象にするため Value のまま渡す。
    let remaining_ids: Vec<&Value> = after_delete.points.iter().collect();
    // 残存が「昇格済みの部分集合」だけでは欠落を見逃すため、集合一致まで確認する。
    if after_delete.truncated
        || !remaining_ids_are_subset_of(&remaining_ids, &promoted_ids)
        || remaining_ids.len() != promoted_ids.len()
    {
        eprintln!(
            "[ingest] promote aborted: verify_remaining truncated={} remaining={} promoted={}",
            after_delete.truncated,
            remaining_ids.len(),
            promoted_ids.len()
        );
        return Err(promote_failure(PromoteStage::VerifyRemaining));
    }
    // 昇格が完了した後にのみ staging を片付ける。
    staging
        .delete_collection()
        .map_err(|_| promote_failure(PromoteStage::CleanupStaging))?;

    if checkpoint_enabled {
        let path = checkpoint_path.expect("checkpoint path is required when enabled");
        match write_checkpoint_atomic(path, updated_keys) {
            Ok(()) => {
                // recreate は全量入れ直しているので、途中経過ジャーナルはもう不要。
                // 残すと次回の通常 ingest が古いキーで誤ってスキップする。
                let _ = fs::remove_file(journal_path(path));
            }
            Err(err) => eprintln!("[ingest] checkpoint write skipped: {err}"),
        }
    } else if let Some(path) = checkpoint_path {
        // チェックポイント無効でも、以前の実行が残したジャーナルは掃除する。
        let _ = fs::remove_file(journal_path(path));
    }
    write_run_summary(
        summary_path,
        &config.collection,
        total,
        // recreate は全量入れ直すので、埋め込みは total 件・スキップは 0 件。
        total,
        0,
        pruned_total,
        true,
        started.elapsed(),
    )?;
    eprintln!("[ingest] done: {total} points (recreated)");
    Ok(())
}

/// `--recreate` の中間コレクション名。固定ルールで生成する（HTTP 不要）。
pub(super) fn staging_collection_name(collection: &str) -> String {
    format!("{collection}__staging")
}

/// 失敗時に残した staging を回収するための固定文言。
/// パス・URL・レスポンス本文・認証情報は一切含めない。
pub(super) fn staging_failure_error() -> String {
    "再作成中に失敗しました。元コレクションは一部更新されている可能性があります（staging が残っている可能性があります）"
        .to_string()
}

/// 昇格処理の段階名（固定列挙）。HTTP の値・URL・本文は一切含めない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PromoteStage {
    CreateStaging,
    PromoteUpsert,
    PruneObsolete,
    VerifyRemaining,
    CleanupStaging,
}

impl PromoteStage {
    /// ログに出す固定の段階名。
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::CreateStaging => "create_staging",
            Self::PromoteUpsert => "promote_upsert",
            Self::PruneObsolete => "prune_obsolete",
            Self::VerifyRemaining => "verify_remaining",
            Self::CleanupStaging => "cleanup_staging",
        }
    }
}

/// 昇格途中失敗を段階名付きでログに出し、既存の固定文言エラーを返す。
/// エラー文言は変更せず、値・URL・レスポンス本文は出力しない。
pub(super) fn promote_failure(stage: PromoteStage) -> String {
    eprintln!("[ingest] promote stage failed: {}", stage.name());
    eprintln!("[ingest] staging が残っている可能性があるので再実行で回復できる場合があります");
    staging_failure_error()
}

/// 失敗の理由も残す版。原因が分からないと利用者が対処できないので、stderr に詳細を出す。
pub(super) fn promote_failure_with(stage: PromoteStage, error: &str) -> String {
    eprintln!("[ingest] promote stage failed: {}: {error}", stage.name());
    eprintln!("[ingest] staging が残っている可能性があるので再実行で回復できる場合があります");
    staging_failure_error()
}

/// 元コレクションを削除してよい判定（純粋関数・HTTP 不要）。
///
/// staging への全件 upsert 成功・scroll 完了・全 point のベクトル照合が
/// 揃ったときだけ `true`。いずれかが欠けたら元コレクションは触らない。
pub(super) fn may_delete_original(
    staging_upserted: bool,
    scroll_complete: bool,
    vectors_matched: bool,
) -> bool {
    staging_upserted && scroll_complete && vectors_matched
}

/// point ID を取り出すための補助トレイト（Value と u64 の両方に対応）。
pub(super) trait PointId {
    fn point_id(&self) -> Option<u64>;
    /// RRF と同じ str(id) 相当のキー。UUID 文字列 ID も検証対象にする。
    fn point_key(&self) -> Option<String> {
        self.point_id().map(|id| id.to_string())
    }
}
impl PointId for Value {
    fn point_id(&self) -> Option<u64> {
        self.get("id").and_then(Value::as_u64)
    }
    fn point_key(&self) -> Option<String> {
        match self.get("id") {
            Some(Value::String(value)) => Some(value.clone()),
            Some(Value::Number(value)) => Some(value.to_string()),
            _ => None,
        }
    }
}
impl PointId for u64 {
    fn point_id(&self) -> Option<u64> {
        Some(*self)
    }
}
impl<T: PointId + ?Sized> PointId for &T {
    fn point_id(&self) -> Option<u64> {
        (*self).point_id()
    }
    fn point_key(&self) -> Option<String> {
        (*self).point_key()
    }
}
impl PointId for i64 {
    fn point_id(&self) -> Option<u64> {
        u64::try_from(*self).ok()
    }
}
impl PointId for usize {
    fn point_id(&self) -> Option<u64> {
        u64::try_from(*self).ok()
    }
}

/// promoted に含まれない元コレクションの point ID を算出する（純粋関数）。
/// コレクション内の ID から、現コーパスに無いものを求める（純粋関数）。
pub fn prunable_point_ids(existing: &[u64], current: &HashSet<u64>) -> Vec<u64> {
    let mut seen: HashSet<u64> = HashSet::new();
    let mut result: Vec<u64> = existing
        .iter()
        .copied()
        .filter(|id| !current.contains(id) && seen.insert(*id))
        .collect();
    result.sort_unstable();
    result
}

/// スキップした（読めなかった）ファイル由来の point か（純粋関数）。
///
/// prune は「コーパスから消えたファイル」だけを消してよい。--skip-unreadable で
/// 飛ばしたファイルはコーパスに残っているので、その point を prune 対象にしない。
pub(super) fn is_from_skipped_source(point: &Value, skipped_sources: &HashSet<String>) -> bool {
    point["payload"]["source"]
        .as_str()
        .is_some_and(|source| skipped_sources.contains(source))
}

/// コーパスから消えたファイルの chunk を削除する。
///
/// scroll が truncated（上限で打ち切り）のときは、全体像が分からないため削除しない（fail-close）。
pub(super) fn prune_stale_points(
    original: &QdrantClient,
    current_ids: &HashSet<u64>,
    skipped_sources: &HashSet<String>,
) -> Result<usize, String> {
    // prune は全件の一覧が無いと「消してよいか」を判断できないので、終端まで読む。
    let scanned = original.scroll_all_unbounded()?;
    if scanned.truncated {
        // 全体像が掴めないまま削除すると取りこぼすため、成功扱いにせず中断する。
        return Err(
            "prune aborted: the collection listing was truncated; re-run or set RAG_INGEST_PRUNE=0 to skip pruning"
                .to_string(),
        );
    }
    let existing: Vec<u64> = scanned
        .points
        .iter()
        .filter(|point| !is_from_skipped_source(point, skipped_sources))
        .filter_map(|point| point["id"].as_u64())
        .collect();
    let stale = prunable_point_ids(&existing, current_ids);
    // コーパスが空のまま削除すると全件消失する。設定ミス（マウント前・パス誤り）で
    // 起きやすいため、この形だけは fail-close で止める。
    if current_ids.is_empty() && !stale.is_empty() {
        return Err(format!(
            "corpus produced no chunks but the collection has {} points; refusing to prune (fix RAG_CORPUS_DIR, or run with RAG_INGEST_PRUNE=0)",
            stale.len()
        ));
    }
    if stale.is_empty() {
        eprintln!("[ingest] pruned 0 stale points");
        return Ok(0);
    }
    original.delete_points(&stale)?;
    eprintln!("[ingest] pruned {} stale points", stale.len());
    Ok(stale.len())
}

pub(super) fn obsolete_point_ids<T: PointId>(original: &[T], promoted: &[T]) -> Vec<u64> {
    let promoted_ids: HashSet<u64> = promoted.iter().filter_map(PointId::point_id).collect();
    let mut seen: HashSet<u64> = HashSet::new();
    let mut result = Vec::new();
    for item in original {
        if let Some(id) = item.point_id() {
            if !promoted_ids.contains(&id) && seen.insert(id) {
                result.push(id);
            }
        }
    }
    result
}

/// `obsolete_point_ids` の別名群。
pub(super) fn ids_to_delete<T: PointId>(original: &[T], promoted: &[T]) -> Vec<u64> {
    obsolete_point_ids(original, promoted)
}

/// 削除後に残った point ID が、昇格済み ID のサブセットかどうかの純粋判定
/// （HTTP 不要）。ID が取れない要素は fail-close で検証失敗扱い。
/// 昇格に含まれない ID が 1 件でも残っていれば `false` を返す。
pub(super) fn remaining_ids_are_subset_of<T: PointId, U: PointId>(
    remaining: &[T],
    promoted: &[U],
) -> bool {
    let promoted_keys: HashSet<String> = promoted.iter().filter_map(PointId::point_key).collect();
    remaining.iter().all(|point| {
        point
            .point_key()
            .is_some_and(|key| promoted_keys.contains(&key))
    })
}

/// staging から読み戻した point のベクトルが期待どおりか（次元・有限性・件数）。
///
/// 以前はメモリ上の埋め込み結果と突き合わせていたが、ストリーム化に伴い
/// 「保存されているベクトル自体が正しいか」だけを見る。
pub(super) fn stored_vectors_valid(
    scrolled: &[Value],
    expected_dim: usize,
    expected_count: usize,
) -> bool {
    if expected_dim == 0 || scrolled.len() != expected_count {
        return false;
    }
    for point in scrolled {
        let Some(vector) = point.get("vector").and_then(Value::as_array) else {
            return false;
        };
        if vector.len() != expected_dim {
            return false;
        }
        for value in vector {
            match value.as_f64() {
                Some(number) if number.is_finite() => {}
                _ => return false,
            }
        }
    }
    true
}
