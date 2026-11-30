//! The multi-repo setup guide (tuq 134, 137; frame E1-B with `DESIGN-AGENT-FOLLOWUP-3.md` §1–4 and 7) and Project
//! settings' Shared docs line (frames S-1, E1-B3, E2-A5, E2-A6).
//!
//! The guide is a sheet that appears when a project gets its second repo (a project added with several, or a second
//! repo added later) and from Shared docs' Choose… / Change…. It asks where the product's shared docs live, with three
//! equal answers and none picked: **Otaq makes the home** (only when the repos share a folder of their own; the sheet
//! says why it fits only a folder holding just this product, and shows exactly what Otaq writes), **Use my own home**
//! (a repo of the project, or a folder added as one), **No home: my docs live elsewhere**. Where Otaq can't make the
//! home, a line says why in its place. Under the question, **Still empty** names each repo's empty settings
//! ("frontend has no setup command yet", 137). A home already marked while adding answers the question: the guide that
//! follows shows only Still empty, with Done. Closing it leaves the question in Settings → Repos → Shared docs.

use otaq_core::board::snapshot::ProjectInfo;
use otaq_core::naming::{PRODUCT_NAME, REPOS_IGNORE_END, REPOS_IGNORE_START};
use otaq_core::repos::home::{EmptySetting, HomeOffer, SharedDocs, SharedDocsAnswer};
use serde::Serialize;
use ts_rs::TS;

use crate::shell::tilde;

/// Where the guide was opened from: right after the project got several repos, or from Settings' Shared docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ReposGuideFrom")]
pub enum GuideFrom {
    Added,
    Settings,
}

/// The sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReposGuideView")]
pub struct GuideView {
    pub project: String,
    /// "shop has 2 repos now".
    pub title: String,
    /// Where the shared docs live; `None` when a home was marked while adding (the question is answered).
    pub question: Option<GuideQuestion>,
    /// The repos' empty settings; `None` when nothing is empty.
    pub still_empty: Option<StillEmptyView>,
    /// The button with no question to answer.
    pub done: String,
    /// The close button's label.
    pub close: String,
}

