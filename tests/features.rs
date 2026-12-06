//! The 0.2 surface: tags, deadlines, parking, sorting and the two automations
//! that had never actually run in a month of real use.
//!
//! The tests are grouped by the finding they close, because each of these came
//! from watching the tool being used rather than from a design document:
//! `--sort` existed nowhere, `scan` never fired, and 47% of closures were manual.

mod common;

use common::*;

fn seeded(name: &str) -> std::path::PathBuf {
    let dir = repo(name);
    write(&dir, "src.rs", "fn main() {}\n");
    git_ok(&dir, &["add", "-A"]);
    git_ok(&dir, &["commit", "-qm", "init"]);
    dir
}

// ---------------------------------------------------------------------------
// tags
// ---------------------------------------------------------------------------

#[test]
fn a_tag_can_be_filed_filtered_and_taken_off_again() {
    let dir = seeded("feat-tags");
    comtai_ok(
        &dir,
        &[
            "add",
            "wire the cache",
            "-t",
            "area:auth",
            "-t",
            "priority:p1",
        ],
    );
    comtai_ok(&dir, &["add", "something else", "-t", "area:ui"]);

    let all = comtai_json(&dir, &["ls", "--all"]);
    assert_eq!(
        all[0]["tags"],
        serde_json::json!(["area:auth", "priority:p1"])
    );

    // `-t area` matches the name, `-t area:auth` matches the value.
    let by_name = comtai_json(&dir, &["ls", "-t", "area"]);
    assert_eq!(by_name.as_array().unwrap().len(), 2);
    let by_value = comtai_json(&dir, &["ls", "-t", "area:auth"]);
    assert_eq!(by_value.as_array().unwrap().len(), 1);
    assert_eq!(by_value[0]["title"], "wire the cache");

    // Editing replaces the set; untagging removes one and keeps the rest.
    comtai_ok(&dir, &["edit", "1", "--tag", "area:auth"]);
    assert_eq!(
        comtai_json(&dir, &["ls", "--all"])[0]["tags"],
        serde_json::json!(["area:auth"]),
        "--tag replaces, so p1 does not linger"
    );

    comtai_ok(&dir, &["edit", "1", "--untag", "area:auth"]);
    assert!(
        comtai_json(&dir, &["ls", "--all"])[0].get("tags").is_none(),
        "the last tag can be removed, and an empty set is omitted from the file"
    );
    cleanup(&dir);
}

