use crate::error::Error;
use crate::github::{Candidate, Ref};
use crate::state::Json;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The pick: the pull request, its pass number, and whether it is a retry.
#[derive(Debug, PartialEq)]
pub struct Pick {
    pub pr: String,
    pub pass: String,
    pub retry: bool,
}

/// The stack: each pull request's base, and the open pull request whose head it is.
struct Stack<'a> {
    base: HashMap<&'a str, &'a str>,
    head: HashMap<String, &'a str>,
}

/// The repository part of a pull request URL: everything before `/pull/`.
fn repo_part(url: &str) -> &str {
    url.rfind("/pull/").map_or(url, |i| &url[..i])
}

impl<'a> Stack<'a> {
    fn new(refs: &'a [Ref]) -> Self {
        let mut base = HashMap::new();
        let mut head = HashMap::new();
        for r in refs {
            base.insert(r.url.as_str(), r.base.as_str());
            if !r.cross {
                head.insert(format!("{} {}", repo_part(&r.url), r.head), r.url.as_str());
            }
        }
        Stack { base, head }
    }

    fn parent(&self, url: &str) -> Option<&'a str> {
        let base = self.base.get(url)?;
        self.head
            .get(&format!("{} {}", repo_part(url), base))
            .copied()
    }

    /// Open ancestors of a pull request. The walk stops after 50 steps.
    fn depth(&self, url: &str) -> usize {
        let mut count = 1;
        let mut cur: &str = url;
        while count < 50 {
            match self.parent(cur) {
                Some(p) => {
                    count += 1;
                    cur = p;
                }
                None => break,
            }
        }
        count - 1
    }
}

struct Ranked {
    pick: Pick,
    rank: i32,
}

/// Choose the next pull request to handle, or `None` when none is left.
/// `ready` holds the merge-ready pull requests (task `merge`).
pub fn next(
    candidates: &[Candidate],
    state: &Json,
    file: &Path,
    at: &Json,
    ready: &HashSet<String>,
    refs: &[Ref],
) -> Result<Option<Pick>, Error> {
    let stack = Stack::new(refs);
    let mut ranked: Vec<Ranked> = Vec::new();

    for c in candidates {
        let url = c.url.as_str();
        let entry = match state.get(url) {
            None | Some(Value::Null) => {
                ranked.push(Ranked {
                    pick: Pick {
                        pr: url.into(),
                        pass: "1".into(),
                        retry: false,
                    },
                    rank: 1,
                });
                continue;
            }
            Some(v) => v.as_str().ok_or_else(|| Error::NotString {
                url: url.to_string(),
                file: file.to_path_buf(),
            })?,
        };

        if let Some(n) = entry.strip_prefix("reviewed:") {
            let n: u64 = n.parse().map_err(|source| Error::BadPass {
                url: url.to_string(),
                file: file.to_path_buf(),
                entry: entry.to_string(),
                source,
            })?;
            let rank = if ready.contains(url) {
                -1
            } else {
                match at.get(url).and_then(Value::as_str) {
                    Some(t) if c.updated.as_str() <= t => 3,
                    _ => 0,
                }
            };
            ranked.push(Ranked {
                pick: Pick {
                    pr: url.into(),
                    pass: (n + 1).to_string(),
                    retry: false,
                },
                rank,
            });
        } else if let Some(pass) = entry.strip_prefix("waiting:") {
            // The parent is still open, so this child waits.
            if stack.depth(url) == 0 {
                ranked.push(Ranked {
                    pick: Pick {
                        pr: url.into(),
                        pass: pass.into(),
                        retry: false,
                    },
                    rank: 1,
                });
            }
        } else if let Some(pass) = entry.strip_prefix("started:") {
            ranked.push(Ranked {
                pick: Pick {
                    pr: url.into(),
                    pass: pass.into(),
                    retry: true,
                },
                rank: 2,
            });
        }
    }

    ranked.sort_by_key(|r| (r.rank, stack.depth(&r.pick.pr)));
    Ok(ranked.into_iter().next().map(|r| r.pick))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cand(url: &str, updated: &str) -> Candidate {
        Candidate {
            url: url.into(),
            updated: updated.into(),
        }
    }

    fn map(v: Value) -> Json {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn new_pull_request_comes_before_stuck_one() {
        let cands = [
            cand("https://github.com/o/r/pull/1", "t1"),
            cand("https://github.com/o/r/pull/2", "t1"),
        ];
        let state = map(json!({"https://github.com/o/r/pull/1": "started:1"}));
        let pick = next(
            &cands,
            &state,
            Path::new("/s"),
            &Json::new(),
            &HashSet::new(),
            &[],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            pick,
            Pick {
                pr: "https://github.com/o/r/pull/2".into(),
                pass: "1".into(),
                retry: false
            }
        );
    }

    #[test]
    fn parent_comes_before_child() {
        let refs = [
            Ref {
                url: "https://github.com/o/r/pull/1".into(),
                base: "main".into(),
                head: "a".into(),
                cross: false,
            },
            Ref {
                url: "https://github.com/o/r/pull/2".into(),
                base: "a".into(),
                head: "b".into(),
                cross: false,
            },
        ];
        let cands = [
            cand("https://github.com/o/r/pull/2", "t1"),
            cand("https://github.com/o/r/pull/1", "t1"),
        ];
        let pick = next(
            &cands,
            &Json::new(),
            Path::new("/s"),
            &Json::new(),
            &HashSet::new(),
            &refs,
        )
        .unwrap()
        .unwrap();
        assert_eq!(pick.pr, "https://github.com/o/r/pull/1");
    }

    #[test]
    fn merge_ready_review_comes_first() {
        let cands = [
            cand("https://github.com/o/r/pull/1", "t1"),
            cand("https://github.com/o/r/pull/2", "t1"),
        ];
        let state = map(json!({
            "https://github.com/o/r/pull/1": "reviewed:1",
            "https://github.com/o/r/pull/2": "reviewed:1",
        }));
        let ready: HashSet<String> = ["https://github.com/o/r/pull/2".to_string()].into();
        let at = map(
            json!({"https://github.com/o/r/pull/1": "t9", "https://github.com/o/r/pull/2": "t9"}),
        );
        let pick = next(&cands, &state, Path::new("/s"), &at, &ready, &[])
            .unwrap()
            .unwrap();
        assert_eq!(
            pick,
            Pick {
                pr: "https://github.com/o/r/pull/2".into(),
                pass: "2".into(),
                retry: false
            }
        );
    }
}