/// "Where do shop's shared docs live?" and its answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReposGuideQuestion")]
pub struct GuideQuestion {
    pub heading: String,
    pub intro: String,
    /// Why Otaq can't make the home here, in the place of that answer.
    pub not_offered: Option<String>,
    /// In the order shown; none is picked at first.
    pub answers: Vec<GuideAnswer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ReposGuideAnswerId")]
pub enum GuideAnswerId {
    MakeHome,
    OwnHome,
    NoHome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReposGuideAnswer")]
pub struct GuideAnswer {
    pub id: GuideAnswerId,
    pub title: String,
    pub text: String,
    /// Make the home: the folder should hold just this product.
    pub warning: Option<String>,
    /// Make the home: exactly what Otaq writes.
    pub writes: Option<WritesView>,
    /// Use my own home: the project's repos to pick from.
    pub repos: Vec<GuideRepo>,
    /// Use my own home: "Choose a repo…" over the list.
    pub choose_repo: Option<String>,
    /// Use my own home: "Choose folder…" adds a git repo as the home.
    pub choose_folder: Option<String>,
    /// The folder picker's title.
    pub picker_title: Option<String>,
    /// The sheet's button while this answer is picked.
    pub confirm: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReposGuideRepo")]
pub struct GuideRepo {
    pub id: String,
    pub name: String,
    /// "~/code/shop/backend".
    pub folder: String,
}

/// "What Otaq writes in ~/code/shop".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReposGuideWrites")]
pub struct WritesView {
    pub heading: String,
    pub files: Vec<WrittenFile>,
    /// "Nothing else: no folders, templates or sample docs. It starts local, with no remote."
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReposGuideFile")]
pub struct WrittenFile {
    /// "AGENTS.md · Otaq's block".
    pub label: String,
    pub lines: Vec<String>,
}

/// "Still empty".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReposGuideStillEmpty")]
pub struct StillEmptyView {
    pub title: String,
    pub rows: Vec<EmptyRow>,
    /// "backend keeps the settings this project had. Fill it in Settings, or let an agent set it as it works."
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReposGuideEmptyRow")]
pub struct EmptyRow {
    pub repo: String,
    pub name: String,
    /// "has no setup command yet".
    pub text: String,
}

/// The guide for `info` with its shared docs, opened `from`; `None` when there is nothing to show: a one-repo project,
/// or a home marked while adding with nothing left empty.
pub fn guide(info: &ProjectInfo, docs: &SharedDocs, from: GuideFrom) -> Option<GuideView> {
    if info.repos.len() < 2 {
        return None;
    }
    let answered = matches!(docs.answer, SharedDocsAnswer::Home { .. });
    let question = (from == GuideFrom::Settings || !answered).then(|| question(info, docs));
    let still_empty = still_empty(info, docs);
    if question.is_none() && still_empty.is_none() {
        return None;
    }
    Some(GuideView {
        project: info.key.clone(),
        title: format!("{} has {} repos now", info.name, info.repos.len()),
        question,
        still_empty,
        done: "Done".to_owned(),
        close: "Close".to_owned(),
    })
}

fn question(info: &ProjectInfo, docs: &SharedDocs) -> GuideQuestion {
    let mut answers = Vec::new();
    if let (HomeOffer::Offered { folder }, Some(writes)) = (&docs.offer, &docs.writes) {
        let shown = tilde(folder);
        let home_name = otaq_core::repos::folder_name(folder);
        let names: Vec<String> = info
            .repos
            .iter()
            .filter(|r| !r.home)
            .map(|r| r.name.clone())
            .collect();
        let mut ignore = vec![REPOS_IGNORE_START.to_owned()];
        ignore.extend(writes.ignore.iter().cloned());
        ignore.push(REPOS_IGNORE_END.to_owned());
        answers.push(GuideAnswer {
            id: GuideAnswerId::MakeHome,
            title: format!("{PRODUCT_NAME} makes the home"),
            text: format!(
                "{shown} already holds {}. {PRODUCT_NAME} turns it into a git repo that tracks only the shared docs, \
                 and keeps its index of the repos up to date.",
                and_list(&names)
            ),
            warning: Some(format!(
                "Only if {shown} holds just this product: Claude Code reads every parent folder\u{2019}s CLAUDE.md, so \
                 other repos inside it would read {home_name}\u{2019}s too."
            )),
            writes: Some(WritesView {
                heading: format!("What {PRODUCT_NAME} writes in {shown}"),
                files: vec![
                    WrittenFile {
                        label: format!("AGENTS.md \u{b7} {PRODUCT_NAME}\u{2019}s block"),
                        lines: writes.agents_block.clone(),
                    },
                    WrittenFile {
                        label: "CLAUDE.md".to_owned(),
                        lines: vec![writes.claude.clone()],
                    },
                    WrittenFile {
                        label: ".gitignore".to_owned(),
                        lines: ignore,
                    },
                ],
                note: "Nothing else: no folders, templates or sample docs. It starts local, with no remote."
                    .to_owned(),
            }),
            repos: Vec::new(),
            choose_repo: None,
            choose_folder: None,
            picker_title: None,
            confirm: "Make the home".to_owned(),
        });
    }
    answers.push(GuideAnswer {
        id: GuideAnswerId::OwnHome,
        title: "Use my own home".to_owned(),
        text: "Pick a repo you already keep as one: its AGENTS.md, docs and decisions become the shared ones."
            .to_owned(),
        warning: None,
        writes: None,
        repos: info
            .repos
            .iter()
            .map(|r| GuideRepo {
                id: r.id.clone(),
                name: r.name.clone(),
                folder: tilde(&r.path),
            })
            .collect(),
        choose_repo: Some("Choose a repo\u{2026}".to_owned()),
        choose_folder: Some("Choose folder\u{2026}".to_owned()),
        picker_title: Some("Choose your home\u{2019}s git repository".to_owned()),
        confirm: "Use this home".to_owned(),
    });
    answers.push(GuideAnswer {
        id: GuideAnswerId::NoHome,
        title: "No home: my docs live elsewhere".to_owned(),
        text: "Confluence, Notion, a wiki, or none. The repos stay as they are.".to_owned(),
        warning: None,
        writes: None,
        repos: Vec::new(),
        choose_repo: None,
        choose_folder: None,
        picker_title: None,
        confirm: "Keep the repos as they are".to_owned(),
    });
    GuideQuestion {
        heading: format!("Where do {}\u{2019}s shared docs live?", info.name),
        intro: "Agents work across every repo. Shared docs (AGENTS.md, decisions, plans) need a place every ticket \
                can read and change. Any answer is fine; you can change it in Project settings."
            .to_owned(),
        not_offered: not_offered(info, &docs.offer),
        answers,
    }
}

/// Why Otaq can't make the home, said in that answer's place; `None` where there is nothing to say.
pub fn not_offered(info: &ProjectInfo, offer: &HomeOffer) -> Option<String> {
    let names: Vec<String> = info
        .repos
        .iter()
        .filter(|r| !r.home)
        .map(|r| r.name.clone())
        .collect();
    Some(match offer {
        HomeOffer::Offered { .. } | HomeOffer::OneRepo => return None,
        HomeOffer::SeparateFolders => format!(
            "{} are in separate folders, with no folder of their own to make a home from.",
            and_list(&names)
        ),
        HomeOffer::FolderIsRepo { folder } => format!(
            "{} is a git repo already, so {PRODUCT_NAME} doesn\u{2019}t make a home there: choose it as your own \
             home.",
            tilde(folder)
        ),
        HomeOffer::AlreadyTheHome { folder } => {
            format!("{} is {}\u{2019}s home already.", tilde(folder), info.name)
        }
        HomeOffer::OtherRepos { folder, others } => format!(
            "{} holds other repos too ({}), so {PRODUCT_NAME} doesn\u{2019}t make a home there: Claude Code reads \
             every parent folder\u{2019}s CLAUDE.md, and they would read the home\u{2019}s.",
            tilde(folder),
            and_list(others)
        ),
        HomeOffer::FilesInTheWay { folder, files } => format!(
            "{} has its own {}, which {PRODUCT_NAME} doesn\u{2019}t overwrite, so it doesn\u{2019}t make a home \
             there.",
            tilde(folder),
            and_list(files)
        ),
    })
}

fn still_empty(info: &ProjectInfo, docs: &SharedDocs) -> Option<StillEmptyView> {
    if docs.still_empty.is_empty() {
        return None;
    }
    let rows = docs
        .still_empty
        .iter()
        .map(|e| EmptyRow {
            repo: e.repo.clone(),
            name: e.name.clone(),
            text: empty_text(&e.empty),
        })
        .collect();
    // The first repo keeps the settings the project had before a second arrived (137).
    let first = info.repos.iter().find(|r| !r.home);
    let kept = first.filter(|f| !docs.still_empty.iter().any(|e| e.repo == f.id));
    let note = match kept {
        Some(first) => format!(
            "{} keeps the settings this project had. Fill it in Settings, or let an agent set it as it works.",
            first.name
        ),
        None => "Fill them in Settings, or let an agent set them as it works.".to_owned(),
    };
    Some(StillEmptyView {
        title: "Still empty".to_owned(),
        rows,
        note,
    })
}

/// "has no setup command yet", "has no setup command or app yet", "has no app yet".
pub fn empty_text(empty: &[EmptySetting]) -> String {
    let words: Vec<&str> = empty
        .iter()
        .map(|e| match e {
            EmptySetting::SetupCommand => "setup command",
            EmptySetting::App => "app",
        })
        .collect();
    format!("has no {} yet", words.join(" or "))
}

/// Project settings → Repos → Shared docs (frames S-1, E1-B3, E2-A5, E2-A6): where the shared docs live, with Choose…
/// or Change… opening the guide; without a home, the line that MCP servers and hooks for every agent go in one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "SharedDocsView")]
pub struct SharedDocsView {
    /// "Shared docs", or "Shared docs · not decided".
    pub title: String,
    /// "Home: shop", "No home: shop's docs live elsewhere.", "Where shop's shared docs live isn't decided yet."
    pub text: String,
    /// "made by Otaq · no remote".
    pub detail: Option<String>,
    /// "Choose…" or "Change…": opens the guide.
    pub action: String,
    /// Without a home: "MCP servers and hooks for every agent go in a home." and its link.
    pub home_note: Option<HomeNote>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "SharedDocsHomeNote")]
pub struct HomeNote {
    pub text: String,
    /// "Make one or choose a home…" where Otaq can make one, else "Choose a home…": opens the guide.
    pub link: String,
}

pub const HOME_NOTE: &str = "MCP servers and hooks for every agent go in a home.";

/// Shared docs for a project with several repos; `None` for one repo, which sees nothing new.
pub fn shared_docs(info: &ProjectInfo, docs: &SharedDocs) -> Option<SharedDocsView> {
    if info.repos.len() < 2 {
        return None;
    }
    Some(match &docs.answer {
        SharedDocsAnswer::Undecided => SharedDocsView {
            title: "Shared docs \u{b7} not decided".to_owned(),
            text: format!(
                "Where {}\u{2019}s shared docs live isn\u{2019}t decided yet.",
                info.name
            ),
            detail: None,
            action: "Choose\u{2026}".to_owned(),
            home_note: None,
        },
        SharedDocsAnswer::NoHome => SharedDocsView {
            title: "Shared docs".to_owned(),
            text: format!("No home: {}\u{2019}s docs live elsewhere.", info.name),
            detail: None,
            action: "Change\u{2026}".to_owned(),
            home_note: Some(HomeNote {
                text: HOME_NOTE.to_owned(),
                link: if matches!(docs.offer, HomeOffer::Offered { .. }) {
                    "Make one or choose a home\u{2026}"
                } else {
                    "Choose a home\u{2026}"
                }
                .to_owned(),
            }),
        },
        SharedDocsAnswer::Home {
            name,
            made_by_otaq,
            remote,
            ..
        } => {
            let mut detail = Vec::new();
            if *made_by_otaq {
                detail.push(format!("made by {PRODUCT_NAME}"));
            }
            if !remote {
                detail.push("no remote".to_owned());
            }
            SharedDocsView {
                title: "Shared docs".to_owned(),
                text: format!("Home: {name}"),
                detail: (!detail.is_empty()).then(|| detail.join(" \u{b7} ")),
                action: "Change\u{2026}".to_owned(),
                home_note: None,
            }
        }
    })
}

/// "backend", "backend and frontend", "backend, frontend and admin".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use otaq_core::naming::{REPOS_BLOCK_END, REPOS_BLOCK_START};
    use otaq_core::repos::RepoInfo;
    use otaq_core::repos::home::{HomeFiles, StillEmpty};