#[test]
fn a_deadline_parses_from_the_shapes_people_type() {
    let dir = seeded("feat-due");
    comtai_ok(&dir, &["add", "an ISO date", "--due", "2026-12-20"]);
    comtai_ok(&dir, &["add", "an offset", "--due", "+3d"]);
    comtai_ok(&dir, &["add", "tomorrow", "--due", "tomorrow"]);

    let tasks = all_tasks(&dir);
    assert_eq!(task_titled(&tasks, "an ISO date")["due"], "2026-12-20");
    for title in ["an offset", "tomorrow"] {
        assert!(
            task_titled(&tasks, title)["due"].is_string(),
            "{title} must have parsed to a date"
        );
    }

    // Nonsense is refused with something a person can act on.
    let out = comtai(&dir, &["add", "bad deadline", "--due", "next tuesday-ish"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("2026-12-20"),
        "must show the accepted shape: {err}"
    );

    // And a deadline can be cleared again.
    comtai_ok(&dir, &["edit", "1", "--clear-due"]);
    assert!(
        all_tasks(&dir)
            .iter()
            .find(|t| t["id"] == 1)
            .unwrap()
            .get("due")
            .is_none()
    );
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// parking
// ---------------------------------------------------------------------------

#[test]
fn parking_hides_a_task_without_finishing_it() {
    let dir = seeded("feat-park");
    comtai_ok(&dir, &["add", "someday: rewrite the parser"]);
    comtai_ok(&dir, &["add", "add the parser flag", "--parent", "1"]);
    comtai_ok(&dir, &["park", "1"]);

    assert!(
        comtai_json(&dir, &["ls"]).as_array().unwrap().is_empty(),
        "parked work leaves the default view"
    );
    let parked = comtai_json(&dir, &["ls", "--parked"]);
    let rows = parked.as_array().unwrap();
    assert_eq!(
        rows.len(),
        2,
        "the parent and, nested under it, the subtask"
    );
    assert_eq!(rows[0]["state"], "parked");
    assert_eq!(rows[0]["depth"], 0);
    assert_eq!(rows[1]["depth"], 1, "and the subtree comes with it");

    let all = comtai_json(&dir, &["ls", "--all", "--parked"]);
    let subtask = all
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == 2)
        .unwrap();
    assert_eq!(
        subtask["state"], "parked",
        "parking a parent parks what hangs under it"
    );

    // Reopening the parent does not drag the child back: same rule as `done`.
    comtai_ok(&dir, &["unpark", "1"]);
    let after = comtai_json(&dir, &["ls", "--all", "--parked"]);
    let child = after
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == 2)
        .unwrap();
    assert_eq!(child["state"], "parked", "unpark does not cascade");
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// duplicates
// ---------------------------------------------------------------------------

#[test]
fn filing_the_same_task_twice_warns_but_still_files_it() {
    let dir = seeded("feat-dupe");
    comtai_ok(&dir, &["add", "Fix:  the RETRY loop"]);

    let out = comtai(&dir, &["add", "fix the retry loop"]);
    assert!(out.status.success(), "a warning is not a refusal");
    let warn = String::from_utf8_lossy(&out.stderr);
    assert!(
        warn.contains("#1"),
        "the warning names the existing task: {warn}"
    );

    assert_eq!(
        all_tasks(&dir).len(),
        2,
        "the task the human asked for is still filed — comtai does not overrule you"
    );

    // --json is untouched by the warning: it belongs on stderr.
    let json = comtai_json(&dir, &["add", "fix the retry loop"]);
    assert_eq!(json["id"], 3);
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// sorting
// ---------------------------------------------------------------------------

#[test]
fn a_declared_ordered_tag_beats_the_alphabet() {
    let dir = seeded("feat-sort");
    std::fs::create_dir_all(dir.join(".comtai")).unwrap();
    std::fs::write(
        dir.join(".comtai/config.toml"),
        "[tags.priority]\nkind = \"ordered\"\nvalues = [\"p0\", \"p1\", \"p2\"]\n",
    )
    .unwrap();

    comtai_ok(&dir, &["add", "low", "-t", "priority:p2"]);
    comtai_ok(&dir, &["add", "high", "-t", "priority:p0"]);
    comtai_ok(&dir, &["add", "no priority at all"]);

    let sorted = comtai_json(&dir, &["ls", "--sort", "tag:priority"]);
    let titles: Vec<&str> = sorted
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        vec!["high", "low", "no priority at all"],
        "p0 first, p2 next, and the untagged task last"
    );

    let reversed = comtai_json(&dir, &["ls", "--sort", "tag:priority", "--reverse"]);
    let titles: Vec<&str> = reversed
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        vec!["low", "high", "no priority at all"],
        "reversing the direction does not promote the missing value"
    );
    cleanup(&dir);
}

#[test]
fn a_named_sort_and_a_default_sort_are_the_same_thing() {
    let dir = seeded("feat-sort-named");
    std::fs::create_dir_all(dir.join(".comtai")).unwrap();
    let config = dir.join(".comtai/config.toml");
    std::fs::write(
        &config,
        "[sort.bydue]\nkeys = [\"due\"]\n\n[tags.score]\nkind = \"number\"\n",
    )
    .unwrap();

    comtai_ok(&dir, &["add", "later", "--due", "2026-12-20"]);
    comtai_ok(&dir, &["add", "sooner", "--due", "2026-12-01"]);

    let by_name = comtai_json(&dir, &["ls", "--sort", "bydue"]);
    assert_eq!(by_name[0]["title"], "sooner");

    // Compose keys inline, with no config entry at all.
    let inline = comtai_json(&dir, &["ls", "--sort", "tag:score,title"]);
    assert_eq!(inline.as_array().unwrap().len(), 2);

    // Making it the default changes a bare `comtai ls`, which is the point.
    std::fs::write(
        &config,
        "default-sort = \"bydue\"\n[sort.bydue]\nkeys = [\"due\"]\n",
    )
    .unwrap();
    let defaulted = comtai_json(&dir, &["ls"]);
    assert_eq!(
        defaulted[0]["title"], "sooner",
        "the config default applies"
    );
    cleanup(&dir);
}

