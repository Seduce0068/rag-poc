//! 日本語のエラーメッセージが分類関数から漏れていないかを検査する。
//!
//! 分類（`error_code` / `retryable`）は英語の固定文言をパターンにしてきたため、
//! 日本語で返すメッセージが `unknown`（再試行不可）に落ちる事故を 4 回繰り返した。
//! ソース中の文字列リテラルから「エラーらしい日本語」を集め、`classify_error_message`
//! が `Unknown` を返さないことを機械的に確かめる。
//!
//! 英語の文言は対象外。`skipped because …` のようなエラーではない文やテスト用の
//! フィクスチャ（`example.invalid` など）が多く、機械判定に馴染まないため
//! （英語の致命的メッセージは `gate` の個別テストで固定している）。
//! `#[cfg(test)]` 以降は走査対象から外す。

use std::path::{Path, PathBuf};

/// 意図的に `unknown` にする文言（利用者の操作では直せない内部異常）。
const ALLOWED_UNKNOWN: &[&str] = &[
    "Qdrant count が大きすぎます",
    "Qdrant 応答が大きすぎます",
    "Qdrant HTTP クライアントの初期化に失敗しました",
    "cloud 応答が大きすぎます",
    "llama-server 応答が大きすぎます",
    // staging 失敗の総括文（原因は別途 stderr に出る固定文言で、これ自体は分類しない）。
    "再作成中に失敗しました",
    // HTTP ステータスを含むテンプレート。実値に置換されると status パターンで分類される
    // （`HTTP 503` → connection など）。プレースホルダのままでは判定できない。
    "Qdrant {context} に失敗",
    "Qdrant points scroll に失敗",
];

/// 分類の対象ではない文字列（警告・テスト用の診断文など）。
const NOT_AN_ERROR: &[&str] = &[
    "[warn]",
    "docs/reference.md",
    // 回答生成に失敗したときの代替本文（エラーではなく利用者向けの文）。
    "回答を生成できませんでした。",
];

/// エラーらしさを判定する語。
const ERROR_WORDS: &[&str] = &[
    "できません",
    "失敗",
    "が必要です",
    "がありません",
    "到達しました",
    "大きすぎ",
    "不一致",
];

/// Rust ソースから文字列リテラルを取り出す（行コメント・ブロックコメント・
/// 生文字列・文字リテラルを最低限考慮する）。
fn string_literals(source: &str) -> Vec<String> {
    let bytes: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        // 行コメント。
        if c == '/' && bytes.get(i + 1) == Some(&'/') {
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
            continue;
        }
        // ブロックコメント。
        if c == '/' && bytes.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == '*' && bytes[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        // 生文字列 r"..." / r#"..."#。
        if c == 'r' && matches!(bytes.get(i + 1), Some('"') | Some('#')) {
            let mut j = i + 1;
            let mut hashes = 0;
            while bytes.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if bytes.get(j) == Some(&'"') {
                j += 1;
                let mut lit = String::new();
                loop {
                    if j >= bytes.len() {
                        break;
                    }
                    if bytes[j] == '"' {
                        let mut k = j + 1;
                        let mut closed = 0;
                        while closed < hashes && bytes.get(k) == Some(&'#') {
                            closed += 1;
                            k += 1;
                        }
                        if closed == hashes {
                            j = k;
                            break;
                        }
                    }
                    lit.push(bytes[j]);
                    j += 1;
                }
                out.push(lit);
                i = j;
                continue;
            }
        }
        // 文字リテラル（'"' や '\\n' など）。`'x'` の形のときだけ文字リテラルとみなす
        // （英語コメントのアポストロフィ "it's" を文字リテラルと誤認すると、
        //  そこから後ろの文字列を飲み込んで検査が空振りする）。
        if c == '\'' {
            let simple = bytes.get(i + 2) == Some(&'\'') && bytes.get(i + 1) != Some(&'\\');
            let escaped = bytes.get(i + 1) == Some(&'\\')
                && bytes[i + 2..bytes.len().min(i + 10)].contains(&'\'');
            if simple || escaped {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] != '\'' {
                    j += 1;
                }
                i = j + 1;
                continue;
            }
        }
        // バイト文字列 b"..." は通常の文字列と同じ扱いにする。
        if c == 'b' && bytes.get(i + 1) == Some(&'"') {
            i += 1;
            continue;
        }
        // 通常の文字列。
        if c == '"' {
            let mut j = i + 1;
            let mut lit = String::new();
            while j < bytes.len() {
                match bytes[j] {
                    '\\' => {
                        if let Some(next) = bytes.get(j + 1) {
                            lit.push(*next);
                        }
                        j += 2;
                        continue;
                    }
                    '"' => break,
                    other => lit.push(other),
                }
                j += 1;
            }
            out.push(lit);
            i = j + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn src_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

#[test]
fn japanese_error_messages_are_classified() {
    let mut checked = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(src_dir())
        .expect("src dir")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .collect();
    entries.sort();

    for path in entries {
        let source = std::fs::read_to_string(&path).expect("source");
        // テスト用のフィクスチャ文字列（`example.invalid` など）を拾わないよう、
        // 最初の `#[cfg(test)]` 以降は対象外にする。
        let production = source
            .find("#[cfg(test)]")
            .map(|index| &source[..index])
            .unwrap_or(&source[..]);
        for literal in string_literals(production) {
            // 日本語を含み、エラーらしい語を含むものだけを対象にする。
            // 日本語のメッセージだけを対象にする。英語は `skipped because …` のような
            // エラーではない文やテスト用フィクスチャが多く、機械的な判定に馴染まない
            // （英語の致命的メッセージは個別のテストで固定している）。
            let has_japanese = literal.chars().any(|c| {
                ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)
            });
            if !has_japanese {
                continue;
            }
            if !ERROR_WORDS.iter().any(|word| literal.contains(word)) {
                continue;
            }
            if ALLOWED_UNKNOWN
                .iter()
                .any(|allowed| literal.contains(allowed))
            {
                continue;
            }
            if NOT_AN_ERROR.iter().any(|skip| literal.contains(skip)) {
                continue;
            }
            checked += 1;
            let kind = ragcore::gate::classify_error_message(&literal);
            // 分類結果が Unknown のままなら「分類漏れ」。
            if kind.code() == "unknown" {
                failures.push(format!(
                    "{:?} in {}",
                    literal.chars().take(80).collect::<String>(),
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "分類されていない日本語エラーメッセージ（{} 件 / 検査 {} 件）: {:#?}",
        failures.len(),
        checked,
        failures
    );
    assert!(checked > 5, "検査対象が少なすぎます（{checked} 件）");
}
