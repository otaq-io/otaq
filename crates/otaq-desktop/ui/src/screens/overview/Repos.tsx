// A several-repo ticket's REPOS on Overview, in Review too (tuq 122, 123; frames D1-A, D3-A): a row per repo it
// changed, the repo and one plain status (`backend · 5 files · +158 −3`, `backend · 5 files · into main`). The words
// are Rust's (`overview.view`'s `repos`, `otaq-view`'s `ticket_repos.rs`); a one-repo ticket, or one that changed no
// repo yet, has none. Later pieces add a row's line under it and its buttons beside the status.
import type { TicketReposSection } from "../../generated/TicketReposSection";

export function Repos({ view }: { view: TicketReposSection | null | undefined }) {
  if (!view) return null;
  return (
    <section className="overview-repos" aria-label={view.heading}>
      <div className="overview-repos-head">
        <span className="editor-section-name">{view.heading.toUpperCase()}</span>
        {view.hint !== null && <span className="in-review-muted">{view.hint}</span>}
      </div>
      <ul className="overview-repos-rows">
        {view.rows.map((row) => (
          <li key={row.repo} className="overview-repo" data-repo={row.repo}>
            <span className="overview-repo-name">{row.name}</span>
            {row.home !== null && <span className="meta-chip">{row.home}</span>}
            <span className="overview-repo-files">{row.files}</span>
            <span className="in-review-spacer" />
            <span className="overview-repo-status">{row.status}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}
