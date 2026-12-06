//! `comtai share` / `comtai unshare` — whether the task list travels.
//!
//! Sharing is the default: a list nobody else can see cannot be the list your
//! agent writes to or the one your other machine pulls. `comtai unshare` (or
//! `comtai init --local`) is the opt-out, for anyone who would rather keep tasks
//! out of pull requests. The assertion that matters most is the last one: a clone
//! must see the list.

mod common;

use common::*;

#[test]
fn a_shared_list_survives_a_clone() {
    let origin = repo("share-clone");
    write(&origin, "code.txt", "hello\n");
    git_ok(&origin, &["add", "-A"]);
    git_ok(&origin, &["commit", "-qm", "init"]);

    comtai_ok(&origin, &["add", "scoped to main"]);
    comtai_ok(&origin, &["add", "visible everywhere", "--repo"]);

    assert_eq!(
        comtai_json(&origin, &["path"])["shared"],
        true,
        "a new list is shared by default, so it can travel at all"
    );
    assert!(
        origin.join(".comtai/.gitignore").exists(),
        "the journal and lock stay local even when the list is shared"
    );

    comtai_ok(&origin, &["share"]);

    git_ok(&origin, &["add", ".comtai"]);
    git_ok(&origin, &["commit", "-qm", "track the task list"]);
    assert_eq!(comtai_json(&origin, &["path"])["shared"], true);

    // The whole point of the feature.
    let clone = origin.with_extension("clone");
    std::fs::remove_dir_all(&clone).ok();
    git_ok(
        origin.parent().unwrap(),
        &[
            "clone",
            "--quiet",
            origin.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );

    let mut travelled = titles(&clone);
    travelled.sort();
    assert_eq!(
        travelled,
        vec!["scoped to main", "visible everywhere"],
        "a shared list must arrive with the clone"
    );

    cleanup(&origin);
    cleanup(&clone);
}

#[test]
fn the_journal_stays_local_when_the_list_is_shared() {
    // Sharing the append-only journal would conflict on every pull, so it is
    // deliberately excluded. Losing that would make sharing unusable rather
    // than merely imperfect.
    let dir = repo("share-journal");
    comtai_ok(&dir, &["add", "something"]);
    comtai_ok(&dir, &["share"]);
    git_ok(&dir, &["add", ".comtai"]);

    let staged = String::from_utf8_lossy(&git(&dir, &["diff", "--cached", "--name-only"]).stdout)
        .into_owned();
    assert!(
        staged.contains(".comtai/tasks.json"),
        "the list itself must be staged; got:\n{staged}"
    );
    assert!(
        !staged.contains("log.jsonl"),
        "the journal must not be; got:\n{staged}"
    );
    cleanup(&dir);
}

#[test]
fn adding_a_task_in_a_clone_does_not_silently_re_exclude_the_list() {
    // save() adds the exclude entry when it creates .comtai/ for the first time.
    // In a clone that directory arrives with the checkout, so the entry must
    // never be written — otherwise the first `comtai add` after cloning would
    // quietly unshare the list the project had decided to share.
    let origin = repo("share-reexclude");
    comtai_ok(&origin, &["add", "from origin"]);
    comtai_ok(&origin, &["share"]);
    git_ok(&origin, &["add", ".comtai"]);
    git_ok(&origin, &["commit", "-qm", "track"]);

    let clone = origin.with_extension("clone");
    std::fs::remove_dir_all(&clone).ok();
    git_ok(
        origin.parent().unwrap(),
        &[
            "clone",
            "--quiet",
            origin.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );

    comtai_ok(&clone, &["add", "filed in the clone"]);

    let exclude = std::fs::read_to_string(clone.join(".git/info/exclude")).unwrap_or_default();
    assert!(
        !exclude.contains(".comtai"),
        "a write in a clone must leave the list shared; exclude was:\n{exclude}"
    );
    assert_eq!(comtai_json(&clone, &["path"])["shared"], true);

    cleanup(&origin);
    cleanup(&clone);
}

#[test]
fn unshare_puts_the_exclude_back_and_share_can_undo_it_again() {
    let dir = repo("share-roundtrip");
    comtai_ok(&dir, &["add", "a task"]);

    let exclude = dir.join(".git/info/exclude");
    assert!(
        !std::fs::read_to_string(&exclude)
            .unwrap_or_default()
            .contains(".comtai/"),
        "shared is the default, so nothing is excluded"
    );

    comtai_ok(&dir, &["unshare"]);
    assert!(
        std::fs::read_to_string(&exclude)
            .unwrap_or_default()
            .contains(".comtai/"),
        "unshare must write the exclusion"
    );

    comtai_ok(&dir, &["share"]);
    assert!(
        !std::fs::read_to_string(&exclude)
            .unwrap_or_default()
            .contains(".comtai/"),
        "share must lift the exclusion again"
    );

    // And round-tripping must not have eaten anyone else's patterns.
    comtai_ok(&dir, &["unshare"]);
    cleanup(&dir);
}

#[test]
fn init_local_is_the_documented_way_to_keep_a_list_off_git() {
    // The opt-out exists because a tracked list is a normal tracked file: it is
    // committed with the work it describes, and a dirty one blocks `git switch`.
    let dir = repo("share-init-local");
    comtai_ok(&dir, &["init", "--local"]);

    let exclude = std::fs::read_to_string(dir.join(".git/info/exclude")).unwrap_or_default();
    assert!(exclude.contains(".comtai/"), "init --local must exclude it");
    assert_eq!(comtai_json(&dir, &["path"])["shared"], false);
    cleanup(&dir);
}

#[test]
fn init_installs_the_post_commit_hook_and_no_hook_declines() {
    let dir = repo("share-init-hook");
    comtai_ok(&dir, &["init"]);
    let hook = dir.join(".git/hooks/post-commit");
    let body = std::fs::read_to_string(&hook).expect("init must install the hook");
    assert!(
        body.contains("comtai sync"),
        "the hook runs sync:
{body}"
    );
    assert!(
        body.contains("comtai scan"),
        "and scan:
{body}"
    );
    assert!(body.contains("exit 0"), "and never blocks a commit");

    let other = repo("share-init-no-hook");
    comtai_ok(&other, &["init", "--no-hook"]);
    assert!(
        !other.join(".git/hooks/post-commit").exists(),
        "--no-hook must not install one"
    );
    cleanup(&dir);
    cleanup(&other);
}

#[test]
fn installing_the_hook_does_not_lose_the_one_that_was_there() {
    // Silently disabling somebody's deploy hook is the failure mode worth a test.
    let dir = repo("share-hook-preserve");
    let hooks = dir.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(hooks.join("post-commit"), "#!/bin/sh\necho mine\n").unwrap();

    let reported = comtai_json(&dir, &["hook", "install"]);
    assert_eq!(reported["displaced_existing"], true);
    let backup = std::fs::read_to_string(hooks.join("post-commit.pre-comtai")).unwrap();
    assert!(backup.contains("echo mine"), "the old hook must survive");

    let ours = std::fs::read_to_string(hooks.join("post-commit")).unwrap();
    assert!(
        ours.contains("post-commit.pre-comtai"),
        "and must still be called:\n{ours}"
    );

    comtai_ok(&dir, &["hook", "uninstall"]);
    let restored = std::fs::read_to_string(hooks.join("post-commit")).unwrap();
    assert!(restored.contains("echo mine"), "uninstall puts it back");
    cleanup(&dir);
}

#[test]
fn unexclude_leaves_other_peoples_patterns_alone() {
    let dir = repo("share-preserve");
    let exclude = dir.join(".git/info/exclude");
    std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    std::fs::write(&exclude, "# mine\nscratch/\n*.local\n").unwrap();

    comtai_ok(&dir, &["add", "a task"]); // writes comtai's own entry
    comtai_ok(&dir, &["share"]); // and takes it back out

    let after = std::fs::read_to_string(&exclude).unwrap();
    assert!(after.contains("scratch/"), "lost a pattern:\n{after}");
    assert!(after.contains("*.local"), "lost a pattern:\n{after}");
    assert!(after.contains("# mine"), "lost a comment:\n{after}");
    assert!(!after.contains(".comtai"), "kept our own:\n{after}");
    cleanup(&dir);
}

#[test]
fn share_reports_a_project_gitignore_it_cannot_override() {
    // comtai only writes info/exclude. A committed .gitignore listing .comtai/ is the
    // project's decision, and share has to say so rather than appearing to work.
    let dir = repo("share-blocked");
    write(&dir, ".gitignore", "/target\n.comtai/\n");
    git_ok(&dir, &["add", "-A"]);
    git_ok(&dir, &["commit", "-qm", "ignore comtai"]);
    comtai_ok(&dir, &["add", "a task"]);

    let reported = comtai_json(&dir, &["share"]);
    assert_eq!(
        reported["blocked_by"], ".gitignore",
        "share must name the file that is still ignoring the list"
    );
    assert_eq!(reported["shared"], false);
    cleanup(&dir);
}
