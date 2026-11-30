//! Project settings → Repos (tuq 121, 133, 138; several-repos piece 2): the user adds a project's repos, removes them
//! (refused while an open ticket changed one, naming the tickets), marks one as the home, and a home's folder offers
//! the repos inside it. Over the socket against a service in its own data folder, as the app asks.

use otaq_core::board::Refusal;
use otaq_core::board::tickets::Ticket;
use otaq_core::client::{Client, ClientConfig, ClientError};
use otaq_core::git::testing::{commit, git};
use otaq_core::protocol::{
    PathParams, Reply, RepoAddParams, RepoHomeParams, RepoRemoveParams, Request,
};
use otaq_core::repos;
use otaq_core::repos::RepoInfo;
use otaq_core::service::testing::TestService;

async fn client(s: &TestService) -> Client {
    Client::connect(ClientConfig::new(&s.data)).await.unwrap()
}

fn project(reply: Result<Reply, ClientError>) -> otaq_core::board::snapshot::ProjectInfo {
    match reply {
        Ok(Reply::Project(p)) => p,
        other => panic!("{other:?}"),
    }
}

/// The refusal's code and message.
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

fn add(path: &std::path::Path) -> Request {
    Request::ProjectRepoAdd(RepoAddParams {
        project: "SHOP".into(),
        path: path.display().to_string(),
    })
}

fn remove(repo: &RepoInfo, check: bool) -> Request {
    Request::ProjectRepoRemove(RepoRemoveParams {
        project: "SHOP".into(),
        repo: repo.id.clone(),
        check,
    })
}

/// Gives `ticket` a branch in `repo` from its base, with a commit on it: the ticket changed that repo.
async fn change(s: &TestService, ticket: &Ticket, repo: &RepoInfo) {
    let path = std::path::Path::new(&repo.path);
    let base = git(path, &["rev-parse", "main"]);
    let branch = format!("otaq/{}", ticket.key);
    git(path, &["branch", &branch, "main"]);
    let pool = s.board.store().pool();
    for (field, value) in [
        (repos::tickets::Field::Branch, branch.as_str()),
        (repos::tickets::Field::BaseSha, base.trim()),
    ] {
        repos::tickets::set(pool, &ticket.id, &repo.id, field, Some(value))
            .await
            .unwrap();
    }
    git(path, &["checkout", "--quiet", &branch]);
    commit(path, "avatar.rs", "upload\n");
    git(path, &["checkout", "--quiet", "main"]);
}

#[tokio::test]
async fn a_second_repo_is_listed_and_removing_it_waits_for_open_tickets_that_changed_it() {
    let s = TestService::start().await;
    s.add_project("shop-web").await;
    let c = client(&s).await;

    // Add repo: a second git repo is listed after the first, with its own base branch.
    let backend = s.repos.repo("backend", 1);
    let info = project(c.request(add(&backend)).await);
    let names: Vec<&str> = info.repos.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["shop-web", "backend"]);
    assert_eq!(info.repos[1].base_branch, "main");
    let listed = match c.request(Request::ProjectList).await.unwrap() {
        Reply::Projects(p) => p,
        other => panic!("{other:?}"),
    };
    assert_eq!(listed[0].repos, info.repos);

    // The same repo twice, and a folder that isn't a git repo, are refused with their messages.
    let (code, message) = refused(c.request(add(&backend)).await);
    assert_eq!(code, Refusal::AlreadyInProject.as_str());
    assert_eq!(message, "backend is already in shop-web");
    let notes = s.repos.plain_folder("notes");
    let (code, message) = refused(c.request(add(&notes)).await);
    assert_eq!(code, Refusal::NotAGitRepo.as_str());
    assert!(
        message.ends_with("notes isn\u{2019}t a git repository. Choose a folder that has one, or run git init in it first."),
        "{message}"
    );

    // An open ticket changed backend: removing backend is refused naming it, and checking says so too.
    let ticket = s.create("SHOP", "Avatar upload").await;
    change(&s, &ticket, &info.repos[1]).await;
    for check in [true, false] {
        let (code, message) = refused(c.request(remove(&info.repos[1], check)).await);
        assert_eq!(code, Refusal::RepoChanged.as_str());
        assert_eq!(
            message,
            "backend has changes in SHOP-1. It can be removed once they\u{2019}re finished."
        );
    }

    // shop-web, which no open ticket changed, can be removed at once; its folder is left as it is.
    assert!(matches!(
        c.request(remove(&info.repos[0], true)).await,
        Ok(Reply::Ok)
    ));
    assert!(matches!(
        c.request(remove(&info.repos[0], false)).await,
        Ok(Reply::Ok)
    ));
    assert!(
        std::path::Path::new(&info.repos[0].path)
            .join(".git")
            .is_dir()
    );
    let left = s.board.project_info_of("SHOP").await.unwrap();
    assert_eq!(
        left.repos
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["backend"]
    );

    // The project keeps at least one repo.
    let (code, _) = refused(c.request(remove(&left.repos[0], false)).await);
    assert_eq!(code, Refusal::LastRepo.as_str());
    s.stop().await;
}

