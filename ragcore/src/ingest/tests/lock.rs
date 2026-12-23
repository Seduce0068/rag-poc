use super::scan::*;
use super::test_config;
use std::fs;
use std::path::Path;

#[test]
fn ingest_lock_prevents_concurrent_runs() {
    let mut config = test_config();
    // 他のテストとロック名が衝突しないよう、テスト専用のコレクション名にする。
    config.collection = format!("lock-test-{}", std::process::id());
    let _first = acquire_ingest_lock(&config).expect("first lock");
    let err = match acquire_ingest_lock(&config) {
        Ok(_) => panic!("second lock must be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("another ingest"), "err: {err}");
}

/// ロックは PID とプロセス開始時刻とホストを記録する。
#[test]
fn lock_records_pid_start_and_host() {
    let mut config = test_config();
    config.collection = format!("lock-fields-test-{}", std::process::id());
    let lock = acquire_ingest_lock(&config).expect("lock");
    let body = fs::read_to_string(ingest_lock_path(&config.collection).expect("lock path"))
        .expect("lock body");
    assert!(body.contains(&format!("pid={}", std::process::id())));
    assert!(body.contains("host="));
    assert!(body.contains("start="));
    drop(lock);
}

/// 保持プロセスが死んでいるロックは奪える（kill -9 後の回復）。
#[test]
fn stale_lock_is_removed_and_reacquired() {
    let mut config = test_config();
    config.collection = format!("stale-lock-test-{}", std::process::id());
    let path = ingest_lock_path(&config.collection).expect("lock path");
    // 存在しない PID を書いたロックを置く。
    fs::write(&path, "pid=999999 started=x\n").unwrap();
    let lock = acquire_ingest_lock(&config).expect("stale lock must be reclaimable");
    assert!(path.exists());
    drop(lock);
    assert!(!path.exists(), "lock must be released on drop");
}

/// 生存プロセスのロックは奪わない。
#[test]
fn live_lock_blocks_a_second_ingest() {
    let mut config = test_config();
    config.collection = format!("live-lock-test-{}", std::process::id());
    let _first = acquire_ingest_lock(&config).expect("first lock");
    let err = match acquire_ingest_lock(&config) {
        Ok(_) => panic!("second lock must be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("another ingest"), "err: {err}");
}

/// 保持プロセスが生きている限り、ロックが古くても奪わない（長時間 ingest 対策）。
#[test]
fn live_lock_is_not_stolen_even_when_old() {
    let mut config = test_config();
    config.collection = format!("live-old-lock-test-{}", std::process::id());
    let path = ingest_lock_path(&config.collection).expect("lock path");
    let pid = std::process::id();
    let start = match process_start_time(pid) {
        Some(start) => format!(" start={start}"),
        None => String::new(),
    };
    fs::write(&path, format!("pid={pid}{start} host={}\n", host_id())).unwrap();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200))
        .unwrap();
    drop(file);

    let err = match acquire_ingest_lock(&config) {
        Ok(_) => panic!("live holder must keep the lock"),
        Err(err) => err,
    };
    assert!(err.contains("another ingest"), "err: {err}");
    assert!(path.exists(), "live lock must not be removed");
    let _ = fs::remove_file(&path);
}

/// Drop は自分が書いた内容のロックだけを消す（他者のロックを巻き込まない）。
#[test]
fn drop_does_not_remove_foreign_lock() {
    let mut config = test_config();
    config.collection = format!("foreign-drop-lock-test-{}", std::process::id());
    let path = ingest_lock_path(&config.collection).expect("lock path");
    let lock = acquire_ingest_lock(&config).expect("lock");
    let foreign = "pid=999999 started=x\n";
    fs::write(&path, foreign).unwrap();
    drop(lock);
    assert!(path.exists(), "foreign lock must survive drop");
    assert_eq!(fs::read_to_string(&path).unwrap(), foreign);
    let _ = fs::remove_file(&path);
}

/// 保持者を特定できないロックは、古い場合だけ回収する。
#[test]
fn unidentifiable_lock_is_reclaimed_only_when_old() {
    let mut config = test_config();
    config.collection = format!("unknown-holder-lock-test-{}", std::process::id());
    let path = ingest_lock_path(&config.collection).expect("lock path");
    fs::write(&path, "started=x\n").unwrap();
    let err = match acquire_ingest_lock(&config) {
        Ok(_) => panic!("fresh lock without holder info must be kept"),
        Err(err) => err,
    };
    assert!(err.contains("another ingest"), "err: {err}");
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200))
        .unwrap();
    drop(file);
    let lock =
        acquire_ingest_lock(&config).expect("old lock without holder info must be reclaimable");
    drop(lock);
    assert!(!path.exists(), "lock must be released on drop");
}

