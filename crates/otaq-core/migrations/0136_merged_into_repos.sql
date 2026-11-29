-- The squash commits of a ticket merged into another, in each repo (tuq 122, 133, 136). Never edit once committed.
--
-- `merged_into.commit_sha` held the one squash commit on the host's branch. Merging into another ticket now squashes
-- into the host's branch in each repo the ticket changed:
--
-- - `merged_into.commits_json`: the squash commit in each repo, a JSON object of `ticket_repos.repo_id` to commit
--   (`{"r1": "4fa97d6…"}`), written for every merge from now on, one repo or several.
-- - `merged_into.commit_sha` stays for a host with one repo and is `NULL` with several, so the table is rebuilt to let
--   it be (it was `NOT NULL`).
--
-- Every existing row's host has one repo row (a second repo could be added only lately): its commit becomes that
-- repo's entry. A host with several rows (none expected) keeps `NULL` there, which reads as a merge whose host commits
-- aren't known: closing the host leaves the ticket's branches as they are.
CREATE TABLE merged_into_new (
    ticket_id    TEXT   NOT NULL PRIMARY KEY REFERENCES tickets (id) ON DELETE CASCADE,
    into_id      TEXT   NOT NULL REFERENCES tickets (id) ON DELETE CASCADE,  -- the host
    commit_sha   TEXT,                                                       -- one repo: the squash commit
    commits_json TEXT,                                                       -- the squash commit in each repo
    merged_at    BIGINT NOT NULL
);

INSERT INTO merged_into_new (ticket_id, into_id, commit_sha, commits_json, merged_at)
SELECT m.ticket_id, m.into_id, m.commit_sha,
       CASE WHEN (SELECT COUNT(*) FROM ticket_repos tr WHERE tr.ticket_id = m.into_id) = 1
            THEN json_object((SELECT tr.repo_id FROM ticket_repos tr WHERE tr.ticket_id = m.into_id), m.commit_sha)
       END,
       m.merged_at
FROM merged_into m;

DROP TABLE merged_into;
ALTER TABLE merged_into_new RENAME TO merged_into;
CREATE INDEX merged_into_host ON merged_into (into_id);
