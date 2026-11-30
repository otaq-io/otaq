//! The commit a ticket's work stands at in each of its repos (tuq 122, 129, 116): what a submit, a check round, a
//! review and an approval record, repo by repo, on each of the ticket's `ticket_repos` rows (`review_head_sha`,
//! `approved_sha`) and on a round (`validations.heads_json`). A one-repo ticket's heads are one commit, the one it
//! always recorded.

use std::path::Path;

use serde_json::{Map, Value};

/// A ticket's commit in each repo it has one in, in its repos' order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Heads(Vec<RepoHead>);

/// The ticket's commit in one repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoHead {
    /// The repo's id (`ticket_repos.repo_id`).
    pub repo: String,
    pub sha: String,
}

impl Heads {
    pub fn new(heads: Vec<RepoHead>) -> Self {
        Self(heads)
    }

    /// A ticket's head in its one repo `repo`.
    pub fn one(repo: impl Into<String>, sha: impl Into<String>) -> Self {
        Self(vec![RepoHead {
            repo: repo.into(),
            sha: sha.into(),
        }])
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &RepoHead> {
        self.0.iter()
    }

    /// The commit in the repo `repo_id`, if it has one.
    pub fn of(&self, repo_id: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|h| h.repo == repo_id)
            .map(|h| h.sha.as_str())
    }

    /// The only commit when the heads are one repo's: what `validations.head_sha` and History's `head` hold, as
    /// before a ticket could have several repos. `None` with several (or none).
    pub fn single(&self) -> Option<&str> {
        match self.0.as_slice() {
            [only] => Some(only.sha.as_str()),
            _ => None,
        }
    }

    /// `{"<repo id>": "<sha>", …}`: `validations.heads_json`.
    pub fn to_json(&self) -> String {
        let map: Map<String, Value> = self
            .0
            .iter()
            .map(|h| (h.repo.clone(), Value::String(h.sha.clone())))
            .collect();
        Value::Object(map).to_string()
    }

    /// [`Self::to_json`] read back, in `order` (the ticket's repo ids, its repos' order); repos it doesn't list
    /// follow. `None` for anything that isn't such an object.
    pub fn from_json(json: &str, order: &[&str]) -> Option<Self> {
        let Value::Object(map) = serde_json::from_str::<Value>(json).ok()? else {
            return None;
        };
        let mut heads: Vec<RepoHead> = map
            .into_iter()
            .filter_map(|(repo, sha)| {
                Some(RepoHead {
                    repo,
                    sha: sha.as_str()?.to_owned(),
                })
            })
            .collect();
        heads.sort_by_key(|h| {
            order
                .iter()
                .position(|id| *id == h.repo)
                .unwrap_or(usize::MAX)
        });
        Some(Self(heads))
    }

    /// Puts the heads in a History payload: `head` for one repo, as always (the Files tab's stage tags read it), and
    /// `heads` (repo id → commit) for several.
    pub fn put_in(&self, payload: &mut Value) {
        match self.single() {
            Some(sha) => payload["head"] = Value::String(sha.to_owned()),
            None => {
                payload["heads"] = serde_json::from_str(&self.to_json()).unwrap_or(Value::Null);
            }
        }
    }
}

/// The other worktrees inside `at`, relative to it (`services/backend`): a home's worktree holds the room's other
/// repos (tuq 121), which are never the home's own files.
pub fn nested_within<'a>(at: &Path, others: impl IntoIterator<Item = &'a Path>) -> Vec<String> {
    others
        .into_iter()
        .filter(|other| *other != at)
        .filter_map(|other| other.strip_prefix(at).ok())
        .filter(|rel| !rel.as_os_str().is_empty())
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_go_through_json_in_the_tickets_repo_order() {
        let heads = Heads::new(vec![
            RepoHead {
                repo: "front".into(),
                sha: "b".into(),
            },
            RepoHead {
                repo: "back".into(),
                sha: "a".into(),
            },
        ]);
        let read = Heads::from_json(&heads.to_json(), &["back", "front"]).unwrap();
        assert_eq!(read.of("back"), Some("a"));
        assert_eq!(
            read.iter().map(|h| h.repo.as_str()).collect::<Vec<_>>(),
            ["back", "front"]
        );
        assert_eq!(read.single(), None);
        assert_eq!(Heads::one("r", "c").single(), Some("c"));
        assert_eq!(Heads::from_json("null", &[]), None);
    }

    #[test]
    fn a_history_payload_keeps_head_for_one_repo() {
        let mut one = serde_json::json!({});
        Heads::one("r", "c").put_in(&mut one);
        assert_eq!(one, serde_json::json!({"head": "c"}));
        let mut two = serde_json::json!({});
        Heads::new(vec![
            RepoHead {
                repo: "a".into(),
                sha: "1".into(),
            },
            RepoHead {
                repo: "b".into(),
                sha: "2".into(),
            },
        ])
        .put_in(&mut two);
        assert_eq!(two, serde_json::json!({"heads": {"a": "1", "b": "2"}}));
    }

    #[test]
    fn nested_worktrees_are_relative_to_the_home() {
        let home = Path::new("/rooms/SHOP/SHOP-1");
        let inside = Path::new("/rooms/SHOP/SHOP-1/services/api");
        let apart = Path::new("/wt/web/SHOP-1");
        assert_eq!(nested_within(home, [home, inside, apart]), ["services/api"]);
    }
}
