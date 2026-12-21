//! CLI の異常系をまとめて叩き、panic と未分類エラーを検出する。

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_ENV: [(&str, &str); 5] = [
    ("QDRANT_URL", "http://127.0.0.1:9"),
    ("LLAMA_SERVER_URL", "http://127.0.0.1:9"),
    ("LLAMA_CHAT_URL", "http://127.0.0.1:9"),
    ("RAG_COLLECTION", "fuzz_probe"),
    ("RAG_ALLOW_EXTERNAL_CORPUS", "1"),
];
const KNOWN_CODES: [&str; 7] = [
    "auth",
    "busy",
    "connection",
    "invalid_response",
    "timeout",
    "unknown",
    "validation",
];

struct TempDir {
    path: PathBuf,
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn repo_root() -> Result<PathBuf, String> {
    if let Some(root) = env::var_os("REPO_ROOT") {
        let root = PathBuf::from(root);
        if root.join("ragcore/Cargo.toml").is_file() {
            return Ok(root);
        }
    }
    let mut dir = env::current_dir().map_err(|e| format!("cwd を取得できません: {e}"))?;
    loop {
        if dir.join("ragcore/Cargo.toml").is_file() {
            return Ok(dir);
        }
        if !dir.pop() {
            return Err("fuzz-cli: リポジトリルートが見つかりません".to_string());
        }
    }
}

fn is_executable(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

fn resolve_bin(root: &Path) -> Result<PathBuf, String> {
    if let Some(bin) = env::var_os("BIN") {
        let path = PathBuf::from(bin);
        if is_executable(&path) {
            return Ok(path);
        }
    }
    for rel in ["ragcore/target/debug/ragcore", "ragcore/target/release/ragcore"] {
        let path = root.join(rel);
        if is_executable(&path) {
            return Ok(path);
        }
    }
    Err("ragcore のバイナリが見つかりません（cargo build を先に実行）".to_string())
}

struct Runner {
    bin: PathBuf,
    failures: usize,
}

impl Runner {
    fn run(
        &self,
        program: &Path,
        args: &[String],
        envs: &[(&str, &str)],
        stdin: Option<&str>,
    ) -> (i32, String) {
        let mut command = Command::new(program);
        command.args(args);
        for (key, value) in DEFAULT_ENV {
            command.env(key, value);
        }
        for (key, value) in envs {
            command.env(key, value);
        }
        if stdin.is_some() {
            command.stdin(Stdio::piped());
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) => return (127, error.to_string()),
        };
        let output = if let Some(input) = stdin {
            let mut child = child;
            if let Some(mut pipe) = child.stdin.take() {
                let _ = pipe.write_all(input.as_bytes());
            }
            child.wait_with_output()
        } else {
            child.wait_with_output()
        };
        match output {
            Ok(output) => {
                let status = output.status.code().unwrap_or(128);
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                (status, format!("{stdout}{stderr}"))
            }
            Err(error) => (127, error.to_string()),
        }
    }

    fn check_bin(&mut self, label: &str, args: &[String], envs: &[(&str, &str)]) {
        let bin = self.bin.clone();
        self.check(label, &bin, args, envs, None);
    }

    fn check(
        &mut self,
        label: &str,
        program: &Path,
        args: &[String],
        envs: &[(&str, &str)],
        stdin: Option<&str>,
    ) {
        let (status, out) = self.run(program, args, envs, stdin);
        if status > 2 {
            eprintln!("[NG] {label}: exit={status} (panic?)\n{out}");
            self.failures += 1;
            return;
        }
        if out.contains("panicked") || out.contains("RUST_BACKTRACE") {
            eprintln!("[NG] {label}: panic detected");
            self.failures += 1;
            return;
        }
        if let Some(code) = extract_error_code(&out) {
            if !code.is_empty() && !KNOWN_CODES.contains(&code.as_str()) {
                eprintln!("[NG] {label}: unknown error_code {code}\n{out}");
                self.failures += 1;
                return;
            }
        }
        let code = extract_error_code(&out);
        let code_part = code
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| format!(", code={value}"))
            .unwrap_or_default();
        println!("[ok] {label} (exit={status}{code_part})");
    }
}

fn extract_error_code(output: &str) -> Option<String> {
    let prefix = "\"error_code\":\"";
    let mut search_from = 0usize;
    while let Some(relative) = output[search_from..].find(prefix) {
        let start = search_from + relative + prefix.len();
        let bytes = output.as_bytes();
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_lowercase() || bytes[end] == b'_') {
            end += 1;
        }
        if end < bytes.len() && bytes[end] == b'"' {
            return Some(output[start..end].to_string());
        }
        search_from = start;
    }
    None
}

