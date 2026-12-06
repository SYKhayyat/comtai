//! Ordering.
//!
//! Two rules, both learned from the alternative:
//!
//! 1. **Sort siblings, never the flattened rows.** The list is a tree, and a
//!    flat sort interleaves children between unrelated parents — the indentation
//!    then lies about what hangs off what. So the comparator orders each set of
//!    siblings and the tree is walked depth-first afterwards.
//! 2. **Undated and missing-last, always.** A task with no `due` is not "due
//!    immediately", and a task with no `priority` tag is not "more urgent than
//!    p0". Both sort last, in both directions, because a null is the absence of
//!    a value rather than an extreme one.
//!
//! The keys themselves are composed from strings (`tag:score`, `due`, `state`),
//! which is what makes `[sort.ship] keys = [...]` in `config.toml` a two-line
//! change instead of a code change.

use std::cmp::Ordering;

use anyhow::{Result, bail};

use crate::config::{Config, Kind};
use crate::store::Row;
use crate::task::Task;

/// Keys that need no configuration. Listed in `comtai sorts` and in the error
/// message for a typo, so this is the discoverability surface as well.
pub const BUILTIN_KEYS: &[&str] = &[
    "id", "created", "updated", "due", "state", "title", "branch", "file", "actor",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Id,
    Created,
    Updated,
    Due,
    State,
    Title,
    Branch,
    File,
    Actor,
    /// Any tag. Compared using the kind declared in `config.toml`.
    Tag(String),
}

impl Key {
    pub fn parse(spec: &str) -> Result<Self> {
        let s = spec.trim();
        let key = if let Some(name) = s.strip_prefix("tag:") {
            let name = name.trim();
            if name.is_empty() {
                bail!("`tag:` needs a name, as in `tag:priority`");
            }
            Key::Tag(name.to_string())
        } else {
            match s {
                "id" => Key::Id,
                "created" => Key::Created,
                "updated" | "age" => Key::Updated,
                "due" => Key::Due,
                "state" => Key::State,
                "title" => Key::Title,
                "branch" => Key::Branch,
                "file" | "location" => Key::File,
                "actor" => Key::Actor,
                other => bail!(
                    "unknown sort key {other:?}\n\
                     built-in keys: {}\n\
                     or a tag: `tag:<name>` (see `comtai sorts`)",
                    BUILTIN_KEYS.join(", ")
                ),
            }
        };
        Ok(key)
    }
}

/// A sort ready to run: which keys, in which direction.
#[derive(Debug, Clone)]
pub struct Sort {
    pub keys: Vec<Key>,
    pub reverse: bool,
    /// Where this came from, for `--json` and for the "sorted by" footer.
    pub name: Option<String>,
}

impl Sort {
    #[cfg(test)]
    pub fn keys_only(keys: Vec<Key>) -> Self {
        Self {
            keys,
            reverse: false,
            name: None,
        }
    }
}

/// Turns a `--sort` value into keys.
///
/// The value is either the name of a sort declared in `config.toml`, or a
/// comma-separated list of keys — so `--sort "state,tag:priority,due"` works in
/// any repo with no config file at all.
pub fn resolve(spec: &str, cfg: &Config, reverse: bool) -> Result<Sort> {
    let spec = spec.trim();
    if spec.is_empty() {
        bail!("--sort needs a name or a key");
    }

    if let Some((name, declared)) = cfg.sort.iter().find(|(k, _)| k.eq_ignore_ascii_case(spec)) {
        let keys = declared
            .keys
            .iter()
            .map(|k| Key::parse(k))
            .collect::<Result<Vec<_>>>()?;
        if keys.is_empty() {
            bail!("sort `{name}` in config.toml has no keys");
        }
        return Ok(Sort {
            keys,
            reverse: reverse ^ declared.reverse,
            name: Some(name.clone()),
        });
    }

    let keys = spec
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(Key::parse)
        .collect::<Result<Vec<_>>>()?;
    if keys.is_empty() {
        bail!("--sort {spec:?} names no keys");
    }
    Ok(Sort {
        keys,
        reverse,
        name: None,
    })
}

/// Sort by the configured default, if there is one.
pub fn default_for(cfg: &Config) -> Option<Result<Sort>> {
    cfg.default_sort
        .as_ref()
        .map(|name| resolve(name, cfg, false))
}

