// A several-repo ticket's REPOS on Overview, in Review too (tuq 122, 123; frames D1-A, D3-A): a row per repo it
// changed, the repo and one plain status (`backend · 5 files · +158 −3`, `backend · 5 files · into main`). The words
// are Rust's (`overview.view`'s `repos`, `otaq-view`'s `ticket_repos.rs`); a one-repo ticket, or one that changed no
// repo yet, has none. Approve & merge reads `preparing…` on every repo, then `merged into main` on all at once (tuq
// 136, E4-A); after the rare partial landing a repo left reads `not landed` with Retry after its status (E4-A5), the
// sheet's own Retry (`onRetry`), which lands what is left.
//
// Delivered by PRs (tuq 136, frames PR-1, PR-2, E3-A) the section is PULL REQUESTS: each row's PR and how it stands
// (`PR #12 open`, `PR #31 closed unmerged`, a home without a remote `merged locally: no remote`), Mark closed and Mark
// merged on each open PR (`onMarkPr`, that PR only), Open all on GitHub (every open PR in the browser) and Mark all
// merged in the header (`onMarkAll`), and the note under
// the rows. Once the ticket ended partly merged, the heading names the repos that didn't land, and each of them has
// Follow up on frontend (`onFollowUp`, E3-A1): it files a ticket that starts from that repo's PR branch; once filed,
// the row names it instead.
import { Button } from "../../components";
import { openInBrowser } from "../../markdown/link/url";
import type { TicketReposSection } from "../../generated/TicketReposSection";

export function Repos({
  view,
  onRetry,
  onMarkPr,
  onMarkAll,
  onFollowUp,
}: {
  view: TicketReposSection | null | undefined;
  onRetry?: () => void;
  onMarkPr?: (repo: string, merged: boolean) => void;
  onMarkAll?: () => void;
  onFollowUp?: (repo: string) => void;
}) {
  if (!view) return null;
  return (
    <section className="overview-repos" aria-label={view.heading}>
      <div className="overview-repos-head">
        <span className="editor-section-name">{view.heading.toUpperCase()}</span>
        {view.hint !== null && <span className="in-review-muted">{view.hint}</span>}
        {(view.open_all !== undefined || (view.mark_all !== undefined && onMarkAll !== undefined)) && (
          <span className="in-review-spacer" />
        )}
        {view.open_all !== undefined && (
          <Button
            variant="secondary"
            compact
            label={view.open_all.label}
            onClick={() => {
              for (const url of view.open_all?.urls ?? []) openInBrowser(url);
            }}
          />
        )}
        {view.mark_all !== undefined && onMarkAll !== undefined && (
          <Button variant="secondary" compact label={view.mark_all} onClick={onMarkAll} />
        )}
      </div>
      <ul className="overview-repos-rows">
        {view.rows.map((row) => (
          <li key={row.repo} className="overview-repo" data-repo={row.repo}>
            <span className="overview-repo-name">{row.name}</span>
            {row.home !== null && <span className="meta-chip">{row.home}</span>}
            <span className="overview-repo-files">{row.files}</span>
            <span className="in-review-spacer" />
            <span className="overview-repo-status">{row.status}</span>
            {row.retry !== undefined && onRetry !== undefined && (
              <Button variant="secondary" compact label={row.retry} onClick={onRetry} />
            )}
            {row.mark_closed !== undefined && onMarkPr !== undefined && (
              <Button
                variant="secondary"
                compact
                label={row.mark_closed}
                onClick={() => {
                  onMarkPr(row.repo, false);
                }}
              />
            )}
            {row.mark_merged !== undefined && onMarkPr !== undefined && (
              <Button
                compact
                icon="git-merge"
                label={row.mark_merged}
                onClick={() => {
                  onMarkPr(row.repo, true);
                }}
              />
            )}
            {row.follow_up !== undefined && onFollowUp !== undefined && (
              <Button
                variant="secondary"
                compact
                label={row.follow_up}
                onClick={() => {
                  onFollowUp(row.repo);
                }}
              />
            )}
          </li>
        ))}
      </ul>
      {view.note !== undefined && <p className="in-review-muted overview-repos-note">{view.note}</p>}
    </section>
  );
}