    use super::*;

    fn repo(id: &str, path: &str, home: bool) -> RepoInfo {
        RepoInfo {
            id: id.to_owned(),
            home,
            ..RepoInfo::at(path, "main")
        }
    }

    fn shop(repos: Vec<RepoInfo>) -> ProjectInfo {
        ProjectInfo {
            key: "SHOP".to_owned(),
            name: "shop".to_owned(),
            repos,
            agents_working: 0,
            needs_you: 0,
            paused_since: None,
            paused_by: None,
        }
    }

    fn two() -> ProjectInfo {
        shop(vec![
            repo("b", "/x/code/shop/backend", false),
            repo("f", "/x/code/shop/frontend", false),
        ])
    }

    fn docs(answer: SharedDocsAnswer, offer: HomeOffer) -> SharedDocs {
        let writes = matches!(offer, HomeOffer::Offered { .. }).then(|| HomeFiles {
            agents_block: vec![
                REPOS_BLOCK_START.into(),
                "- `backend/` \u{b7} The shop's API. Read backend/AGENTS.md before changing it."
                    .into(),
                "- `frontend/`".into(),
                REPOS_BLOCK_END.into(),
            ],
            claude: "@AGENTS.md".into(),
            ignore: vec!["/backend/".into(), "/frontend/".into()],
        });
        SharedDocs {
            answer,
            offer,
            writes,
            still_empty: vec![StillEmpty {
                repo: "f".into(),
                name: "frontend".into(),
                empty: vec![EmptySetting::SetupCommand],
            }],
        }
    }