#[tokio::test]
async fn one_repo_is_the_home_at_most() {
    let s = TestService::start().await;
    s.add_project("shop-web").await;
    let c = client(&s).await;
    let info = project(c.request(add(&s.repos.repo("backend", 1))).await);
    let home = |repo: &RepoInfo, home: bool| {
        Request::ProjectRepoHome(RepoHomeParams {
            project: "SHOP".into(),
            repo: repo.id.clone(),
            home,
        })
    };
    let homes = |p: &otaq_core::board::snapshot::ProjectInfo| -> Vec<bool> {
        p.repos.iter().map(|r| r.home).collect()
    };
    assert_eq!(homes(&info), [false, false]);
    let marked = project(c.request(home(&info.repos[0], true)).await);
    assert_eq!(homes(&marked), [true, false]);
    // Marking another moves the home.
    let moved = project(c.request(home(&info.repos[1], true)).await);
    assert_eq!(homes(&moved), [false, true]);
    let unmarked = project(c.request(home(&info.repos[1], false)).await);
    assert_eq!(homes(&unmarked), [false, false]);
    // Another project's repo id is unknown here.
    let other = RepoInfo {
        id: "elsewhere".into(),
        ..info.repos[0].clone()
    };
    assert!(c.request(home(&other, true)).await.is_err());
    s.stop().await;
}

#[tokio::test]
async fn a_repo_another_project_has_can_be_added_too() {
    let s = TestService::start().await;
    s.add_project("shop-web").await;
    let billing = s.add_project("billing-api").await;
    let c = client(&s).await;
    // billing-api is BILL's; adding it to SHOP is fine (138).
    let info = project(
        c.request(add(std::path::Path::new(&billing.one_repo().path)))
            .await,
    );
    assert_eq!(
        info.repos
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["shop-web", "billing-api"]
    );
    s.stop().await;
}

/// One repo in two projects (138): each project's info names the other, a repo in only one project names none, and
/// removing it from SHOP checks only SHOP's open tickets (BILL's changed ticket doesn't hold it) and leaves BILL with it.
#[tokio::test]
async fn a_repo_in_two_projects_names_the_other_and_is_removed_from_one() {
    let s = TestService::start().await;
    s.add_project("shop-web").await;
    let billing = s.add_project("billing-api").await;
    let c = client(&s).await;
    let shop = project(
        c.request(add(std::path::Path::new(&billing.one_repo().path)))
            .await,
    );
    let also = |p: &otaq_core::board::snapshot::ProjectInfo| -> Vec<Vec<String>> {
        p.repos.iter().map(|r| r.also_in.clone()).collect()
    };
    assert_eq!(also(&shop), [vec![], vec!["BILL".to_owned()]]);
    let bill = s.board.project_info_of("BILL").await.unwrap();
    assert_eq!(also(&bill), [vec!["SHOP".to_owned()]]);

    // BILL's ticket changed billing-api; SHOP's has none, so SHOP may remove it.
    let busy = s.create("BILL", "Invoices").await;
    change(&s, &busy, &bill.repos[0]).await;
    assert!(matches!(
        c.request(remove(&shop.repos[1], false)).await,
        Ok(Reply::Ok)
    ));
    let shop = s.board.project_info_of("SHOP").await.unwrap();
    assert_eq!(shop.repos.len(), 1);
    assert_eq!(also(&shop), [Vec::<String>::new()]);
    let bill = s.board.project_info_of("BILL").await.unwrap();
    assert_eq!(bill.repos.len(), 1);
    assert_eq!(also(&bill), [Vec::<String>::new()]);
    s.stop().await;
}

