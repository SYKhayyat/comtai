//! `.comtai/config.toml` — the optional file that teaches comtai *your* ordering.
//!
//! The built-in sort keys are enough to get by (`state`, `due`, `created`, …).
//! What they cannot know is that your `score` tag holds numbers, that `p0` is
//! more urgent than `p1`, and that `severity` should order `low < med < high`
//! rather than alphabetically. That is all this file does: declare the *kind* of
//! a tag, and compose keys into a named sort.
//!
//! ```toml
//! default-sort = "ship"
//!
//! [sort.ship]
//! keys = ["state", "tag:priority", "due", "created"]
//!
//! [tags.priority]
//! kind = "ordered"
//! values = ["p0", "p1", "p2", "p3"]
//!
//! [tags.score]
//! kind = "number"
//! ```
//!
//! Nothing here is required, and nothing here is validated destructively: a
//! misspelled key is reported once on stderr and skipped, never a reason to
//! refuse to show you your own task list. That asymmetry is deliberate — the
//! cost of a bad config is a slightly wrong order, and the cost of a hard error
//! is a tool that will not start.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

/// File name inside `.comtai/`.
pub const FILE: &str = "config.toml";

/// How the values of a tag compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Plain text, compared case-insensitively. The default, because it is the
    /// only kind that cannot be wrong about a tag nobody declared.
    #[default]
    Text,
    /// Parsed as a number. `9` sorts before `10`, which is the entire point.
    Number,
    /// Ranked by position in `values`. Anything not listed sorts last.
    Ordered,
    /// `YYYY-MM-DD`. Sorts chronologically, which is not what the strings do.
    Date,
}

/// A declared tag: its kind, and for `ordered`, the rank of each value.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagSpec {
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub values: Vec<String>,
}

impl TagSpec {
    /// Rank of `value` under this spec, if it has one.
    pub fn rank(&self, value: &str) -> Option<usize> {
        self.values
            .iter()
            .position(|v| v.eq_ignore_ascii_case(value))
    }
}

/// One named sort: an ordered list of keys, optionally reversed.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SortSpec {
    pub keys: Vec<String>,
    #[serde(default)]
    pub reverse: bool,
}

/// What `comtai scan` should read.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanSpec {
    /// If set, only paths matching one of these globs are read. Takes
    /// precedence over `exclude` and over the default doc skip.
    #[serde(default)]
    pub include: Vec<String>,
    /// Paths never read. `*` stays inside a path segment, `**` crosses them.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Skip prose by default (`.md`, `.org`, `.txt`, …), because a document
    /// that *mentions* `TODO(comtai)` is not a task. Turn off to scan docs.
    #[serde(default = "yes")]
    pub skip_docs: bool,
}

impl Default for ScanSpec {
    fn default() -> Self {
        Self {
            include: Vec::new(),
            exclude: Vec::new(),
            skip_docs: true,
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Config {
    /// Sort applied by `comtai ls` when `--sort` is not given.
    #[serde(default)]
    pub default_sort: Option<String>,
    #[serde(default)]
    pub sort: BTreeMap<String, SortSpec>,
    #[serde(default)]
    pub tags: BTreeMap<String, TagSpec>,
    #[serde(default)]
    pub scan: ScanSpec,
    /// Directories `comtai ls --everywhere` walks looking for repositories.
    /// `~` expands to your home directory.
    #[serde(default)]
    pub roots: Vec<String>,
}

impl Config {
    /// Reads `<dir>/config.toml`, returning defaults plus a warning when the
    /// file exists but cannot be understood.
    ///
    /// A broken config never fails a command: you would be locked out of your
    /// own task list by a typo in an optional file.
    pub fn load(dir: &Path) -> (Self, Option<String>) {
        let path = dir.join(FILE);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return (Self::default(), None);
        };
        match toml::from_str::<Self>(&raw) {
            Ok(cfg) => (cfg, None),
            Err(e) => {
                let first = e.to_string();
                let line = first.lines().next().unwrap_or("").trim().to_string();
                (
                    Self::default(),
                    Some(format!(
                        "{} is not readable as config ({line})",
                        path.display()
                    )),
                )
            }
        }
    }

    pub fn tag(&self, name: &str) -> TagSpec {
        self.tags
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }
}

/// The config `comtai init` writes, as a starting point worth reading.
///
/// Everything is commented out: an active `default-sort` would change the order
/// of a list someone already has, and the file is documentation first.
pub const TEMPLATE: &str = r##"# .comtai/config.toml — optional. Delete this file and comtai behaves as before.
#
# Two things live here: how your tags compare, and named sorts built out of
# keys. Everything below is commented out; uncomment what you want.

# Sort used by `comtai ls` when you do not pass --sort.
# default-sort = "ship"

# A sort is an ordered list of keys, most significant first. Built-in keys:
#
#   id  created  updated  due  state  title  branch  file  actor
#   tag:<name>        any tag, compared by the kind declared below
#
# [sort.ship]
# keys = ["state", "tag:priority", "due", "created"]
#
# [sort.mine]
# keys = ["tag:score"]
# reverse = true
#
# A tag's kind decides how its values compare. Undeclared tags are text.
#
# [tags.priority]
# kind = "ordered"                 # ranked by position in values
# values = ["p0", "p1", "p2", "p3"]
#
# [tags.score]
# kind = "number"                  # 9 before 10
#
# [tags.review-by]
# kind = "date"                    # YYYY-MM-DD, chronologically
#
# [tags.area]
# kind = "text"                    # case-insensitive alphabetical
#
# What `comtai scan` reads. Prose is skipped by default, because a document that
# talks about a TODO(comtai) marker is not itself a task.
#
# [scan]
# skip-docs = true
# include = ["src/**"]
# exclude = ["vendor/**", "**/generated/*.rs"]
#
# Where `comtai ls --everywhere` looks for repositories.
#
# roots = ["~/projects", "~/ink-land"]
"##;

/// Expands a leading `~` so `roots = ["~/projects"]` means what it looks like.
pub fn expand_home(p: &str) -> std::path::PathBuf {
    if let Some(rest) = p.strip_prefix("~/")
        && let Some(home) = home_dir()
    {
        return home.join(rest);
    }
    std::path::PathBuf::from(p)
}

/// Your home directory, on the platform you are actually on.
///
/// `HOME` is the Unix answer and simply absent on Windows, where the same
/// directory is `USERPROFILE` — so a config saying `roots = ["~/projects"]`
/// silently expanded to a literal `~` on Windows, and only did so where nobody
/// was looking. `home_dir` knows both.
fn home_dir() -> Option<std::path::PathBuf> {
    #[allow(deprecated)] // un-deprecated in 1.86; the replacement is the same call
    std::env::home_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, body: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(FILE), body).unwrap();
    }