/// ロックの置き場は XDG_RUNTIME_DIR → $HOME/.cache → 一時ディレクトリ+uid の順。
#[test]
fn lock_dir_prefers_xdg_then_cache_then_temp_with_uid() {
    let temp = Path::new("/tmp");
    let xdg = Path::new("/run/user/1000");
    let home = Path::new("/home/user");

    assert_eq!(
        lock_dir_from(Some(xdg), Some(home), temp, Some(1000)),
        xdg.join("ragcore")
    );
    assert_eq!(
        lock_dir_from(None, Some(home), temp, Some(1000)),
        home.join(".cache").join("ragcore")
    );
    assert_eq!(
        lock_dir_from(None, None, temp, Some(1000)),
        temp.join("ragcore-1000")
    );
    // 空の XDG_RUNTIME_DIR は未設定として扱う。
    assert_eq!(
        lock_dir_from(Some(Path::new("")), Some(home), temp, Some(1000)),
        home.join(".cache").join("ragcore")
    );
}

/// symlink はロックとして読まない（読み先の内容をエラー文へ載せない）。
#[cfg(unix)]
#[test]
fn lock_read_rejects_symlink() {
    use std::os::unix::fs::symlink;

    let dir = std::env::temp_dir().join(format!("ragcore-lock-symlink-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let victim = dir.join("victim.txt");
    fs::write(&victim, "secret").unwrap();
    let link = dir.join("ragcore-ingest-symlink-test.lock");
    symlink(&victim, &link).unwrap();

    let metadata = fs::symlink_metadata(&link).unwrap();
    let err = validate_lock_metadata(&metadata, current_uid()).unwrap_err();
    assert!(err.contains("symbolic link"), "err: {err}");

    let err = read_lock_file(&link).unwrap_err();
    assert!(err.to_string().contains("symbolic link"), "err: {err}");

    let _ = fs::remove_dir_all(&dir);
}

/// 通常ファイル以外と他ユーザー所有のファイルはロックとして読まない。
#[test]
fn lock_validation_rejects_non_regular_file_and_foreign_owner() {
    let dir = std::env::temp_dir().join(format!("ragcore-lock-validate-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let file = dir.join("owned.lock");
    fs::write(&file, "pid=1\n").unwrap();
    let metadata = fs::symlink_metadata(&file).unwrap();
    assert!(validate_lock_metadata(&metadata, current_uid()).is_ok());

    #[cfg(unix)]
    {
        let uid = current_uid().expect("unix has a uid");
        let foreign = if uid == u32::MAX { uid - 1 } else { uid + 1 };
        let err = validate_lock_metadata(&metadata, Some(foreign)).unwrap_err();
        assert!(err.contains("owned by uid"), "err: {err}");
    }

    // FIFO 等は open で停止しうるため、非通常ファイルは open 前に拒否する。
    let subdir = dir.join("not-a-file.lock");
    fs::create_dir(&subdir).unwrap();
    let metadata = fs::symlink_metadata(&subdir).unwrap();
    let err = validate_lock_metadata(&metadata, current_uid()).unwrap_err();
    assert!(err.contains("not a regular file"), "err: {err}");

    let _ = fs::remove_dir_all(&dir);
}
