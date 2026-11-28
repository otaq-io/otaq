-- Follow up on a closed repo (tuq 136; several-repos piece 12). Never edit once committed.
--
-- A ticket whose PRs ended mixed ("Done · partly merged") offers Follow up on each repo whose PR was marked closed:
-- it files a new ticket whose row in that repo starts from the closed PR's branch.
--
-- - `ticket_repos.start_from`: the branch the ticket's branch in this repo is made from at its start, in place of its
--   base branch; it still merges into `base_branch`, and `base_sha` is where that branch left the base. `NULL`: the
--   base, as every ticket so far.
-- - `ticket_repos.followed_up_by`: on the partly merged ticket's row in the repo that didn't land, the ticket its
--   Follow up filed, so the repo is followed up once. Deleting that ticket clears it.
--
-- Every existing row keeps `NULL` in both: nothing changes for it.
ALTER TABLE ticket_repos ADD COLUMN start_from TEXT;
ALTER TABLE ticket_repos ADD COLUMN followed_up_by TEXT REFERENCES tickets (id) ON DELETE SET NULL;