    #[test]
    fn a_missing_file_is_not_an_error_and_changes_nothing() {
        let dir = std::env::temp_dir().join("comtai-cfg-missing");
        let _ = std::fs::remove_dir_all(&dir);
        let (cfg, warn) = Config::load(&dir);
        assert!(warn.is_none());
        assert!(cfg.default_sort.is_none());
        assert!(cfg.scan.skip_docs, "docs are skipped without any config");
    }

    #[test]
    fn a_broken_file_warns_but_still_loads_defaults() {
        let dir = std::env::temp_dir().join("comtai-cfg-broken");
        let _ = std::fs::remove_dir_all(&dir);
        write(&dir, "default-sort = \n[sort.oops\n");
        let (cfg, warn) = Config::load(&dir);
        assert!(warn.is_some(), "a broken config must say so");
        assert!(cfg.sort.is_empty());
    }

    #[test]
    fn ordered_tags_rank_by_declared_position() {
        let dir = std::env::temp_dir().join("comtai-cfg-ordered");
        let _ = std::fs::remove_dir_all(&dir);
        write(
            &dir,
            "[tags.priority]\nkind = \"ordered\"\nvalues = [\"p0\", \"p1\", \"p2\"]\n",
        );
        let (cfg, warn) = Config::load(&dir);
        assert!(warn.is_none());
        let spec = cfg.tag("priority");
        assert_eq!(spec.kind, Kind::Ordered);
        assert_eq!(spec.rank("P0"), Some(0));
        assert_eq!(spec.rank("p2"), Some(2));
        assert_eq!(spec.rank("p9"), None);
    }

    #[test]
    fn tag_lookup_ignores_case_so_the_cli_and_the_file_can_disagree() {
        let dir = std::env::temp_dir().join("comtai-cfg-case");
        let _ = std::fs::remove_dir_all(&dir);
        write(&dir, "[tags.Priority]\nkind = \"number\"\n");
        let (cfg, _) = Config::load(&dir);
        assert_eq!(cfg.tag("priority").kind, Kind::Number);
    }

    #[test]
    fn the_template_parses_after_the_comments_are_removed() {
        // The template ships commented out, so the risk is that it is not valid
        // TOML *uncommented* — which nobody notices until they follow it.
        let live: String = TEMPLATE
            .lines()
            .filter(|l| {
                let t = l.trim_start();
                t.starts_with("[")
                    || t.starts_with("default-sort")
                    || t.starts_with("roots")
                    || t.starts_with("skip-docs")
                    || t.starts_with("include")
                    || t.starts_with("exclude")
                    || l.trim().starts_with("keys")
                    || t.starts_with("kind")
                    || t.starts_with("values")
                    || t.starts_with("reverse")
            })
            .map(|l| l.trim_start_matches("# ").trim_start_matches('#'))
            .collect::<Vec<_>>()
            .join("\n");
        toml::from_str::<Config>(&live).expect("the template must be valid once uncommented");
    }

    #[test]
    fn home_expansion_leaves_ordinary_paths_alone() {
        assert_eq!(expand_home("/tmp/x"), std::path::PathBuf::from("/tmp/x"));
        // An absolute path with no tilde comes back untouched on every platform,
        // Windows included — which is the assertion that used to fail here.
        assert_eq!(
            expand_home(r"C:\projects"),
            std::path::PathBuf::from(r"C:\projects")
        );
    }

    #[test]
    fn a_tilde_means_the_home_directory_wherever_that_is() {
        // Windows has no `HOME`, which is exactly how this went wrong: the
        // expansion quietly did nothing there, so `roots = ["~/projects"]`
        // pointed at a literal directory named `~`. Ask the platform instead of
        // assuming, and use the same source in the test as in the code — an
        // oracle of my own assumptions would have passed.
        let Some(home) = super::home_dir() else {
            return; // a build with no home directory has nothing to assert
        };
        assert_eq!(expand_home("~/p"), home.join("p"));
        // A bare `~` is left alone on purpose: it is not the shape this
        // expands, and guessing would be worse than doing nothing.
        assert_eq!(expand_home("~"), std::path::PathBuf::from("~"));
    }
}