    fn ids(view: &GuideView) -> Vec<GuideAnswerId> {
        view.question
            .as_ref()
            .unwrap()
            .answers
            .iter()
            .map(|a| a.id)
            .collect()
    }

    /// E1-B1: three equal answers, none picked, the warning and exactly what Otaq writes; Still empty under them.
    #[test]
    fn a_shared_folder_gets_three_answers() {
        let offered = HomeOffer::Offered {
            folder: "/x/code/shop".into(),
        };
        let view = guide(
            &two(),
            &docs(SharedDocsAnswer::Undecided, offered),
            GuideFrom::Added,
        )
        .unwrap();
        assert_eq!(view.title, "shop has 2 repos now");
        assert_eq!(
            ids(&view),
            [
                GuideAnswerId::MakeHome,
                GuideAnswerId::OwnHome,
                GuideAnswerId::NoHome
            ]
        );
        let q = view.question.as_ref().unwrap();
        assert_eq!(q.heading, "Where do shop\u{2019}s shared docs live?");
        assert_eq!(q.not_offered, None);
        let make = &q.answers[0];
        assert!(
            make.text
                .starts_with("/x/code/shop already holds backend and frontend.")
        );
        assert!(
            make.warning
                .as_ref()
                .unwrap()
                .ends_with("would read shop\u{2019}s too.")
        );
        let writes = make.writes.as_ref().unwrap();
        assert_eq!(
            writes.heading,
            format!("What {PRODUCT_NAME} writes in /x/code/shop")
        );
        assert_eq!(writes.files[1].lines, ["@AGENTS.md"]);
        assert_eq!(
            writes.files[2].lines,
            [
                REPOS_IGNORE_START,
                "/backend/",
                "/frontend/",
                REPOS_IGNORE_END
            ]
        );
        assert_eq!(make.confirm, "Make the home");
        assert_eq!(q.answers[1].confirm, "Use this home");
        assert_eq!(q.answers[2].confirm, "Keep the repos as they are");
        let empty = view.still_empty.unwrap();
        assert_eq!(empty.rows[0].name, "frontend");
        assert_eq!(empty.rows[0].text, "has no setup command yet");
        assert_eq!(
            empty.note,
            "backend keeps the settings this project had. Fill it in Settings, or let an agent set it as it works."
        );
    }

