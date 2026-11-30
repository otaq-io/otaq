//! `otaq prime`'s Repos section (tuq 121, 129, 135, 141; several-repos piece 6): a ticket of a project with several
//! repos is told every repo, its folder in the room, its instruction files and its skills, each skill named by its repo
//! and pointing at its own file, so two repos' `run-tests` stay apart; without a home, that the starting folder isn't
//! kept. A flow stage naming `backend:run-tests` passes the flow's checks, every tool has it, its stage's prime points
//! at that file, and its session is typed that file to follow, the same in all four tools. A one-repo ticket's prime
//! has no Repos section (its snapshots in `prime.rs` stay as they were).
//!
//! The room's folders are laid out by hand where the start would make them (`rooms/SHOP/SHOP-1/…`): prime only reads
//! them. Repos and `OTAQ_HOME` are temporary.

use std::path::{Path, PathBuf};

use otaq_core::agent_tools::Tool;
use otaq_core::board::projects::AddProject;
use otaq_core::flow::yaml;
use otaq_core::prime::{render, render_validate};
use otaq_core::service::testing::TestService;

/// SHOP at `first`, with `others` as more repos; `home` (a repo's name) marked as the home.
async fn project(w: &TestService, first: &Path, others: &[&Path], home: Option<&str>) {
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
        otaq_core::repos::add(
            w.board.store(),
            &otaq_core::git::Git::find().unwrap(),
            &project.id,
            other,
        )
        .await
        .unwrap();
    }
    if let Some(home) = home {
        let repos = otaq_core::repos::list(w.board.store().pool(), &project.id)
            .await
            .unwrap();
        let repo = repos.iter().find(|r| r.name == home).unwrap();
        otaq_core::repos::set_home(w.board.store(), &repo.id, true)
            .await
            .unwrap();
    }
}

/// A skill `name` in `at`'s `parts` folder (`.claude/skills`).
fn skill(at: &Path, parts: &str, name: &str, description: &str) {
    let folder = at.join(parts).join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\nRun them.\n"),
    )
    .unwrap();
}

fn file(at: &Path, name: &str) {
    std::fs::create_dir_all(at).unwrap();
    std::fs::write(at.join(name), "Rules.\n").unwrap();
}

fn room(w: &TestService) -> PathBuf {
    w.data.root().join("rooms").join("SHOP").join("SHOP-1")
}

/// The "## Repos" section of `text`, up to the next section.
fn section(text: &str) -> &str {
    let at = text
        .find("\n## Repos\n")
        .unwrap_or_else(|| panic!("no Repos section:\n{text}"));
    let rest = &text[at + 1..];
    let end = rest[3..].find("\n## ").map_or(rest.len(), |e| e + 3);
    &rest[..end]
}

