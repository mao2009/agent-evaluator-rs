use std::process::Command;
use tempfile::TempDir;

#[test]
fn name_status_z_is_parsed_pairwise() {
    let dir = TempDir::new().unwrap();
    let repo = dir.path();
    let run = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/a.c"), "a\n").unwrap();
    run(&["init", "-q"]);
    run(&["config", "user.name", "t"]);
    run(&["config", "user.email", "t@e"]);
    run(&["add", "."]);
    run(&["commit", "-qm", "one"]);
    std::fs::write(repo.join("src/a.c"), "b\n").unwrap();
    run(&["commit", "-qam", "two"]);
    let base = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD~1"])
            .current_dir(repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    let head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();

    let gc = agent_evaluator_core::git::collect(
        repo,
        Some(&base),
        Some(&head),
        &agent_evaluator_core::limits::Limits::default(),
        30,
    )
    .unwrap();
    assert_eq!(gc.changed_files.len(), 1);
    assert_eq!(gc.changed_files[0].path, "src/a.c");
    assert_eq!(gc.changed_files[0].status, "M");
}

#[test]
fn name_status_z_handles_rename_and_multiple_files() {
    let dir = TempDir::new().unwrap();
    let repo = dir.path();
    let run = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    run(&["init", "-q"]);
    run(&["config", "user.name", "t"]);
    run(&["config", "user.email", "t@e"]);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/old.c"), "hello\n").unwrap();
    std::fs::write(repo.join("src/keep.c"), "keep\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-qm", "one"]);

    // rename old.c -> new.c, modify keep.c, add add.c
    std::fs::rename(repo.join("src/old.c"), repo.join("src/new.c")).unwrap();
    std::fs::write(repo.join("src/keep.c"), "keep2\n").unwrap();
    std::fs::write(repo.join("src/add.c"), "add\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-qm", "two"]);

    let base = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD~1"])
            .current_dir(repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    let head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();

    let gc = agent_evaluator_core::git::collect(
        repo,
        Some(&base),
        Some(&head),
        &agent_evaluator_core::limits::Limits::default(),
        30,
    )
    .unwrap();

    let mut paths: Vec<(String, String)> = gc
        .changed_files
        .iter()
        .map(|f| (f.status.clone(), f.path.clone()))
        .collect();
    paths.sort();
    // Expect: A src/add.c, M src/keep.c, R... src/new.c
    assert!(paths.iter().any(|(s, p)| s == "A" && p == "src/add.c"));
    assert!(paths.iter().any(|(s, p)| s == "M" && p == "src/keep.c"));
    assert!(paths
        .iter()
        .any(|(s, p)| s.starts_with('R') && p == "src/new.c"));
    // No mangled single-letter paths
    assert!(!paths.iter().any(|(_, p)| p == "M" || p == "A" || p == "R"));
}

#[test]
fn collect_respects_configured_timeout_for_all_git_commands() {
    // Smoke test: very small but positive timeout still works for a normal local repo.
    let dir = TempDir::new().unwrap();
    let repo = dir.path();
    let run = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    run(&["init", "-q"]);
    run(&["config", "user.name", "t"]);
    run(&["config", "user.email", "t@e"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-qm", "one"]);
    let head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    let gc = agent_evaluator_core::git::collect(
        repo,
        None,
        Some(&head),
        &agent_evaluator_core::limits::Limits::default(),
        5,
    )
    .unwrap();
    assert_eq!(gc.head_sha, head);
}
