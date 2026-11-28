-- A repo removed from its project is kept as a row, marked removed (tuq 133; several-repos piece 2). Removing it used to
-- delete the row, which cascaded every ticket's row in it: a running ticket lost the repo it started with (and its
-- worktree went unseen by cleanup), and a Done ticket lost its merge commit, PR and landed state there. Now Remove
-- sets `removed_at` and deletes nothing; the project's repos are those without it, a ticket's rows stay as they were,
-- and adding the same folder again clears it. Never edit once committed.
--
-- No repo was removed before: every row stays the project's.

ALTER TABLE project_repos ADD COLUMN removed_at BIGINT;