#[tokio::test(flavor = "multi_thread")]
async fn two_repos_without_a_home_are_listed_with_their_instructions_and_skills_apart() {
    let w = TestService::start().await;
    let web = w.repos.repo("shop-web", 1);
    let backend = w.repos.repo("backend", 1);
    project(&w, &web, &[&backend], None).await;
    let t = w.create("SHOP", "Coupons").await;
    // The room: each repo's worktree by name, as the start lays it out.
    let root = room(&w);
    file(&root.join("backend"), "AGENTS.md");
    file(&root.join("shop-web"), "CLAUDE.md");
    skill(
        &root.join("backend"),
        ".claude/skills",
        "run-tests",
        "Runs the API's tests.",
    );
    skill(
        &root.join("shop-web"),
        ".agents/skills",
        "run-tests",
        "Runs the UI's tests",
    );

    let claude = w.adapters.get(Tool::Claude);
    let context = w
        .board
        .prime_context(&t.key.to_string(), claude)
        .await
        .unwrap();
    let text = render(&context);
    let cmd = "git -C shop-web status";
    assert_eq!(
        section(&text),
        format!(
            "## Repos\n\n\
             This ticket's room holds the project's 2 repos, each its own git repository with the ticket's branch. \
             You start in a folder that belongs to no repo and isn't kept: anything that should be delivered goes \
             inside a repo. Read a repo's instructions before changing it, run git inside a repo (`{cmd}`), never in \
             this folder. Commit in each repo you change.\n\
             \n\
             - shop-web (`shop-web/`): read shop-web/CLAUDE.md before changing it.\n  \
             - shop-web \u{b7} run-tests: Runs the UI's tests. Read shop-web/.agents/skills/run-tests/SKILL.md and \
             follow it when relevant.\n\
             - backend (`backend/`): read backend/AGENTS.md before changing it.\n  \
             - backend \u{b7} run-tests: Runs the API's tests. Read backend/.claude/skills/run-tests/SKILL.md and \
             follow it when relevant.\n"
        )
    );
    // Beside the instructions: before the stage.
    assert!(text.find("## Repos").unwrap() < text.find("## Your stage").unwrap());

    // The checker's has the same repos, in a judge's words (129).
    let checker = w
        .board
        .validate_prime_for(&t.key.to_string(), claude)
        .await
        .unwrap();
    let checked = render_validate(&checker);
    let checked = section(&checked);
    assert!(
        checked.contains(
            "Read a repo's instructions before judging its changes, and run git inside a repo (`git -C shop-web \
             status`), never in this folder. Judge every repo the ticket changed, and where one calls another, check \
             that they still work together."
        ),
        "{checked}"
    );
    assert!(
        checked.contains(
            "- backend (`backend/`): read backend/AGENTS.md before judging its changes.\n"
        )
    );
    assert!(checked.contains("backend/.claude/skills/run-tests/SKILL.md"));
    assert!(checked.contains("shop-web/.agents/skills/run-tests/SKILL.md"));
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_a_home_the_agent_starts_in_it_and_the_repos_sit_inside() {
    let w = TestService::start().await;
    let home = w.repos.repo("shop", 1);
    let backend = w.repos.repo("shop/services/backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    project(&w, &home, &[&backend, &frontend], Some("shop")).await;
    let t = w.create("SHOP", "Coupons").await;
    let root = room(&w);
    file(&root, "AGENTS.md");
    file(&root.join("services/backend"), "AGENTS.md");
    file(&root.join("services/backend"), "CLAUDE.md");
    std::fs::create_dir_all(root.join("frontend")).unwrap();
    skill(
        &root.join("services/backend"),
        ".claude/skills",
        "run-tests",
        "Runs the API's tests.",
    );
    skill(
        &root.join("frontend"),
        ".github/skills",
        "run-tests",
        "Runs the UI's tests.",
    );

    let codex = w.adapters.get(Tool::Codex);
    let context = w
        .board
        .prime_context(&t.key.to_string(), codex)
        .await
        .unwrap();
    let text = render(&context);
    assert_eq!(
        section(&text),
        "## Repos\n\n\
         This ticket's room holds the project's 3 repos, each its own git repository with the ticket's branch. You \
         start in the home, `shop`: the other repos sit inside it at the folders below, and the home's git doesn't \
         see them. Read a repo's instructions before changing it, run git inside the repo you work in (`git -C \
         services/backend status`): the home's git covers only its own files. Commit in each repo you change.\n\
         \n\
         - shop (the home, this folder): read AGENTS.md before changing it.\n\
         - backend (`services/backend/`): read services/backend/AGENTS.md and services/backend/CLAUDE.md before \
         changing it.\n  \
         - backend \u{b7} run-tests: Runs the API's tests. Read services/backend/.claude/skills/run-tests/SKILL.md \
         and follow it when relevant.\n\
         - frontend (`frontend/`).\n  \
         - frontend \u{b7} run-tests: Runs the UI's tests. Read frontend/.github/skills/run-tests/SKILL.md and follow \
         it when relevant.\n"
    );
    assert!(
        !text.contains("isn't kept"),
        "with a home the starting folder is the home's"
    );

    // Noyan runs in the user's checkout of the home, and sees the repos there.
    let noyan = w.board.project_prime("SHOP", None).await.unwrap();
    assert_eq!(noyan.repo_path, home.display().to_string());
    let noyan = otaq_core::project_agents::prime::render(&noyan);
    let noyan = section(&noyan);
    assert!(noyan.contains("You run in the home, `shop`."), "{noyan}");
    assert!(noyan.contains("- backend (`services/backend/`)"), "{noyan}");
    assert!(
        noyan.contains(&format!("- frontend (`{}`)", frontend.display())),
        "a repo outside the home is named in full: {noyan}"
    );
    w.stop().await;
}

/// 135: a flow stage names a repo's skill as `<repo>:<skill>`: the flow's checks pass it, every tool has it, the
/// stage's prime points at its file, and the stage's session is typed that file to follow in all four tools.
#[tokio::test(flavor = "multi_thread")]
async fn a_stage_naming_a_repos_skill_is_given_its_file_in_every_tool() {
    let w = TestService::start().await;
    let web = w.repos.repo("shop-web", 1);
    let backend = w.repos.repo("backend", 1);
    // In the user's checkouts too: the flow editor asks before any room exists.
    skill(
        &backend,
        ".claude/skills",
        "run-tests",
        "Runs the API's tests.",
    );
    skill(&web, ".claude/skills", "run-tests", "Runs the UI's tests.");
    project(&w, &web, &[&backend], None).await;
    let t = w.create("SHOP", "Coupons").await;
    let key = t.key.to_string();
    let root = room(&w);
    skill(
        &root.join("backend"),
        ".claude/skills",
        "run-tests",
        "Runs the API's tests.",
    );
    skill(
        &root.join("shop-web"),
        ".claude/skills",
        "run-tests",
        "Runs the UI's tests.",
    );

    let mut flow = yaml::read(otaq_core::naming::DEFAULT_FLOW_YAML).unwrap();
    for stage in &mut flow.flow.stages {
        match stage.id.as_str() {
            "dev" => stage.skill = Some("backend:run-tests".into()),
            "validate" => stage.skill = Some("shop-web:run-tests".into()),
            _ => {}
        }
    }
    let written = yaml::write(&flow);
    let read = yaml::read(&written).unwrap();
    assert_eq!(
        read.flow.stage("dev").unwrap().skill.as_deref(),
        Some("backend:run-tests")
    );
    otaq_core::flow::check(&read.flow).unwrap();
    otaq_core::flow::check_skills(&read.flow, |_| false).unwrap();
    w.board.use_flow_for_tests("SHOP", &read).await;

    // Every tool has it, for the project and for the ticket: no "nobody has this skill", no hold.
    for ticket in [None, Some(key.as_str())] {
        assert_eq!(
            w.board
                .skill_tools("SHOP", ticket, "backend:run-tests")
                .await,
            Tool::ALL.to_vec(),
            "{ticket:?}"
        );
    }
    assert!(
        w.board
            .skill_tools("SHOP", None, "backend:deploy")
            .await
            .is_empty()
    );

    // The stage's prime points at the file, in every tool's prime alike.
    let your_stage = |text: &str| {
        let at = text.find("## Your stage").expect("a stage");
        let end = text[at..].find(".\n").unwrap();
        text[at..at + end + 1].to_owned()
    };
    for &tool in Tool::ALL {
        let adapter = w.adapters.get(tool);
        let context = w.board.prime_context(&key, adapter).await.unwrap();
        assert_eq!(
            your_stage(&render(&context)),
            "## Your stage\n\nDev, with the skill `backend:run-tests`: read \
             backend/.claude/skills/run-tests/SKILL.md and follow it."
        );
        let checker = w.board.validate_prime_for(&key, adapter).await.unwrap();
        assert_eq!(
            your_stage(&render_validate(&checker)),
            "## Your stage\n\nValidate, with the skill `shop-web:run-tests`: read \
             shop-web/.claude/skills/run-tests/SKILL.md and follow it."
        );
        // What its session is typed to run it.
        assert_eq!(
            w.board
                .task_skill_prompt(&t, adapter, "backend:run-tests")
                .await,
            "Read backend/.claude/skills/run-tests/SKILL.md and follow it: it is your stage's skill, backend \u{b7} \
             run-tests.",
            "{tool}"
        );
        // Any other skill is typed as the tool types it.
        assert_eq!(
            w.board.task_skill_prompt(&t, adapter, "team-dev").await,
            adapter.skill_prompt("team-dev")
        );
    }
    w.stop().await;
}

/// 135 (refined, 0.4 regression issue 6): `skills.list` for a several-repo project, which Pick a skill… shows, lists
/// each repo's skills by `<repo>:<skill>`, read in the user's checkout of that repo (no ticket is open), the
/// project's repos in order: two repos' `run-tests` are two skills. The repo whose skills are the project's own (here
/// the first, with no home) has no group, nor has a repo named `otaq` or `tuq` (refined 2026-11-30). A one-repo
/// project's list has none.
#[tokio::test(flavor = "multi_thread")]
async fn the_flow_editors_skills_list_each_repos_skills_by_repo() {
    let w = TestService::start().await;
    let web = w.repos.repo("shop-web", 1);
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    let otaq = w.repos.repo("otaq", 1);
    let tuq = w.repos.repo("tuq", 1);
    skill(
        &backend,
        ".claude/skills",
        "run-tests",
        "Runs the API's tests.",
    );
    skill(
        &frontend,
        ".agents/skills",
        "run-tests",
        "Runs the UI's tests.",
    );
    skill(&web, ".claude/skills", "deploy", "Deploys the shop.");
    skill(&otaq, ".claude/skills", "lint", "Lints.");
    skill(&tuq, ".claude/skills", "lint", "Lints.");
    project(&w, &web, &[&backend, &frontend, &otaq, &tuq], None).await;
    let skills = w.board.found_skills("SHOP").await.unwrap();
    type Row<'a> = (&'a str, Option<&'a str>, Option<&'a str>, &'a [Tool]);
    let repos: Vec<Row> = skills
        .iter()
        .filter(|s| s.repo.is_some())
        .map(|s| {
            (
                s.name.as_str(),
                s.repo.as_deref(),
                s.description.as_deref(),
                s.tools.as_slice(),
            )
        })
        .collect();
    assert_eq!(
        repos,
        [
            (
                "backend:run-tests",
                Some("backend"),
                Some("Runs the API's tests."),
                Tool::ALL
            ),
            (
                "frontend:run-tests",
                Some("frontend"),
                Some("Runs the UI's tests."),
                Tool::ALL
            ),
        ]
    );
    // Read where it is, in the user's checkout: nothing is copied.
    let place = &skills
        .iter()
        .find(|s| s.name == "backend:run-tests")
        .unwrap()
        .places[0];
    assert_eq!(
        place.path.canonicalize().unwrap(),
        backend
            .join(".claude/skills/run-tests")
            .canonicalize()
            .unwrap()
    );
    w.stop().await;

    let w = TestService::start().await;
    let web = w.repos.repo("shop-web", 1);
    skill(&web, ".claude/skills", "run-tests", "Runs the tests.");
    project(&w, &web, &[], None).await;
    let skills = w.board.found_skills("SHOP").await.unwrap();
    assert!(skills.iter().all(|s| s.repo.is_none()));
    w.stop().await;
}

/// 135 (refined 2026-11-30): with a home, the home's skills are the project's own and get no `<repo>:` group; the
/// repos inside it do.
#[tokio::test(flavor = "multi_thread")]
async fn the_homes_skills_get_no_repo_group() {
    let w = TestService::start().await;
    let backend = w.repos.repo("backend", 1);
    let home = w.repos.repo("product", 1);
    skill(&home, ".claude/skills", "release", "Releases.");
    skill(
        &backend,
        ".claude/skills",
        "run-tests",
        "Runs the API's tests.",
    );
    project(&w, &backend, &[&home], Some("product")).await;
    let skills = w.board.found_skills("SHOP").await.unwrap();
    let groups: Vec<&str> = skills
        .iter()
        .filter(|s| s.repo.is_some())
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(groups, ["backend:run-tests"]);
    w.stop().await;
}

/// A one-repo ticket gets no Repos section; a stage naming its repo's skill still gets the file.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_repo_ticket_has_no_repos_section() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    let t = w.create("SHOP", "Coupons").await;
    let worktree = w.give_worktree(&t).await;
    skill(&worktree, ".claude/skills", "run-tests", "Runs the tests.");
    file(&worktree, "AGENTS.md");
    let claude = w.adapters.get(Tool::Claude);
    let key = t.key.to_string();
    let context = w.board.prime_context(&key, claude).await.unwrap();
    assert!(context.repos.is_none());
    assert!(!render(&context).contains("## Repos"));
    let checker = w.board.validate_prime_for(&key, claude).await.unwrap();
    assert!(!render_validate(&checker).contains("## Repos"));
    let noyan = w.board.project_prime("SHOP", None).await.unwrap();
    assert!(noyan.repos.is_none());
    w.stop().await;
}
