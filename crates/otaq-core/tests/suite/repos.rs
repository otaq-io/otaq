//! A project's repos and a ticket's rows in them (tuq 121, 123, 133, 137; several-repos piece 1): every project has
//! one repo, named after its folder; more can be added and removed (the screens are piece 2's); a ticket gets a row
//! per repo and "changed" is read from git.

use otaq_core::git::Git;
use otaq_core::git::testing::{commit, git};
use otaq_core::repos::{self, AddRepo, RemoveRepo, RepoSettings};

use crate::common::{Fixture, me, shop_input};

fn path_git() -> Git {
    Git::find().unwrap()
}

#[tokio::test]
async fn a_new_project_is_one_repo_named_after_its_folder() {
    let f = Fixture::shop().await;
    let project = f.board.project("SHOP").await.unwrap();
    let listed = repos::list(f.board.store().pool(), &project.id)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    let repo = &listed[0];
    assert_eq!(repo.name, "shop-web");
    assert_eq!(
        repo.path,
        f.repos.root().join("shop-web").display().to_string()
    );
    assert_eq!(repo.base_branch, "main");
    assert!(!repo.home);
    assert_eq!(project.repos, listed);

    // Its ticket gets a row on it, at the repo's base.
    let t = f.create("Checkout API").await;
    assert_eq!(t.repos.len(), 1);
    assert_eq!(
        (
            t.repos[0].repo.as_str(),
            t.repos[0].name.as_str(),
            t.base().branch()
        ),
        (repo.id.as_str(), "shop-web", "main")
    );
    let info = f.board.project_info_of("SHOP").await.unwrap();
    assert_eq!(info.repos, [repos::RepoInfo::from(repo)]);
}

#[tokio::test]
async fn adding_takes_git_repos_once_per_project_and_another_projects_too() {
    let f = Fixture::shop().await;
    f.add_project("billing-api").await;
    let shop = f.board.project("SHOP").await.unwrap();
    let tool = path_git();
    let store = f.board.store();

    let backend = f.repos.repo("backend", 1);
    let AddRepo::Added(added) = repos::add(store, &tool, &shop.id, &backend).await.unwrap() else {
        panic!("backend is a git repo");
    };
    assert_eq!(
        (added.name.as_str(), added.base_branch.as_str()),
        ("backend", "main")
    );
    assert_eq!(
        repos::add(store, &tool, &shop.id, &backend).await.unwrap(),
        AddRepo::AlreadyInThisProject
    );
    let notes = f.repos.plain_folder("notes");
    assert_eq!(
        repos::add(store, &tool, &shop.id, &notes).await.unwrap(),
        AddRepo::NotAGitRepo
    );
    // Another project having it is fine (138).
    let billing = f.board.project("BILL").await.unwrap();
    assert!(matches!(
        repos::add(store, &tool, &billing.id, &backend)
            .await
            .unwrap(),
        AddRepo::Added(_)
    ));

    let names: Vec<String> = repos::list(store.pool(), &shop.id)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(names, ["shop-web", "backend"]);
    // A ticket made now has a row in both.
    let t = f.create("Avatar upload").await;
    let rows = repos::tickets::of_ticket(store.pool(), &t.id)
        .await
        .unwrap();
    assert_eq!(
        rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["shop-web", "backend"]
    );
}

#[tokio::test]
async fn removing_is_refused_while_an_open_ticket_changed_it() {
    let f = Fixture::shop().await;
    let shop = f.board.project("SHOP").await.unwrap();
    let tool = path_git();
    let store = f.board.store();
    assert_eq!(
        repos::remove(store, &tool, &shop.one_repo().id)
            .await
            .unwrap(),
        RemoveRepo::LastRepo
    );

    let backend = f.repos.repo("backend", 1);
    let frontend = f.repos.repo("frontend", 1);
    let AddRepo::Added(backend_row) = repos::add(store, &tool, &shop.id, &backend).await.unwrap()
    else {
        panic!()
    };
    let AddRepo::Added(frontend_row) = repos::add(store, &tool, &shop.id, &frontend).await.unwrap()
    else {
        panic!()
    };
    let t = f
        .board
        .create_ticket(
            &otaq_core::board::tickets::NewTicketInput {
                title: "Avatar upload".into(),
                ..shop_input()
            },
            &me(),
        )
        .await
        .unwrap();
    // The ticket's branch in backend has a commit beyond its base; in frontend it has none.
    for (repo, row) in [(&backend, &backend_row), (&frontend, &frontend_row)] {
        let base = git(repo, &["rev-parse", "main"]);
        git(repo, &["branch", "otaq/SHOP-1", "main"]);
        repos::tickets::set(
            store.pool(),
            &t.id,
            &row.id,
            repos::tickets::Field::Branch,
            Some("otaq/SHOP-1"),
        )
        .await
        .unwrap();
        repos::tickets::set(
            store.pool(),
            &t.id,
            &row.id,
            repos::tickets::Field::BaseSha,
            Some(&base),
        )
        .await
        .unwrap();
    }
    git(&backend, &["checkout", "--quiet", "otaq/SHOP-1"]);
    commit(&backend, "avatar.rs", "upload\n");
    git(&backend, &["checkout", "--quiet", "main"]);

    let changed = repos::changed(store.pool(), &tool, &t.id).await.unwrap();
    assert_eq!(
        changed.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["backend"]
    );
    assert_eq!(
        repos::remove(store, &tool, &backend_row.id).await.unwrap(),
        RemoveRepo::ChangedBy(vec!["SHOP-1".to_owned()])
    );
    assert_eq!(
        repos::remove(store, &tool, &frontend_row.id).await.unwrap(),
        RemoveRepo::Removed
    );
    // Nothing in the removed repo's folder is touched.
    assert!(frontend.join(".git").exists());
    let names: Vec<String> = repos::list(store.pool(), &shop.id)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(names, ["shop-web", "backend"]);
}

#[tokio::test]
async fn a_repos_settings_are_its_own_and_the_project_reads_its_one_repos() {
    let f = Fixture::shop().await;
    let shop = f.board.project("SHOP").await.unwrap();
    let store = f.board.store();
    let repo = &shop.one_repo().id;
    assert_eq!(
        repos::settings(store.pool(), repo).await.unwrap(),
        RepoSettings::default()
    );

    // Saving the project's settings puts the repo's part on the repo's row and the rest on the project (137).
    let mut settings = f.board.project_settings("SHOP").await.unwrap();
    settings.setup_command = "npm ci".into();
    settings.env_files = vec![".env.local".into()];
    settings.project_notes = "Use pnpm".into();
    f.board
        .save_project_settings("SHOP", &settings)
        .await
        .unwrap();
    let own = repos::settings(store.pool(), repo).await.unwrap();
    assert_eq!(
        (own.setup_command.as_str(), own.env_files.as_slice()),
        ("npm ci", [".env.local".to_owned()].as_slice())
    );
    let project_json: String =
        sqlx::query_scalar("SELECT settings_json FROM projects WHERE key = 'SHOP'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert!(project_json.contains("Use pnpm"), "{project_json}");
    assert!(!project_json.contains("npm ci"), "{project_json}");

    // A repo's own settings, written as the repo's, are what the project reads.
    repos::set_settings(
        store.pool(),
        repo,
        &RepoSettings {
            merge_check: Some("npm test".into()),
            warm_builds: false,
            ..own
        },
    )
    .await
    .unwrap();
    let read = f.board.project_settings("SHOP").await.unwrap();
    assert_eq!(read.merge_check(), Some("npm test"));
    assert!(!read.warm_builds);
    assert_eq!(read.project_notes, "Use pnpm");
}
