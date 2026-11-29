-- What a check round judged, in each repo of its ticket (tuq 129: one checker judges every repo; tuq 116). Never edit
-- once committed.
--
-- A round recorded one commit, `validations.head_sha`: the worktree's head when it opened. A ticket with several repos
-- has a head in each, and the round's Pass, its "changed under the check" test and the review head it leaves behind
-- read every one of them.
--
-- - `validations.heads_json`: the round's head in each repo, a JSON object of `ticket_repos.repo_id` to commit
--   (`{"r1": "4fa97d6…"}`), written for every round from now on, one repo or several.
-- - `validations.head_sha` stays for a ticket with one repo (the same commit as its only entry) and is `NULL` with
--   several, where no one commit stands for the round.
--
-- Every existing round with a head belongs to a ticket with one repo row (a second repo could be added only lately):
-- its head becomes that repo's entry. A round of a ticket with several rows (none expected) keeps `NULL`, which reads
-- as a round opened with no head.
ALTER TABLE validations ADD COLUMN heads_json TEXT;

UPDATE validations
SET heads_json = json_object(
        (SELECT tr.repo_id FROM ticket_repos tr WHERE tr.ticket_id = validations.ticket_id),
        head_sha)
WHERE head_sha IS NOT NULL
  AND (SELECT COUNT(*) FROM ticket_repos tr WHERE tr.ticket_id = validations.ticket_id) = 1;