#[tokio::test]
async fn a_repo_added_later_is_in_the_tickets_that_start_after_it() {
    let s = TestService::start().await;
    s.add_project("shop-web").await;
    let waiting = s.create("SHOP", "Not started yet").await;
    let started = s.create("SHOP", "Working").await;
    s.give_worktree(&started).await;
    let c = client(&s).await;
    let info = project(c.request(add(&s.repos.repo("backend", 1))).await);

    let rows = |t: &Ticket| {
        let pool = s.board.store().pool();
        let id = t.id.clone();
        async move {
            repos::tickets::of_ticket(pool, &id)
                .await
                .unwrap()
                .into_iter()
                .map(|r| r.name)
                .collect::<Vec<_>>()
        }
    };
    // A ticket that hasn't started sees backend when it starts; a started one keeps the repos it started with.
    assert_eq!(rows(&waiting).await, ["shop-web", "backend"]);
    assert_eq!(rows(&started).await, ["shop-web"]);
    // A ticket made now has both.
    let new = s.create("SHOP", "New").await;
    assert_eq!(rows(&new).await, ["shop-web", "backend"]);
    let backend = repos::tickets::row(s.board.store().pool(), &waiting.id, &info.repos[1].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(backend.base_branch.as_deref(), Some("main"));
    s.stop().await;
}

#[tokio::test]
async fn a_home_offers_the_git_repos_inside_its_folder() {
    let s = TestService::start().await;
    let home = s.repos.repo("shop", 1);
    for inside in ["backend", "frontend"] {
        let repo = home.join(inside);
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "--quiet", "-b", "develop"]);
        commit(&repo, "README.md", "hi\n");
    }
    std::fs::create_dir_all(home.join("docs")).unwrap();
    let c = client(&s).await;
    let found = match c
        .request(Request::ProjectReposInside(PathParams {
            path: home.display().to_string(),
        }))
        .await
        .unwrap()
    {
        Reply::FoundRepos(found) => found,
        other => panic!("{other:?}"),
    };
    let found: Vec<(&str, &str)> = found
        .iter()
        .map(|f| (f.name.as_str(), f.base_branch.as_str()))
        .collect();
    assert_eq!(found, [("backend", "develop"), ("frontend", "develop")]);
    // The repos' shared folder needn't be a git repo itself (134, refined 2026-11-30): its repos are found.
    let product = s.repos.plain_folder("product");
    for inside in ["backend", "frontend"] {
        let repo = product.join(inside);
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "--quiet", "-b", "main"]);
        commit(&repo, "README.md", "hi\n");
    }
    let shared = match c
        .request(Request::ProjectReposInside(PathParams {
            path: product.display().to_string(),
        }))
        .await
        .unwrap()
    {
        Reply::FoundRepos(found) => found,
        other => panic!("{other:?}"),
    };
    let shared: Vec<&str> = shared.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(shared, ["backend", "frontend"]);
    // A folder with no git repo in it or inside it is refused as not a git repository.
    let plain = s.repos.plain_folder("plain");
    assert!(
        c.request(Request::ProjectReposInside(PathParams {
            path: plain.display().to_string(),
        }))
        .await
        .is_err()
    );
    // A filesystem root that isn't a git repo is refused as before, without being looked into (134, refined
    // 2026-11-30).
    let root = plain.ancestors().last().unwrap().display().to_string();
    let refused = c
        .request(Request::ProjectReposInside(PathParams {
            path: root.clone(),
        }))
        .await
        .unwrap_err();
    let ClientError::Service(body) = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(body.message, format!("{root} isn't a git repository"));
    s.stop().await;
}

