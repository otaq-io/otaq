//! A ticket shows its work per repo (tuq 122, 123; several-repos piece 9): `files.repos` lists only the repos the
//! ticket changed, each with its changed files, and every diff and files request reads the repo it names, from that
//! repo's worktree, branch or base. A home's changes leave out the repos inside its worktree. The project Files view
//! reads one repo's base with the tickets' changes in it.
//!
//! The agent tool is a stand-in `sh` printing the folder it starts in; repos, `OTAQ_HOME` and the tools' home are
//! temporary. Unix only: the stand-in is an `sh` script (Q598).
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use otaq_core::agent_tools::LaunchContext;
use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::board::moves::DropTarget;
use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::Actor;
use otaq_core::git::testing::{commit, git};
use otaq_core::repos::{AddRepo, RepoSettings};
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::TestService;
use otaq_core::session::SessionKind;
use tempfile::TempDir;

use crate::common::stand_in::plugin;

const SCRIPT: &str = "printf 'CWD %s\\n' \"$PWD\"; exec cat";

fn me() -> Actor {
    Actor::User("me".into())
}

struct World {
    w: TestService,
    _dir: TempDir,
}

async fn world() -> World {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let plugin_dir = plugin(dir.path());
    let w = TestService::start_with(move |config| ServiceConfig {
        launch: Some(LaunchContext {
            bin_dir: bin,
            plugin_dir,
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: ClaudeLaunch {
                program: vec!["sh".into(), "-c".into(), SCRIPT.into(), "sh".into()],
                config_dir: None,
            },
        }),
        ..config
    })
    .await;
    World { w, _dir: dir }
}

