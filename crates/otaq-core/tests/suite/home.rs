//! The home Otaq makes and where the shared docs live (tuq 134, refined 2026-11-28; several-repos piece 14): a project
//! whose repos share `~/code/shop` gets that folder as a home (a git repo with Otaq's index block in `AGENTS.md`,
//! `CLAUDE.md` holding `@AGENTS.md` and a `.gitignore` keeping the repos out), the block follows the project's repos,
//! and a folder that isn't only theirs is never made one. Over the socket against a service in its own data folder.

use std::path::{Path, PathBuf};

use otaq_core::client::{Client, ClientConfig, ClientError};
use otaq_core::git::testing::{commit, git, snapshot};
use otaq_core::protocol::{
    NoHomeParams, ProjectParams, Reply, RepoAddParams, RepoHomeParams, RepoRemoveParams, Request,
};
use otaq_core::repos::home::{EmptySetting, HomeOffer, SharedDocs, SharedDocsAnswer};
use otaq_core::service::testing::TestService;

async fn client(s: &TestService) -> Client {
    Client::connect(ClientConfig::new(&s.data)).await.unwrap()
}

fn shop() -> ProjectParams {
    ProjectParams {
        project: "SHOP".into(),
    }
}

async fn docs(c: &Client) -> SharedDocs {
    match c.request(Request::ProjectSharedDocs(shop())).await.unwrap() {
        Reply::SharedDocs(d) => *d,
        other => panic!("{other:?}"),
    }
}

fn project(reply: Result<Reply, ClientError>) -> otaq_core::board::snapshot::ProjectInfo {
    match reply {
        Ok(Reply::Project(p)) => p,
        other => panic!("{other:?}"),
    }
}

fn refused(reply: Result<Reply, ClientError>) -> (String, String) {
    match reply {
        Err(ClientError::Service(e)) => (
            e.data
                .as_ref()
                .and_then(|d| d["refusal"].as_str())
                .unwrap_or_default()
                .to_owned(),
            e.message,
        ),
        other => panic!("a refusal, got {other:?}"),
    }
}

fn add(path: &Path) -> Request {
    Request::ProjectRepoAdd(RepoAddParams {
        project: "SHOP".into(),
        path: path.display().to_string(),
    })
}