fn args_of(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let root = repo_root()?;
    let bin = resolve_bin(&root)?;
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp = TempDir {
        path: env::temp_dir().join(format!("fuzz-cli-{}-{unique}", std::process::id())),
    };
    fs::create_dir_all(temp.path.join("corpus"))
        .map_err(|e| format!("fuzz-cli: 一時ディレクトリを作れません: {e}"))?;
    let work = temp.path.to_string_lossy().to_string();
    let write = |name: &str, body: &str| -> Result<String, String> {
        let path = temp.path.join(name);
        fs::write(&path, body)
            .map_err(|e| format!("fuzz-cli: {} を書けません: {e}", path.display()))?;
        Ok(path.to_string_lossy().to_string())
    };
    let a_md = write("a.md", "# A\n\n本文\n")?;
    let _b_md = write("b.md", "# B\n\n本文\n")?;
    write("corpus/c.md", "# C\n\n本文\n")?;
    let questions = write("questions.txt", "q1\nq2\n")?;
    let qrels_empty =
        write("qrels_empty.json", "{\"schema_version\":1,\"simple_queries\":[],\"heldout_queries\":[]}")?;
    let not_query = write("not_query.json", "{\"not\":\"a query artifact\"}")?;
    let broken = write("broken.json", "{{{")?;
    let corpus = temp.path.join("corpus").to_string_lossy().to_string();
    let no_dir = temp.path.join("nope");
    let no_dir = no_dir.to_string_lossy().to_string();
    let nope = temp.path.join("nope").to_string_lossy().to_string();
    let absent = temp.path.join("absent.json").to_string_lossy().to_string();
    let missing_out_dir = temp.path.join("nodir/e.json").to_string_lossy().to_string();
    let eval_out = temp.path.join("e.json").to_string_lossy().to_string();
    let qrels_out = temp.path.join("q.json").to_string_lossy().to_string();
    let env_out = temp.path.join(".env").to_string_lossy().to_string();

    let mut runner = Runner { bin: bin.clone(), failures: 0 };

    runner.check_bin(
        "ingest: missing corpus dir",
        &args_of(&["ingest", "--corpus-dir", &no_dir]),
        &[],
    );
    runner.check_bin("ingest: unknown flag", &args_of(&["ingest", "--bogus"]), &[]);
    runner.check_bin(
        "ingest: dry-run",
        &args_of(&["ingest", "--dry-run", "--corpus-dir", &corpus]),
        &[],
    );
    runner.check_bin(
        "ingest: recreate without --yes",
        &args_of(&["ingest", "--recreate", "--corpus-dir", &corpus]),
        &[],
    );
    runner.check_bin(
        "ingest: bad vector size",
        &args_of(&["ingest", "--dry-run", "--corpus-dir", &corpus]),
        &[("RAG_VECTOR_SIZE", "abc")],
    );
    runner.check_bin("query: missing question", &args_of(&["query"]), &[]);
    runner.check_bin("query: bad mode", &args_of(&["query", "x", "--mode", "bogus"]), &[]);
    runner.check_bin("query: top-k 0", &args_of(&["query", "x", "--top-k", "0"]), &[]);
    runner.check_bin(
        "query: bad date",
        &args_of(&["query", "x", "--modified-after", "2026-1-1"]),
        &[],
    );
    runner.check_bin(
        "query: empty exclude",
        &args_of(&["query", "x", "--source-exclude", ""]),
        &[],
    );
    runner.check_bin(
        "query: input without hits",
        &args_of(&["query", "--input", &not_query, "--format", "json"]),
        &[],
    );
    runner.check_bin(
        "query: input missing path",
        &args_of(&["query", "--input", &absent, "--format", "json"]),
        &[],
    );
    runner.check_bin(
        "query: input broken json",
        &args_of(&["query", "--input", &broken, "--format", "json"]),
        &[],
    );
    runner.check_bin(
        "query: input missing file",
        &args_of(&["query", "--input", &nope, "--format", "json"]),
        &[],
    );
    runner.check_bin(
        "query: questions-file missing",
        &args_of(&["query", "--questions-file", &nope]),
        &[],
    );
    runner.check_bin(
        "query: format and questions-file",
        &args_of(&["query", "--questions-file", &questions, "--format", "json"]),
        &[],
    );
    runner.check_bin("query: sort bogus", &args_of(&["query", "x", "--sort", "bogus"]), &[]);
    runner.check_bin(
        "query: ngram conflict",
        &args_of(&["query", "x", "--ngram", "--no-ngram"]),
        &[],
    );
    runner.check_bin(
        "evaluate: missing qrels",
        &args_of(&["evaluate", "--qrels", &nope, "--output", &eval_out]),
        &[],
    );
    runner.check_bin(
        "evaluate: empty qrels",
        &args_of(&["evaluate", "--qrels", &qrels_empty, "--output", &eval_out]),
        &[],
    );
    runner.check_bin(
        "evaluate: baseline not evaluation",
        &args_of(&[
            "evaluate",
            "--qrels",
            &qrels_empty,
            "--output",
            &eval_out,
            "--baseline",
            &not_query,
        ]),
        &[],
    );
    runner.check_bin(
        "evaluate: repeat 0",
        &args_of(&[
            "evaluate",
            "--qrels",
            &qrels_empty,
            "--output",
            &eval_out,
            "--repeat",
            "0",
        ]),
        &[],
    );
    runner.check_bin(
        "evaluate: missing output dir",
        &args_of(&["evaluate", "--qrels", &qrels_empty, "--output", &missing_out_dir]),
        &[],
    );
    runner.check_bin(
        "compare: missing left",
        &args_of(&["compare", "--left", &nope, "--right", &nope]),
        &[],
    );
    runner.check_bin(
        "compare: broken json",
        &args_of(&["compare", "--left", &broken, "--right", &broken]),
        &[],
    );
    runner.check_bin(
        "stats: bad collection",
        &args_of(&["stats", "--collection", "does not exist"]),
        &[],
    );
    runner.check_bin("config: bad format", &args_of(&["config", "--format", "yaml"]), &[]);
    runner.check_bin("doctor: bad format", &args_of(&["doctor", "--format", "yaml"]), &[]);
    runner.check_bin(
        "doctor: missing qrels",
        &args_of(&["doctor", "--qrels", &nope]),
        &[],
    );
    runner.check_bin(
        "gen-qrels: missing corpus",
        &args_of(&["gen-qrels", "--corpus-dir", &no_dir, "--output", &qrels_out]),
        &[],
    );
    runner.check_bin(
        "gen-qrels: existing output",
        &args_of(&["gen-qrels", "--corpus-dir", &corpus, "--output", &a_md]),
        &[],
    );
    runner.check_bin(
        "init: unknown preset",
        &args_of(&["init", "--preset", "bogus", "--output", &env_out]),
        &[],
    );
    for fmt in ["text", "json", "jsonl", "markdown", "csv", "tsv"] {
        let label = format!("query: format {fmt}");
        runner.check_bin(&label, &args_of(&["query", "x", "--format", fmt]), &[]);
    }
    runner.check_bin(
        "query: format bogus",
        &args_of(&["query", "x", "--format", "yaml"]),
        &[],
    );
    for name in [
        "RAG_TOP_K",
        "RAG_VECTOR_SIZE",
        "RAG_CHUNK_SIZE",
        "RAG_CHUNK_OVERLAP",
        "RAG_QDRANT_MAX_SCROLL_PAGES",
        "RAG_EVAL_REPEAT",
    ] {
        let label = format!("env: {name}=abc");
        runner.check_bin(
            &label,
            &args_of(&["query", "x", "--no-answer"]),
            &[(name, "abc")],
        );
    }
    for name in ["RAG_SCAN_MAX_FILES", "RAG_SCAN_MAX_DEPTH"] {
        let label = format!("env: {name}=abc (ingest)");
        runner.check_bin(
            &label,
            &args_of(&["ingest", "--dry-run", "--corpus-dir", &corpus]),
            &[(name, "abc")],
        );
    }
    runner.check_bin(
        "query: output is a directory",
        &args_of(&["query", "x", "--output", &work]),
        &[],
    );
    runner.check("op: missing op", &bin, &[], &[], Some("{}"));
    let op_cases: [(&str, &str); 4] = [
        ("op: unknown op", "{\"op\":\"bogus\"}"),
        ("op: recall without relevant", "{\"op\":\"recall\"}"),
        ("op: broken stdin", "not json"),
        (
            "op: unknown mode",
            "{\"op\":\"recall\",\"relevant\":[],\"retrieved\":[],\"mode\":\"bogus\"}",
        ),
    ];
    for (label, input) in op_cases {
        runner.check(label, &bin, &[], &[], Some(input));
    }

    if runner.failures > 0 {
        eprintln!("fuzz-cli: {} failure(s)", runner.failures);
        return Ok(ExitCode::FAILURE);
    }
    println!("fuzz-cli: ok (all invocations exited 0-2 with known error codes)");
    Ok(ExitCode::SUCCESS)
}