/// Removing is soft (133): the repo leaves the project's list, its new tickets and the tickets that never started, but
/// a running ticket keeps its row and worktree there, a Done ticket keeps its history, and adding the folder again
/// brings the same repo back.
#[tokio::test]
async fn a_removed_repo_stays_with_the_tickets_that_started_with_it() {
    use otaq_core::domain::Status;

    let s = TestService::start().await;
    s.add_project("shop-web").await;
    let c = client(&s).await;
    let backend_path = s.repos.repo("backend", 1);
    let info = project(c.request(add(&backend_path)).await);
    let backend = info.repos[1].clone();
    let pool = s.board.store().pool();

    // A running ticket with its worktree in backend, at base: it didn't change backend.
    let running = s.create("SHOP", "Working").await;
    s.give_worktree(&running).await;
    let worktree = s.repos.repo("wt-backend", 1);
    let head = git(&worktree, &["rev-parse", "HEAD"]);
    repos::tickets::set_started(
        pool,
        &running.id,
        &backend.id,
        "otaq/SHOP-1",
        head.trim(),
        &worktree.display().to_string(),
    )
    .await
    .unwrap();
    // A Done ticket that landed in backend.
    let done = s.create("SHOP", "Shipped").await;
    repos::tickets::set_landed(pool, &done.id, &backend.id, true, Some("abc123"))
        .await
        .unwrap();
    s.force_status(&done, Status::Merged).await;
    // An open ticket that never started.
    let waiting = s.create("SHOP", "Not started").await;

    assert!(matches!(
        c.request(remove(&backend, false)).await,
        Ok(Reply::Ok)
    ));
    let names = |rows: Vec<repos::tickets::TicketRepo>| -> Vec<String> {
        rows.into_iter().map(|r| r.name).collect()
    };
    // Gone from the project: its list, and what new tickets get.
    let now = s.board.project_info_of("SHOP").await.unwrap();
    assert_eq!(
        now.repos
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["shop-web"]
    );
    let new = s.create("SHOP", "New").await;
    assert_eq!(
        names(repos::tickets::of_ticket(pool, &new.id).await.unwrap()),
        ["shop-web"]
    );
    assert_eq!(
        names(repos::tickets::of_ticket(pool, &waiting.id).await.unwrap()),
        ["shop-web"]
    );
    // The running ticket keeps its row and worktree, marked as a removed repo, for its work and for cleanup.
    let row = repos::tickets::row(pool, &running.id, &backend.id)
        .await
        .unwrap()
        .expect("the running ticket's row in backend");
    assert_eq!(row.worktree_path, Some(worktree.display().to_string()));
    assert_eq!(row.branch_name.as_deref(), Some("otaq/SHOP-1"));
    assert!(row.repo_removed_at.is_some());
    let ticket = s.board.ticket(&running.key.to_string()).await.unwrap();
    assert_eq!(
        ticket
            .repos
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["shop-web", "backend"]
    );
    // The Done ticket keeps its history there.
    let row = repos::tickets::row(pool, &done.id, &backend.id)
        .await
        .unwrap()
        .expect("the Done ticket's row in backend");
    assert!(row.landed);
    assert_eq!(row.merge_commit_sha.as_deref(), Some("abc123"));
    // The project keeps at least one repo: removed ones don't count.
    let (code, _) = refused(c.request(remove(&now.repos[0], false)).await);
    assert_eq!(code, Refusal::LastRepo.as_str());
    // It is no longer the project's to remove.
    assert!(matches!(
        c.request(remove(&backend, false)).await,
        Err(ClientError::Service(_))
    ));

    // Adding the folder again brings the same repo back, last, and the unstarted tickets see it again.
    let back = project(c.request(add(&backend_path)).await);
    assert_eq!(
        back.repos
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["shop-web", "backend"]
    );
    assert_eq!(back.repos[1].id, backend.id);
    assert_eq!(
        names(repos::tickets::of_ticket(pool, &waiting.id).await.unwrap()),
        ["shop-web", "backend"]
    );
    let row = repos::tickets::row(pool, &running.id, &backend.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.worktree_path, Some(worktree.display().to_string()));
    assert_eq!(row.repo_removed_at, None);
    // And it is in this project once.
    let (code, _) = refused(c.request(add(&backend_path)).await);
    assert_eq!(code, Refusal::AlreadyInProject.as_str());
    s.stop().await;
}