/// SHOP with `backend` (a README and an AGENTS.md) and `frontend` (an AGENTS.md only), both in `<tmp>/code/shop`.
async fn shop_in_one_folder(s: &TestService) -> (Client, PathBuf) {
    let folder = s.repos.root().join("code").join("shop");
    let backend = s.repos.repo("code/shop/backend", 1);
    commit(
        &backend,
        "README.md",
        "# Shop API\n\nThe shop's API. Built with Rust.\n",
    );
    commit(&backend, "AGENTS.md", "Run cargo test.\n");
    let frontend = s.repos.repo("code/shop/frontend", 1);
    commit(&frontend, "AGENTS.md", "Use pnpm.\n");
    s.board
        .add_project(&otaq_core::board::projects::AddProject {
            path: backend.display().to_string(),
            key: Some("SHOP".into()),
            base_branch: None,
        })
        .await
        .unwrap();
    let c = client(s).await;
    project(c.request(add(&frontend)).await);
    (c, folder)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// The lines of the home's `AGENTS.md` between Otaq's markers.
fn index(folder: &Path) -> Vec<String> {
    let text = read(&folder.join("AGENTS.md"));
    let lines: Vec<&str> = text.lines().collect();
    let from = lines
        .iter()
        .position(|l| *l == "<!-- otaq:repos -->")
        .unwrap();
    let to = lines
        .iter()
        .position(|l| *l == "<!-- /otaq:repos -->")
        .unwrap();
    lines[from + 1..to]
        .iter()
        .map(|l| (*l).to_owned())
        .collect()
}

#[tokio::test]
async fn otaq_makes_the_home_from_the_folder_the_repos_share_and_keeps_its_index() {
    let s = TestService::start().await;
    let (c, folder) = shop_in_one_folder(&s).await;

    // Before: not decided, offered from code/shop, with what it would write and what is still empty.
    let before = docs(&c).await;
    assert_eq!(before.answer, SharedDocsAnswer::Undecided);
    assert_eq!(
        before.offer,
        HomeOffer::Offered {
            folder: folder.display().to_string()
        }
    );
    let writes = before.writes.unwrap();
    assert_eq!(writes.claude, "@AGENTS.md");
    assert_eq!(writes.ignore, ["/backend/", "/frontend/"]);
    let names: Vec<(&str, &[EmptySetting])> = before
        .still_empty
        .iter()
        .map(|e| (e.name.as_str(), e.empty.as_slice()))
        .collect();
    assert_eq!(
        names,
        [
            (
                "backend",
                &[EmptySetting::SetupCommand, EmptySetting::App][..]
            ),
            (
                "frontend",
                &[EmptySetting::SetupCommand, EmptySetting::App][..]
            ),
        ]
    );

    let info = project(c.request(Request::ProjectHomeMake(shop())).await);
    let repos: Vec<(&str, bool)> = info
        .repos
        .iter()
        .map(|r| (r.name.as_str(), r.home))
        .collect();
    assert_eq!(
        repos,
        [("backend", false), ("frontend", false), ("shop", true)]
    );

    // A git repo tracking only the three files, with the repos kept out.
    assert!(folder.join(".git").is_dir());
    assert_eq!(
        git(&folder, &["ls-files"]),
        ".gitignore\nAGENTS.md\nCLAUDE.md"
    );
    assert_eq!(
        git(&folder, &["status", "--porcelain"]),
        "",
        "the repos are ignored"
    );
    let top: Vec<String> = snapshot(&folder)
        .into_iter()
        .filter(|p| !p.contains('/'))
        .collect();
    assert_eq!(
        top,
        [
            ".git",
            ".gitignore",
            "AGENTS.md",
            "CLAUDE.md",
            "backend",
            "frontend"
        ]
    );
    assert_eq!(
        read(&folder.join("AGENTS.md")),
        "<!-- otaq:repos -->\n\
         - `backend/` \u{b7} The shop's API. Read backend/AGENTS.md before changing it.\n\
         - `frontend/` \u{b7} Read frontend/AGENTS.md before changing it.\n\
         <!-- /otaq:repos -->\n"
    );
    assert_eq!(read(&folder.join("CLAUDE.md")), "@AGENTS.md\n");
    assert_eq!(
        read(&folder.join(".gitignore")),
        "# otaq:repos\n/backend/\n/frontend/\n# /otaq:repos\n"
    );
    let after = docs(&c).await;
    assert!(
        matches!(&after.answer, SharedDocsAnswer::Home { name, made_by_otaq: true, remote: false, .. } if name == "shop"),
        "{:?}",
        after.answer
    );
    assert!(
        matches!(after.offer, HomeOffer::AlreadyTheHome { .. }),
        "{:?}",
        after.offer
    );

    // A skill's own lines in AGENTS.md stay as they are when the block is rewritten.
    let mut agents = read(&folder.join("AGENTS.md"));
    agents.push_str("\nDecisions live in tuq/decisions/.\n");
    std::fs::write(folder.join("AGENTS.md"), &agents).unwrap();
    git(&folder, &["commit", "--quiet", "-am", "a skill's line"]);

    // A third repo inside: the block and the ignore follow, committed in the home.
    let api = s.repos.repo("code/shop/services/api", 1);
    project(c.request(add(&api)).await);
    assert_eq!(
        index(&folder),
        [
            "- `backend/` \u{b7} The shop's API. Read backend/AGENTS.md before changing it.",
            "- `frontend/` \u{b7} Read frontend/AGENTS.md before changing it.",
            "- `services/api/`",
        ]
    );
    assert!(read(&folder.join(".gitignore")).contains("/services/api/\n"));
    assert!(read(&folder.join("AGENTS.md")).ends_with("\nDecisions live in tuq/decisions/.\n"));
    assert_eq!(git(&folder, &["status", "--porcelain"]), "", "committed");
    assert_eq!(git(&folder, &["rev-list", "--count", "HEAD"]), "3");

    // frontend removed: it leaves the index, and stays out of the home's git since it still sits in the folder.
    let frontend = info.repos.iter().find(|r| r.name == "frontend").unwrap();
    c.request(Request::ProjectRepoRemove(RepoRemoveParams {
        project: "SHOP".into(),
        repo: frontend.id.clone(),
        check: false,
    }))
    .await
    .unwrap();
    assert_eq!(
        index(&folder),
        [
            "- `backend/` \u{b7} The shop's API. Read backend/AGENTS.md before changing it.",
            "- `services/api/`",
        ]
    );
    assert!(read(&folder.join(".gitignore")).contains("/frontend/\n"));
    assert_eq!(git(&folder, &["status", "--porcelain"]), "");
    s.stop().await;
}

#[tokio::test]
async fn a_folder_that_isnt_only_theirs_is_never_made_a_home() {
    let s = TestService::start().await;
    let (c, folder) = shop_in_one_folder(&s).await;
    let make = || c.request(Request::ProjectHomeMake(shop()));

    // An AGENTS.md of the user's own: refused, and nothing is written.
    std::fs::write(folder.join("AGENTS.md"), "Our own notes.\n").unwrap();
    assert_eq!(
        docs(&c).await.offer,
        HomeOffer::FilesInTheWay {
            folder: folder.display().to_string(),
            files: vec!["AGENTS.md".into()]
        }
    );
    let (code, message) = refused(make().await);
    assert_eq!(code, "home_not_offered");
    assert!(
        message.ends_with("has its own AGENTS.md, which Otaq doesn\u{2019}t overwrite"),
        "{message}"
    );
    assert_eq!(read(&folder.join("AGENTS.md")), "Our own notes.\n");
    assert!(!folder.join(".git").exists() && !folder.join("CLAUDE.md").exists());
    std::fs::remove_file(folder.join("AGENTS.md")).unwrap();

    // Another product's repo in the folder: Claude Code would read the home's CLAUDE.md there too.
    s.repos.repo("code/shop/blog", 1);
    assert!(matches!(
        docs(&c).await.offer,
        HomeOffer::OtherRepos { ref others, .. } if others == &["blog".to_owned()]
    ));
    assert_eq!(refused(make().await).0, "home_not_offered");
    std::fs::remove_dir_all(folder.join("blog")).unwrap();

    // The folder is a git repo already: the user brings it as their own home instead.
    git(&folder, &["init", "--quiet"]);
    assert!(matches!(
        docs(&c).await.offer,
        HomeOffer::FolderIsRepo { .. }
    ));
    assert_eq!(refused(make().await).0, "home_not_offered");
    assert!(!folder.join("AGENTS.md").exists());
    s.stop().await;
}

#[tokio::test]
async fn repos_in_separate_folders_get_no_home_from_otaq() {
    let s = TestService::start().await;
    let backend = s.repos.repo("code/backend", 1);
    let frontend = s.repos.repo("work/frontend", 1);
    // The folder both sit in holds another product too, as a home folder does.
    s.repos.repo("blog", 1);
    s.board
        .add_project(&otaq_core::board::projects::AddProject {
            path: backend.display().to_string(),
            key: Some("SHOP".into()),
            base_branch: None,
        })
        .await
        .unwrap();
    let c = client(&s).await;
    project(c.request(add(&frontend)).await);
    let d = docs(&c).await;
    assert!(
        !matches!(d.offer, HomeOffer::Offered { .. }),
        "{:?}",
        d.offer
    );
    assert_eq!(d.writes, None);
    assert_eq!(
        refused(c.request(Request::ProjectHomeMake(shop())).await).0,
        "home_not_offered"
    );
    assert!(!s.repos.root().join("AGENTS.md").exists());
    s.stop().await;
}

/// "No home" is an answer of its own; marking a home answers it again, and a home the user brought without Otaq's
/// block is never written to.
#[tokio::test]
async fn no_home_and_the_users_own_home_are_answers_too() {
    let s = TestService::start().await;
    let (c, _) = shop_in_one_folder(&s).await;
    c.request(Request::ProjectNoHome(NoHomeParams {
        project: "SHOP".into(),
        no_home: true,
    }))
    .await
    .unwrap();
    assert_eq!(docs(&c).await.answer, SharedDocsAnswer::NoHome);

    let own = s.repos.repo("docs-home", 1);
    commit(&own, "AGENTS.md", "Our docs.\n");
    let info = project(c.request(add(&own)).await);
    let id = info
        .repos
        .iter()
        .find(|r| r.name == "docs-home")
        .unwrap()
        .id
        .clone();
    project(
        c.request(Request::ProjectRepoHome(RepoHomeParams {
            project: "SHOP".into(),
            repo: id,
            home: true,
        }))
        .await,
    );
    assert!(matches!(
        docs(&c).await.answer,
        SharedDocsAnswer::Home { ref name, made_by_otaq: false, .. } if name == "docs-home"
    ));
    assert_eq!(read(&own.join("AGENTS.md")), "Our docs.\n");

    // No home again: the home is unmarked.
    c.request(Request::ProjectNoHome(NoHomeParams {
        project: "SHOP".into(),
        no_home: true,
    }))
    .await
    .unwrap();
    assert_eq!(docs(&c).await.answer, SharedDocsAnswer::NoHome);
    s.stop().await;
}