impl World {
    /// The project SHOP at `first`, with `others` as more of its repos (no setup, no warm builds); its id.
    async fn project(&self, first: &Path, others: &[&Path]) -> String {
        let w = &self.w;
        let project = w
            .board
            .add_project(&AddProject {
                path: first.display().to_string(),
                key: Some("SHOP".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        for other in others {
            let added = otaq_core::repos::add(
                w.board.store(),
                &otaq_core::git::Git::find().unwrap(),
                &project.id,
                other,
            )
            .await
            .unwrap();
            assert!(matches!(added, AddRepo::Added(_)), "{added:?}");
        }
        for repo in otaq_core::repos::list(w.board.store().pool(), &project.id)
            .await
            .unwrap()
        {
            let settings = RepoSettings {
                warm_builds: false,
                ..RepoSettings::default()
            };
            otaq_core::repos::set_settings(w.board.store().pool(), &repo.id, &settings)
                .await
                .unwrap();
        }
        project.id
    }

    /// Starts `t` and waits for its agent; the ticket as it is then.
    async fn start(&self, t: &Ticket) -> Ticket {
        let w = &self.w;
        let key = t.key.to_string();
        w.board
            .move_ticket(&key, DropTarget::ReadyForDev, true, &me())
            .await
            .unwrap();
        let outcome = w
            .starter
            .start(&key, &me(), otaq_core::session::Start::Auto)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if w.sessions.running_of(&t.id, SessionKind::Agent).is_some() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{key}'s agent never ran: {outcome:?}"));
        w.board.ticket(&key).await.unwrap()
    }
}

/// The started ticket's worktree in repo `name`, and the repo's id.
fn repo(t: &Ticket, name: &str) -> (PathBuf, String) {
    let row = t
        .repos
        .iter()
        .find(|r| r.name == name)
        .expect("the repo's row");
    (
        PathBuf::from(row.worktree.as_deref().expect("its worktree")),
        row.repo.clone(),
    )
}

fn paths(changes: &otaq_core::board::files::FilesChanges) -> Vec<&str> {
    changes.files.iter().map(|f| f.file.path.as_str()).collect()
}

#[tokio::test]
async fn a_ticket_shows_only_the_repos_it_changed_and_reads_each_one_apart() {
    let world = world().await;
    let w = &world.w;
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    let admin = w.repos.repo("admin", 1);
    world.project(&backend, &[&frontend, &admin]).await;
    let t = w.create("SHOP", "Show the user's avatar").await;
    let t = world.start(&t).await;
    let (backend_wt, backend_id) = repo(&t, "backend");
    let (frontend_wt, frontend_id) = repo(&t, "frontend");
    let (_, admin_id) = repo(&t, "admin");

    // Nothing changed yet: no repo listed.
    let none = w.board.files_repos("SHOP-1").await.unwrap();
    assert!(none.repos.is_empty(), "{none:?}");

    // backend gets a commit, frontend an uncommitted new file; admin is only read.
    commit(&backend_wt, "avatar.ts", "export const avatar = 1;\n");
    std::fs::write(frontend_wt.join("Header.tsx"), "<Avatar />\n").unwrap();

    let changed = w.board.files_repos("SHOP-1").await.unwrap();
    let listed: Vec<(&str, Vec<&str>)> = changed
        .repos
        .iter()
        .map(|r| (r.name.as_str(), paths(&r.changes)))
        .collect();
    assert_eq!(
        listed,
        [
            ("backend", vec!["avatar.ts"]),
            ("frontend", vec!["Header.tsx"])
        ],
        "only the repos it changed, in the project's order"
    );
    assert_eq!(changed.repos[0].repo, backend_id);
    assert_eq!(changed.repos[0].changes.source.branch, "otaq/SHOP-1");
    assert_eq!(changed.repos[0].changes.source.base_branch, "main");
    assert!(changed.repos[1].changes.files[0].uncommitted);
    assert!(!changed.repos.iter().any(|r| r.home));

    // Each request reads the repo it names.
    let admin_changes = w
        .board
        .files_changes_in("SHOP-1", Some(&admin_id))
        .await
        .unwrap();
    assert!(admin_changes.files.is_empty());
    let top = w
        .board
        .files_tree_in("SHOP-1", "", Some(&frontend_id))
        .await
        .unwrap();
    let header = top
        .entries
        .iter()
        .find(|e| e.name == "Header.tsx")
        .expect("frontend's new file in its tree");
    assert!(header.change.as_ref().is_some_and(|c| c.uncommitted));
    assert_eq!(top.changed, 1);
    assert!(
        !top.entries.iter().any(|e| e.name == "avatar.ts"),
        "backend's file isn't in frontend's tree"
    );
    let read = w
        .board
        .files_read_in("SHOP-1", "avatar.ts", Some(&backend_id))
        .await
        .unwrap();
    assert_eq!(read.text, "export const avatar = 1;\n");
    assert!(
        w.board
            .files_read_in("SHOP-1", "avatar.ts", Some(&frontend_id))
            .await
            .is_err(),
        "frontend has no avatar.ts"
    );
    let diff = w
        .board
        .files_diff_in("SHOP-1", "Header.tsx", Some(&frontend_id))
        .await
        .unwrap();
    assert_eq!(diff.file.added, 1);
    let summary = w
        .board
        .diff_summary_in("SHOP-1", Some(&backend_id))
        .await
        .unwrap();
    assert_eq!(summary.files.len(), 1, "the committed diff of backend");
    let found = w
        .board
        .files_search_in("SHOP-1", "header", Some(&frontend_id))
        .await
        .unwrap();
    assert_eq!(found.total, 1);

    // A repo the ticket doesn't have is refused; every one it has is fine.
    for id in [&backend_id, &frontend_id, &admin_id] {
        w.board.check_ticket_repo("SHOP-1", Some(id)).await.unwrap();
    }
    assert!(
        w.board
            .check_ticket_repo("SHOP-1", Some("nope"))
            .await
            .is_err()
    );

    // The project Files view reads one repo's base with the tickets' changes in it.
    let tree = w
        .board
        .files_project_tree_in("SHOP", "", false, Some(&backend_id))
        .await
        .unwrap();
    let avatar = tree
        .entries
        .iter()
        .find(|e| e.name == "avatar.ts")
        .expect("SHOP-1's file in backend");
    assert_eq!(avatar.owners.len(), 1);
    let admin_tree = w
        .board
        .files_project_tree_in("SHOP", "", false, Some(&admin_id))
        .await
        .unwrap();
    assert!(admin_tree.entries.iter().all(|e| e.owners.is_empty()));
    let in_frontend = w
        .board
        .files_project_changes_in("SHOP", Some(&frontend_id))
        .await
        .unwrap();
    assert_eq!(in_frontend.groups.len(), 1);
    assert_eq!(in_frontend.groups[0].files[0].file.path, "Header.tsx");
    assert!(
        w.board
            .files_project_changes_in("SHOP", Some(&admin_id))
            .await
            .unwrap()
            .groups
            .is_empty()
    );
    w.board
        .check_project_repo("SHOP", Some(&admin_id))
        .await
        .unwrap();
    assert!(
        w.board
            .check_project_repo("SHOP", Some("nope"))
            .await
            .is_err()
    );

    w.review.close("SHOP-1", true, &me()).await.unwrap();
}

#[tokio::test]
async fn a_homes_changes_leave_out_the_repos_inside_it() {
    let world = world().await;
    let w = &world.w;
    let home = w.repos.repo("shop", 1);
    let backend = w.repos.repo("shop/backend", 1);
    let project = world.project(&home, &[&backend]).await;
    sqlx::query("UPDATE project_repos SET home = TRUE WHERE project_id = ? AND name = 'shop'")
        .bind(&project)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    let t = w.create("SHOP", "Document the avatar endpoint").await;
    let t = world.start(&t).await;
    let (root, home_id) = repo(&t, "shop");
    let (backend_wt, _) = repo(&t, "backend");
    assert!(backend_wt.starts_with(&root));

    commit(&backend_wt, "avatar.ts", "export const avatar = 1;\n");
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/api.md"), "GET /users/:id/avatar\n").unwrap();

    let changed = w.board.files_repos("SHOP-1").await.unwrap();
    let listed: Vec<(&str, bool, Vec<&str>)> = changed
        .repos
        .iter()
        .map(|r| (r.name.as_str(), r.home, paths(&r.changes)))
        .collect();
    assert_eq!(
        listed,
        [
            ("shop", true, vec!["docs/api.md"]),
            ("backend", false, vec!["avatar.ts"])
        ]
    );
    let top = w
        .board
        .files_tree_in("SHOP-1", "", Some(&home_id))
        .await
        .unwrap();
    assert!(
        !top.entries.iter().any(|e| e.name == "backend"),
        "the inside repo isn't the home's: {:?}",
        top.entries
    );
    assert_eq!(
        git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "otaq/SHOP-1"
    );

    w.review.close("SHOP-1", true, &me()).await.unwrap();
}

/// The pieces' tags per repo: a helper writing in frontend tags frontend's file, read in its own worktree of
/// frontend (its room's root is no repo), and once merged its recorded `frontend/…` file tags frontend's path;
/// backend gets neither.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_writing_in_one_repo_tags_that_repos_files() {
    use otaq_core::board::files::TagKind;
    use otaq_core::caller::Caller;
    use otaq_core::domain::Status;

    let world = world().await;
    let w = &world.w;
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    world.project(&backend, &[&frontend]).await;
    let t = w.create("SHOP", "Avatar").await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    w.force_status(&t, Status::Working).await;
    let t = w.board.ticket("SHOP-1").await.unwrap();
    let agent = w.agent_shell(&t).await;
    let caller = Caller::Agent {
        ticket: t.key.clone(),
        ticket_id: t.id.clone(),
        session: agent.session.clone(),
    };
    let (_, backend_id) = repo(&t, "backend");
    let (_, frontend_id) = repo(&t, "frontend");

    let helper = w
        .helpers
        .start(&caller, "SHOP-1", 1, "Header", None)
        .await
        .unwrap()
        .helper;
    let h_front = PathBuf::from(&helper.worktree).join("frontend");
    commit(&h_front, "Header.tsx", "<Avatar />\n");
    std::fs::write(h_front.join("wip.tsx"), "x").unwrap();

    let tags_in = |tree: &otaq_core::board::files::FilesTree, name: &str| {
        tree.entries
            .iter()
            .find(|e| e.name == name)
            .map(|e| e.tags.iter().map(|t| (t.piece, t.kind)).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let front = w
        .board
        .files_tree_in("SHOP-1", "", Some(&frontend_id))
        .await
        .unwrap();
    assert_eq!(tags_in(&front, "Header.tsx"), [(1, TagKind::Writing)]);
    assert_eq!(tags_in(&front, "wip.tsx"), [(1, TagKind::Writing)]);
    let back = w
        .board
        .files_tree_in("SHOP-1", "", Some(&backend_id))
        .await
        .unwrap();
    assert!(
        back.entries.iter().all(|e| e.tags.is_empty()),
        "{:?}",
        back.entries
    );

    std::fs::remove_file(h_front.join("wip.tsx")).unwrap();
    w.helpers.merge(&caller, "SHOP-1", 1).await.unwrap();
    let front = w
        .board
        .files_changes_in("SHOP-1", Some(&frontend_id))
        .await
        .unwrap();
    let header = front
        .files
        .iter()
        .find(|e| e.file.path == "Header.tsx")
        .expect("the merged file in frontend");
    assert_eq!(header.tags.len(), 1);
    assert_eq!(
        (header.tags[0].piece, header.tags[0].kind),
        (1, TagKind::Merged)
    );
    let back = w
        .board
        .files_changes_in("SHOP-1", Some(&backend_id))
        .await
        .unwrap();
    assert!(back.files.iter().all(|e| e.tags.is_empty()));
    w.review.close("SHOP-1", true, &me()).await.unwrap();
}

/// "Not delivered: outside any repo" (141, piece 13): a two-repo room without a home lists `notes.md` at its root,
/// and nothing once it's gone; a tool's hidden folder there is never listed.
#[tokio::test]
async fn files_left_outside_every_repo_are_listed_without_a_home() {
    let world = world().await;
    let w = &world.w;
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    world.project(&backend, &[&frontend]).await;
    let t = w.create("SHOP", "Show the user's avatar").await;
    let t = world.start(&t).await;
    let (backend_wt, _) = repo(&t, "backend");
    let root = backend_wt.parent().unwrap().to_path_buf();

    let none = w.board.files_repos("SHOP-1").await.unwrap();
    assert!(none.outside.is_empty(), "{none:?}");

    std::fs::write(root.join("notes.md"), "# Avatar\nsizes\n").unwrap();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(root.join(".claude/settings.local.json"), "{}").unwrap();
    commit(&backend_wt, "avatar.ts", "export const avatar = 1;\n");
    let changed = w.board.files_repos("SHOP-1").await.unwrap();
    let outside: Vec<(&str, Option<u32>)> = changed
        .outside
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.lines))
        .collect();
    assert_eq!(outside, [("notes.md", Some(2))]);
    assert_eq!(changed.repos.len(), 1, "the repos are as before");

    std::fs::remove_file(root.join("notes.md")).unwrap();
    let gone = w.board.files_repos("SHOP-1").await.unwrap();
    assert!(gone.outside.is_empty(), "{gone:?}");

    w.review.close("SHOP-1", true, &me()).await.unwrap();
}

/// With a home (121, 141) a file at the room's root is the home's change, and nothing is outside.
#[tokio::test]
async fn with_a_home_a_root_file_is_the_homes_change() {
    let world = world().await;
    let w = &world.w;
    let home = w.repos.repo("shop", 1);
    let backend = w.repos.repo("shop/backend", 1);
    let project = world.project(&home, &[&backend]).await;
    sqlx::query("UPDATE project_repos SET home = TRUE WHERE project_id = ? AND name = 'shop'")
        .bind(&project)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    let t = w.create("SHOP", "Document the avatar").await;
    let t = world.start(&t).await;
    let (root, _) = repo(&t, "shop");

    std::fs::write(root.join("notes.md"), "# Avatar\n").unwrap();
    let changed = w.board.files_repos("SHOP-1").await.unwrap();
    assert!(changed.outside.is_empty(), "{changed:?}");
    let listed: Vec<(&str, bool, Vec<&str>)> = changed
        .repos
        .iter()
        .map(|r| (r.name.as_str(), r.home, paths(&r.changes)))
        .collect();
    assert_eq!(listed, [("shop", true, vec!["notes.md"])]);

    w.review.close("SHOP-1", true, &me()).await.unwrap();
}