#[test]
fn sorts_lists_what_can_be_sorted_by() {
    let dir = seeded("feat-sorts");
    let printed = comtai_ok(&dir, &["sorts"]);
    for key in ["created", "due", "tag:<name>"] {
        assert!(
            printed.contains(key),
            "`comtai sorts` must mention {key}: {printed}"
        );
    }

    let json = comtai_json(&dir, &["sorts"]);
    assert!(
        json["keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "state"),
        "and offer the same list to a caller: {json}"
    );
    cleanup(&dir);
}

#[test]
fn a_broken_config_is_reported_and_ignored_rather_than_fatal() {
    let dir = seeded("feat-sort-broken");
    comtai_ok(&dir, &["add", "still visible"]);
    std::fs::create_dir_all(dir.join(".comtai")).unwrap();
    std::fs::write(dir.join(".comtai/config.toml"), "[sort.oops\nkeys = \n").unwrap();

    let out = comtai(&dir, &["ls"]);
    assert!(
        out.status.success(),
        "a typo must not lock you out of your list"
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("still visible"),
        "the list still renders"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("config"),
        "and the typo is named: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// scan: prose is not source
// ---------------------------------------------------------------------------

#[test]
fn scan_skips_documents_and_all_files_brings_them_back() {
    let dir = seeded("feat-scan-docs");
    write(
        &dir,
        "notes/plan.md",
        "intro\n\n<!-- TODO(comtai): from a document -->\n",
    );
    write(&dir, "src/code.rs", "// TODO(comtai): from code\n");
    git_ok(&dir, &["add", "-A"]);
    git_ok(&dir, &["commit", "-qm", "both"]);

    comtai_ok(&dir, &["scan"]);
    let titles: Vec<String> = all_tasks(&dir)
        .iter()
        .map(|t| t["title"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        titles,
        vec!["from code"],
        "a document talking about a marker is not a task"
    );

    comtai_ok(&dir, &["scan", "--all-files"]);
    assert_eq!(all_tasks(&dir).len(), 2, "--all-files reads prose as asked");
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// the two automation loops, end to end
// ---------------------------------------------------------------------------

#[test]
fn the_installed_hook_closes_a_task_from_a_commit_without_being_asked() {
    // The finding this exists for: `comtai sync` was run by hand in only 47% of
    // closures, so half the audit trail was missing the commit that did the work.
    let dir = seeded("feat-hook-sync");
    comtai_ok(&dir, &["init"]);
    comtai_ok(&dir, &["add", "do the thing"]);
    git_ok(&dir, &["add", "-A"]);
    git_ok(&dir, &["commit", "-qm", "track the list"]);

    write(&dir, "src.rs", "fn main() { work(); }\n");
    git_ok(&dir, &["add", "-A"]);

    // The hook looks for `comtai` on PATH, exactly as it would on a real machine,
    // so the test has to put the binary under test there.
    let bin_dir = std::path::Path::new(COMTAI).parent().unwrap();
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = std::process::Command::new("git")
        .args(["commit", "-qm", "do the thing\n\ncloses comtai#1"])
        .current_dir(&dir)
        .env("PATH", path)
        .output()
        .expect("running git commit");
    assert!(
        out.status.success(),
        "the hook must not stop a commit: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let tasks = all_tasks(&dir);
    assert_eq!(
        task_titled(&tasks, "do the thing")["state"],
        "done",
        "the post-commit hook closed it"
    );
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// migration
// ---------------------------------------------------------------------------

#[test]
fn a_version_1_file_is_read_and_rewritten_as_version_2() {
    let dir = seeded("feat-migrate");
    comtai_ok(&dir, &["add", "an old task"]);

    // Rewrite the file as a 0.1 store: no tags, no due, version 1.
    let path = dir.join(".comtai/tasks.json");
    let raw = std::fs::read_to_string(&path).unwrap();
    let mut data: serde_json::Value = serde_json::from_str(&raw).unwrap();
    data["version"] = serde_json::json!(1);
    std::fs::write(&path, serde_json::to_string_pretty(&data).unwrap()).unwrap();

    let listed = comtai_json(&dir, &["ls"]);
    assert_eq!(listed[0]["title"], "an old task", "a v1 file still reads");

    let rewritten: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        rewritten["version"], 2,
        "and a read-only command still lands the migration on disk"
    );
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// cross-repo rollup
// ---------------------------------------------------------------------------

#[test]
fn everywhere_reads_every_repository_under_a_root() {
    let root = repo("feat-everywhere").parent().unwrap().to_path_buf();
    let a = seeded("feat-everywhere-a");
    let b = seeded("feat-everywhere-b");
    comtai_ok(&a, &["add", "from a"]);
    comtai_ok(&b, &["add", "from b"]);

    // Both live under the same temp root.
    assert_eq!(a.parent().unwrap(), root);

    let rolled = comtai_json(&a, &["ls", "--everywhere"]);
    let body = serde_json::to_string(&rolled).unwrap();
    assert!(body.contains("from a"), "the repo you are in: {body}");
    assert!(body.contains("from b"), "and its siblings: {body}");
    cleanup(&a);
    cleanup(&b);
}