// ---------------------------------------------------------------------------
// values
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
enum Val {
    Missing,
    Num(f64),
    Time(i64),
    Text(String),
}

impl Val {
    fn rank(&self) -> u8 {
        match self {
            Val::Num(_) => 0,
            Val::Time(_) => 1,
            Val::Text(_) => 2,
            Val::Missing => 3,
        }
    }

    /// Compares two present values. Mixed kinds fall back to kind order, so a
    /// half-typed `score` tag can never make the sort non-total.
    fn cmp_present(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Val::Num(a), Val::Num(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Val::Time(a), Val::Time(b)) => a.cmp(b),
            (Val::Text(a), Val::Text(b)) => a.cmp(b),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

fn text(s: &str) -> Val {
    Val::Text(s.to_lowercase())
}

fn time(dt: chrono::DateTime<chrono::Utc>) -> Val {
    Val::Time(dt.timestamp())
}

/// The value of `key` for `task`, as it compares.
fn value(task: &Task, key: &Key, cfg: &Config) -> Val {
    match key {
        Key::Id => Val::Num(f64::from(task.id)),
        Key::Created => time(task.created),
        Key::Updated => time(task.updated),
        Key::State => Val::Num(f64::from(task.state.rank())),
        Key::Title => text(&task.title),
        Key::Branch => match &task.branch {
            Some(b) => text(b),
            None => text(""), // repo-wide tasks group together, ahead of branches
        },
        Key::File => match &task.location {
            Some(l) => text(&l.file),
            None => Val::Missing,
        },
        Key::Actor => match &task.actor {
            Some(a) => text(a),
            None => Val::Missing,
        },
        Key::Due => match task.due {
            Some(d) => Val::Time(
                d.and_hms_opt(0, 0, 0)
                    .expect("midnight exists")
                    .and_utc()
                    .timestamp(),
            ),
            None => Val::Missing,
        },
        Key::Tag(name) => {
            // First matching tag wins; a task carries one value per name.
            let Some(raw) = task.tags.iter().find(|t| {
                t.split(':')
                    .next()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            }) else {
                return Val::Missing;
            };
            // `priority:p1` and `p1` alike: the value is after the colon when
            // the tag was written in the `name:value` style.
            let value = raw.split_once(':').map(|(_, v)| v).unwrap_or(raw);
            match cfg.tag(name).kind {
                Kind::Number => value.trim().parse::<f64>().map_or(Val::Missing, Val::Num),
                Kind::Ordered => match cfg.tag(name).rank(value.trim()) {
                    Some(r) => Val::Num(r as f64),
                    None => Val::Missing,
                },
                Kind::Date => chrono::NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
                    .ok()
                    .map(|d| {
                        Val::Time(
                            d.and_hms_opt(0, 0, 0)
                                .expect("midnight exists")
                                .and_utc()
                                .timestamp(),
                        )
                    })
                    .unwrap_or(Val::Missing),
                Kind::Text => text(value.trim()),
            }
        }
    }
}

/// Compares two tasks under `sort`. Total: ids break every tie, so the output
/// is stable across runs and across machines.
fn compare(a: &Task, b: &Task, sort: &Sort, cfg: &Config) -> Ordering {
    for key in &sort.keys {
        let (va, vb) = (value(a, key, cfg), value(b, key, cfg));
        let ord = match (&va, &vb) {
            // A missing value is the absence of a value, not an extreme one:
            // last, whichever direction the sort runs.
            (Val::Missing, Val::Missing) => Ordering::Equal,
            (Val::Missing, _) => Ordering::Greater,
            (_, Val::Missing) => Ordering::Less,
            _ => {
                let ord = va.cmp_present(&vb);
                if sort.reverse { ord.reverse() } else { ord }
            }
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.id.cmp(&b.id)
}

/// Re-orders a tree of rows, sorting siblings and keeping every child under its
/// parent.
///
/// Takes ownership and rebuilds depth, because after a re-order the only correct
/// depths are the ones the new order produces.
pub fn sort_rows<'a>(rows: Vec<Row<'a>>, sort: &Sort, cfg: &Config) -> Vec<Row<'a>> {
    use std::collections::{HashMap, HashSet};

    let present: HashSet<u32> = rows.iter().map(|r| r.task.id).collect();

    let mut by_id: HashMap<u32, Row<'a>> = HashMap::new();
    let mut sibling_ids: HashMap<Option<u32>, Vec<u32>> = HashMap::new();
    for row in rows {
        // A task whose parent is not on screen is a root *here*; otherwise the
        // whole group would be unreachable from the walk below and those rows
        // would silently vanish from a listing that is meant to show them.
        let parent = row.task.parent.filter(|p| present.contains(p));
        sibling_ids.entry(parent).or_default().push(row.task.id);
        by_id.insert(row.task.id, row);
    }

    for ids in sibling_ids.values_mut() {
        ids.sort_by(|a, b| compare(by_id[a].task, by_id[b].task, sort, cfg));
    }

    // Depth-first, parents before children. The stack is filled in reverse so
    // popping yields siblings in the order we just sorted them into.
    let mut out = Vec::with_capacity(by_id.len());
    let mut stack: Vec<(u32, usize)> = sibling_ids
        .get(&None)
        .map(|ids| ids.iter().rev().map(|id| (*id, 0)).collect())
        .unwrap_or_default();

    while let Some((id, depth)) = stack.pop() {
        if let Some(kids) = sibling_ids.get(&Some(id)) {
            for kid in kids.iter().rev() {
                stack.push((*kid, depth + 1));
            }
        }
        if let Some(row) = by_id.remove(&id) {
            out.push(Row {
                task: row.task,
                depth,
                context: row.context,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Row;
    use crate::task::State;
    use chrono::{TimeZone, Utc};

    fn at(day: u32) -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, 0, 0, 0).unwrap()
    }

    fn task(id: u32, title: &str) -> Task {
        let mut t = Task::new(id, title, at(1));
        t.branch = Some("main".into());
        t
    }

    fn row(t: &Task, depth: usize) -> Row<'_> {
        Row {
            task: t,
            depth,
            context: false,
        }
    }

    fn order(rows: &[Row<'_>]) -> Vec<u32> {
        rows.iter().map(|r| r.task.id).collect()
    }

    fn cfg_with(body: &str) -> Config {
        toml::from_str::<Config>(body).expect("test config")
    }

    #[test]
    fn numbers_compare_as_numbers_not_strings() {
        // The whole reason `kind = "number"` exists: 9 must beat 10.
        let cfg = cfg_with("[tags.score]\nkind = \"number\"\n");
        let mut a = task(1, "nine");
        a.tags = vec!["score:9".into()];
        let mut b = task(2, "ten");
        b.tags = vec!["score:10".into()];
        let sort = Sort::keys_only(vec![Key::Tag("score".into())]);
        let out = sort_rows(vec![row(&b, 0), row(&a, 0)], &sort, &cfg);
        assert_eq!(order(&out), vec![1, 2]);
    }

    #[test]
    fn declared_order_beats_the_alphabet() {
        // p10 < p2 alphabetically, and p0 < p1 by declaration.
        let cfg =
            cfg_with("[tags.priority]\nkind = \"ordered\"\nvalues = [\"p0\", \"p1\", \"p2\"]\n");
        let mut a = task(1, "p2 task");
        a.tags = vec!["priority:p2".into()];
        let mut b = task(2, "p0 task");
        b.tags = vec!["priority:p0".into()];
        let sort = Sort::keys_only(vec![Key::Tag("priority".into())]);
        let out = sort_rows(vec![row(&a, 0), row(&b, 0)], &sort, &cfg);
        assert_eq!(order(&out), vec![2, 1]);
    }

    #[test]
    fn undated_tasks_sort_last_in_both_directions() {
        let cfg = Config::default();
        let mut a = task(1, "no deadline");
        let mut b = task(2, "due soon");
        let mut c = task(3, "due later");
        b.due = chrono::NaiveDate::from_ymd_opt(2026, 12, 10);
        c.due = chrono::NaiveDate::from_ymd_opt(2026, 12, 20);
        a.due = None;

        let keys = vec![Key::Due];
        let asc = sort_rows(
            vec![row(&a, 0), row(&c, 0), row(&b, 0)],
            &Sort::keys_only(keys.clone()),
            &cfg,
        );
        assert_eq!(order(&asc), vec![2, 3, 1], "earliest first, undated last");

        let desc = Sort {
            keys,
            reverse: true,
            name: None,
        };
        let out = sort_rows(vec![row(&a, 0), row(&c, 0), row(&b, 0)], &desc, &cfg);
        assert_eq!(
            order(&out),
            vec![3, 2, 1],
            "latest first, undated still last"
        );
    }

    #[test]
    fn a_sort_is_total_so_reruns_are_identical() {
        let cfg = Config::default();
        let a = task(9, "same");
        let b = task(3, "same");
        let sort = Sort::keys_only(vec![Key::Title]);
        let out = sort_rows(vec![row(&a, 0), row(&b, 0)], &sort, &cfg);
        assert_eq!(order(&out), vec![3, 9], "ties break on id, ascending");
    }

    #[test]
    fn children_stay_under_their_parent_and_inherit_reranked_depth() {
        let cfg = Config::default();
        let mut parent = task(1, "zebra parent");
        let mut kid_a = task(2, "apple");
        kid_a.parent = Some(1);
        let mut kid_z = task(3, "zulu");
        kid_z.parent = Some(1);
        let mut other = task(4, "aardvark");
        parent.state = State::Todo;
        other.state = State::Todo;

        let sort = Sort::keys_only(vec![Key::Title]);
        let out = sort_rows(
            vec![
                row(&parent, 0),
                row(&kid_a, 1),
                row(&kid_z, 1),
                row(&other, 0),
            ],
            &sort,
            &cfg,
        );
        assert_eq!(order(&out), vec![4, 1, 2, 3]);
        let depths: Vec<usize> = out.iter().map(|r| r.depth).collect();
        assert_eq!(
            depths,
            vec![0, 0, 1, 1],
            "the kids are re-indented under their parent"
        );
    }

    #[test]
    fn a_child_whose_parent_was_filtered_out_still_shows_up() {
        // `--state todo` can hide a parent whose child is in scope. The child
        // must be rendered as a root rather than disappearing.
        let cfg = Config::default();
        let mut parent = task(1, "parent");
        parent.state = State::Done;
        let mut kid = task(2, "kid");
        kid.parent = Some(1);

        let sort = Sort::keys_only(vec![Key::Id]);
        let out = sort_rows(vec![row(&kid, 1)], &sort, &cfg);
        assert_eq!(order(&out), vec![2]);
        assert_eq!(out[0].depth, 0);
    }

    #[test]
    fn resolve_prefers_a_configured_sort_then_falls_back_to_keys() {
        let cfg = cfg_with("[sort.ship]\nkeys = [\"state\", \"due\"]\n");
        let by_name = resolve("ship", &cfg, false).unwrap();
        assert_eq!(by_name.keys, vec![Key::State, Key::Due]);
        assert_eq!(by_name.name.as_deref(), Some("ship"));

        let by_keys = resolve("title,id", &cfg, false).unwrap();
        assert_eq!(by_keys.keys, vec![Key::Title, Key::Id]);
    }

    #[test]
    fn a_reverse_in_the_config_and_a_reverse_on_the_command_line_cancel_out() {
        let cfg = cfg_with("[sort.mine]\nkeys = [\"id\"]\nreverse = true\n");
        assert!(resolve("mine", &cfg, false).unwrap().reverse);
        assert!(!resolve("mine", &cfg, true).unwrap().reverse);
    }

    #[test]
    fn a_typo_names_the_keys_instead_of_just_failing() {
        let err = Key::parse("sttae").unwrap_err().to_string();
        assert!(err.contains("state"), "must list the real keys: {err}");
        assert!(err.contains("tag:<name>"), "must mention tags: {err}");
    }

    #[test]
    fn a_tag_written_without_a_colon_still_sorts() {
        // `--tag p1` and `--tag priority:p1` are both ordinary ways to write it.
        let cfg = cfg_with("[tags.priority]\nkind = \"ordered\"\nvalues = [\"p0\", \"p1\"]\n");
        let mut a = task(1, "bare");
        a.tags = vec!["p1".into()];
        let mut b = task(2, "prefixed");
        b.tags = vec!["priority:p0".into()];
        let sort = Sort::keys_only(vec![Key::Tag("priority".into())]);
        let out = sort_rows(vec![row(&a, 0), row(&b, 0)], &sort, &cfg);
        assert_eq!(order(&out), vec![2, 1], "prefixed p0 outranks a bare p1");
    }
}