    /// E1-B2: separate folders show two answers, with why there's no third.
    #[test]
    fn separate_folders_get_two_answers() {
        let view = guide(
            &two(),
            &docs(SharedDocsAnswer::Undecided, HomeOffer::SeparateFolders),
            GuideFrom::Added,
        )
        .unwrap();
        assert_eq!(ids(&view), [GuideAnswerId::OwnHome, GuideAnswerId::NoHome]);
        assert_eq!(
            view.question.unwrap().not_offered.as_deref(),
            Some(
                "backend and frontend are in separate folders, with no folder of their own to make a home from."
            )
        );
    }

    /// D5-A3 (FOLLOWUP-3 §4): a home marked while adding answers the question; Settings' Change… still asks it.
    #[test]
    fn a_home_marked_while_adding_skips_the_question() {
        let mut info = two();
        info.repos.insert(0, repo("h", "/x/code/shop", true));
        let answered = SharedDocsAnswer::Home {
            repo: "h".into(),
            name: "shop".into(),
            made_by_otaq: false,
            remote: false,
        };
        let d = docs(
            answered,
            HomeOffer::FolderIsRepo {
                folder: "/x/code/shop".into(),
            },
        );
        let view = guide(&info, &d, GuideFrom::Added).unwrap();
        assert_eq!(view.title, "shop has 3 repos now");
        assert!(view.question.is_none());
        assert_eq!(view.done, "Done");
        assert!(view.still_empty.is_some());
        assert!(
            guide(&info, &d, GuideFrom::Settings)
                .unwrap()
                .question
                .is_some()
        );
        // Nothing empty either: no sheet at all.
        let none = SharedDocs {
            still_empty: Vec::new(),
            ..d
        };
        assert_eq!(guide(&info, &none, GuideFrom::Added), None);
    }

    #[test]
    fn one_repo_sees_nothing_new() {
        let info = shop(vec![repo("b", "/x/backend", false)]);
        let d = docs(SharedDocsAnswer::Undecided, HomeOffer::OneRepo);
        assert_eq!(guide(&info, &d, GuideFrom::Added), None);
        assert_eq!(shared_docs(&info, &d), None);
    }

    /// E2-A5 and E2-A6: without a home, the line about MCP servers and hooks, with Make one only where Otaq can.
    #[test]
    fn shared_docs_in_settings() {
        let undecided = shared_docs(
            &two(),
            &docs(SharedDocsAnswer::Undecided, HomeOffer::SeparateFolders),
        )
        .unwrap();
        assert_eq!(undecided.title, "Shared docs \u{b7} not decided");
        assert_eq!(undecided.action, "Choose\u{2026}");
        let separate = shared_docs(
            &two(),
            &docs(SharedDocsAnswer::NoHome, HomeOffer::SeparateFolders),
        )
        .unwrap();
        assert_eq!(separate.text, "No home: shop\u{2019}s docs live elsewhere.");
        assert_eq!(separate.home_note.unwrap().link, "Choose a home\u{2026}");
        let offered = HomeOffer::Offered {
            folder: "/x/code/shop".into(),
        };
        let shared = shared_docs(&two(), &docs(SharedDocsAnswer::NoHome, offered)).unwrap();
        let note = shared.home_note.unwrap();
        assert_eq!(
            note.text,
            "MCP servers and hooks for every agent go in a home."
        );
        assert_eq!(note.link, "Make one or choose a home\u{2026}");
        let made = SharedDocsAnswer::Home {
            repo: "h".into(),
            name: "shop".into(),
            made_by_otaq: true,
            remote: false,
        };
        let home = shared_docs(&two(), &docs(made, HomeOffer::OneRepo)).unwrap();
        let detail = format!("made by {PRODUCT_NAME} \u{b7} no remote");
        assert_eq!(
            (home.text.as_str(), home.detail.as_deref(), home.home_note),
            ("Home: shop", Some(detail.as_str()), None)
        );
    }

    #[test]
    fn empty_settings_are_named() {
        assert_eq!(
            empty_text(&[EmptySetting::SetupCommand]),
            "has no setup command yet"
        );
        assert_eq!(
            empty_text(&[EmptySetting::SetupCommand, EmptySetting::App]),
            "has no setup command or app yet"
        );
    }
}
