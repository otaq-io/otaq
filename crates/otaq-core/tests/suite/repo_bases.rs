//! Each repo's own base branch (d0051, tuq 137): a project of two repos on different bases (shop-web `main`, frontend
//! `develop`) keeps them apart. Project settings sets one repo's base (`project.repo_base`), a new ticket
//! starts each repo on its own base, the editor's save moves one repo's base (`ticket.update` with `repo_bases`) and
//! leaves the other's alone, and linked tickets must agree in every repo they share. Over the socket, as the app asks.

use otaq_core::board::Refusal;
use otaq_core::board::snapshot::ProjectInfo;
use otaq_core::board::tickets::{RepoBase, Ticket, TicketUpdate};
use otaq_core::client::{Client, ClientConfig, ClientError};
use otaq_core::git::testing::git;
use otaq_core::protocol::{
    BranchesParams, DepParams, Reply, RepoAddParams, RepoBaseParams, Request, TicketUpdateParams,
};
use otaq_core::service::testing::TestService;

async fn client(s: &TestService) -> Client {
    Client::connect(ClientConfig::new(&s.data)).await.unwrap()
}

fn project(reply: Result<Reply, ClientError>) -> ProjectInfo {
    match reply {
        Ok(Reply::Project(p)) => p,
        other => panic!("{other:?}"),
    }
}

fn ticket(reply: Result<Reply, ClientError>) -> Ticket {
    match reply {
        Ok(Reply::Ticket(t)) => *t,
        other => panic!("{other:?}"),
    }
}

fn bases(t: &Ticket) -> Vec<(String, String)> {
    t.repos
        .iter()
        .map(|r| (r.name.clone(), r.base.branch().to_owned()))
        .collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_owned(), b.to_owned())
}

/// SHOP with shop-web (`main`) and frontend, whose base Project settings sets to `develop` on its own.
async fn two_repos(s: &TestService, c: &Client) -> ProjectInfo {
    s.add_project("shop-web").await;
    let frontend = s.repos.repo("frontend", 1);
    git(&frontend, &["branch", "develop", "main"]);
    let info = project(
        c.request(Request::ProjectRepoAdd(RepoAddParams {
            project: "SHOP".into(),
            path: frontend.display().to_string(),
        }))
        .await,
    );
    let info = project(
        c.request(Request::ProjectRepoBase(RepoBaseParams {
            project: "SHOP".into(),
            repo: info.repos[1].id.clone(),
            base_branch: "develop".into(),
        }))
        .await,
    );
    let shown: Vec<(&str, &str)> = info
        .repos
        .iter()
        .map(|r| (r.name.as_str(), r.base_branch.as_str()))
        .collect();
    assert_eq!(shown, [("shop-web", "main"), ("frontend", "develop")]);
    info
}

#[tokio::test]
async fn saving_one_repos_base_leaves_the_other_repos_alone() {
    let s = TestService::start().await;
    let c = client(&s).await;
    let info = two_repos(&s, &c).await;
    let frontend = info.repos[1].id.clone();

    // A new ticket starts each repo on its own base.
    let t = s.create("SHOP", "Profile page").await;
    assert_eq!(
        bases(&t),
        [pair("shop-web", "main"), pair("frontend", "develop")]
    );

    // The editor moves frontend's base alone.
    git(
        std::path::Path::new(&info.repos[1].path),
        &["branch", "release/2.3", "main"],
    );
    let update = |repo_bases: Vec<RepoBase>| {
        Request::TicketUpdate(TicketUpdateParams {
            key: t.key.to_string(),
            update: TicketUpdate {
                repo_bases,
                ..TicketUpdate::default()
            },
        })
    };
    let moved = ticket(
        c.request(update(vec![RepoBase {
            repo: frontend.clone(),
            base_branch: "release/2.3".into(),
        }]))
        .await,
    );
    assert_eq!(
        bases(&moved),
        [pair("shop-web", "main"), pair("frontend", "release/2.3")]
    );

    // An empty base is refused, as a one-repo ticket's.
    let refused = c
        .request(update(vec![RepoBase {
            repo: frontend.clone(),
            base_branch: " ".into(),
        }]))
        .await;
    match refused {
        Err(ClientError::Service(e)) => assert_eq!(
            e.data.as_ref().and_then(|d| d["refusal"].as_str()),
            Some(Refusal::NoBaseBranch.as_str())
        ),
        other => panic!("refused, got {other:?}"),
    }

    // Linked tickets agree in every repo: a ticket on frontend's develop can't wait for one on release/2.3.
    let other = s.create("SHOP", "Avatar").await;
    let link = c
        .request(Request::DepAdd(DepParams {
            child: other.key.to_string(),
            parent: t.key.to_string(),
        }))
        .await;
    match link {
        Err(ClientError::Service(e)) => assert_eq!(
            e.message,
            format!(
                "{} merges into `develop` in frontend, {} into `release/2.3`. Linked tickets must use the same base \
                 branch.",
                other.key, t.key
            )
        ),
        other => panic!("refused, got {other:?}"),
    }

    // The branches listed are the repo's asked for.
    let Ok(Reply::Branches(b)) = c
        .request(Request::ProjectBranches(BranchesParams {
            project: "SHOP".into(),
            repo: Some(frontend),
        }))
        .await
    else {
        panic!("branches")
    };
    assert!(b.local.iter().any(|l| l == "release/2.3"), "{:?}", b.local);
    s.stop().await;
}
