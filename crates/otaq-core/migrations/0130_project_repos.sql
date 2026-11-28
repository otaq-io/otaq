-- no-transaction
-- A project is a list of git repos and a ticket's git state is one row per repo (tuq 121, 123, 137; tech spec
-- several-repos, "Repos become rows" and its decisions 1 and 9). Never edit once committed.
--
-- - `project_repos`: a project's repos (name, folder, base branch, home, the repo's own settings, MCP servers switched
--   off). Every project moves into one row, at its `repo_path` and `base_branch`.
-- - `ticket_repos`: a ticket's git state in one repo (branch, worktree, base branch and base commit, review and
--   approved heads, merge commit, PR url, number and state, landed). Every ticket moves into one row, on its
--   project's repo, every value carried over: a running ticket keeps its worktree path.
-- - The single git columns go: `projects.repo_path` (and its UNIQUE) and `projects.base_branch`; `tickets.base_branch`,
--   `branch_name`, `base_sha`, `review_head_sha`, `worktree_path`, `pr_url`, `pr_number`, `merge_commit_sha` and
--   `approved_sha`.
--
-- SQL can't name a repo after its folder (paths of either OS) nor split a settings document, so the rest runs in Rust
-- right after the migrations (`repos::upgrade`): every repo whose `name` is still empty is named after its folder and
-- takes its project's repo settings (setup command, env files, apps, merge check, warm builds), in one transaction.
--
-- `projects` loses a UNIQUE column, which SQLite can't drop in place: it is rebuilt the documented way, as 0074 rebuilt
-- `tickets`: foreign keys off (outside a transaction, so dropping the old table cascades nothing), copy, swap, foreign
-- keys on. Every row and id stays. The `tickets` columns are dropped in place (none is indexed or in a trigger).
PRAGMA foreign_keys = OFF;
PRAGMA legacy_alter_table = ON;
BEGIN;

CREATE TABLE project_repos (
    id            TEXT    NOT NULL PRIMARY KEY,
    project_id    TEXT    NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    name          TEXT    NOT NULL,                 -- its folder's name at first; unique in its project
    path          TEXT    NOT NULL,                 -- the user's checkout
    base_branch   TEXT    NOT NULL,
    home          BOOLEAN NOT NULL DEFAULT FALSE,   -- holds the project's shared files (121)
    settings_json TEXT    NOT NULL DEFAULT '{}',    -- the repo's own settings (137)
    mcp_off_json  TEXT    NOT NULL DEFAULT '[]',    -- names of its MCP servers switched off (140)
    position      BIGINT  NOT NULL,                 -- the order the project lists its repos in
    created_at    BIGINT  NOT NULL,
    UNIQUE (project_id, path)
);
CREATE INDEX project_repos_project ON project_repos (project_id, position);

INSERT INTO project_repos (id, project_id, name, path, base_branch, position, created_at)
SELECT lower(hex(randomblob(16))), id, '', repo_path, base_branch, 0, created_at FROM projects;

CREATE TABLE ticket_repos (
    ticket_id        TEXT    NOT NULL REFERENCES tickets (id) ON DELETE CASCADE,
    repo_id          TEXT    NOT NULL REFERENCES project_repos (id) ON DELETE CASCADE,
    base_branch      TEXT,                             -- resolved base (d0051)
    branch_name      TEXT,
    worktree_path    TEXT,
    base_sha         TEXT,                             -- where the ticket left its base
    review_head_sha  TEXT,
    approved_sha     TEXT,                             -- the head the user last approved (tuq 116)
    merge_commit_sha TEXT,
    pr_url           TEXT,
    pr_number        BIGINT,
    pr_state         TEXT    CHECK (pr_state IN ('open', 'merged', 'closed')),
    landed           BOOLEAN NOT NULL DEFAULT FALSE,   -- its work reached its target
    PRIMARY KEY (ticket_id, repo_id)
);
CREATE INDEX ticket_repos_repo ON ticket_repos (repo_id);

INSERT INTO ticket_repos (ticket_id, repo_id, base_branch, branch_name, worktree_path, base_sha, review_head_sha,
                          approved_sha, merge_commit_sha, pr_url, pr_number, pr_state, landed)
SELECT t.id, r.id, t.base_branch, t.branch_name, t.worktree_path, t.base_sha, t.review_head_sha, t.approved_sha,
       t.merge_commit_sha, t.pr_url, t.pr_number,
       CASE WHEN t.pr_url IS NULL AND t.pr_number IS NULL THEN NULL
            WHEN t.outcome = 'merged' THEN 'merged'
            WHEN t.state = 'closed_not_merged' OR t.outcome = 'closed' THEN 'closed'
            ELSE 'open' END,
       COALESCE(t.outcome = 'merged', FALSE)
FROM tickets t JOIN project_repos r ON r.project_id = t.project_id;

ALTER TABLE tickets DROP COLUMN base_branch;
ALTER TABLE tickets DROP COLUMN branch_name;
ALTER TABLE tickets DROP COLUMN base_sha;
ALTER TABLE tickets DROP COLUMN review_head_sha;
ALTER TABLE tickets DROP COLUMN worktree_path;
ALTER TABLE tickets DROP COLUMN pr_url;
ALTER TABLE tickets DROP COLUMN pr_number;
ALTER TABLE tickets DROP COLUMN merge_commit_sha;
ALTER TABLE tickets DROP COLUMN approved_sha;

CREATE TABLE projects_new (
    id                 TEXT    NOT NULL PRIMARY KEY,
    key                TEXT    NOT NULL UNIQUE,        -- SHOP; never changes (d0029)
    name               TEXT    NOT NULL,
    next_ticket_number BIGINT  NOT NULL DEFAULT 1,     -- numbers are never reused (d0029)
    settings_json      TEXT    NOT NULL DEFAULT '{}',  -- project-wide settings (notes, env vars, resources, view)
    created_at         BIGINT  NOT NULL,
    flow_setup_since   BIGINT,
    paused_since       BIGINT,
    paused_by          TEXT    CHECK (paused_by IN ('own', 'all'))
);
INSERT INTO projects_new (id, key, name, next_ticket_number, settings_json, created_at, flow_setup_since,
                          paused_since, paused_by)
SELECT id, key, name, next_ticket_number, settings_json, created_at, flow_setup_since, paused_since, paused_by
FROM projects;
DROP TABLE projects;
ALTER TABLE projects_new RENAME TO projects;

COMMIT;
PRAGMA legacy_alter_table = OFF;
PRAGMA foreign_keys = ON;
