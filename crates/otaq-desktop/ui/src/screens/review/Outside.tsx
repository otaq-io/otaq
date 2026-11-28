// Review's "Not delivered: outside any repo" (tuq 141; several-repos piece 13, frame R-2): the files a several-repo
// ticket without a home left in its starting folder, outside every repo, under its Repos. Nothing to click here: the
// way to keep one is the ticket's own Send back, with a comment naming the repo. The words are Rust's
// (`overview.view`'s `outside`, `otaq-view`'s `review_page.rs`); hidden when empty, before Review, with a home and for
// a one-repo ticket.
import type { ReviewOutside } from "../../generated/ReviewOutside";
import { Icon } from "../../theme/Icon";

export function Outside({ view }: { view: ReviewOutside | null | undefined }) {
  if (!view) return null;
  return (
    <section className="review-outside" aria-label={view.heading}>
      <div className="review-outside-head">
        <span className="editor-section-name">{view.heading.toUpperCase()}</span>
        <Icon name="triangle-alert" size={13} />
      </div>
      <ul className="review-outside-rows">
        {view.rows.map((row) => (
          <li key={row.path} className="review-outside-file">
            <Icon name="file-text" size={13} />
            <span className="review-outside-path">{row.path}</span>
            <span className="in-review-spacer" />
            {row.lines !== null && <span className="review-outside-lines">{row.lines}</span>}
          </li>
        ))}
        {view.more !== null && <li className="review-outside-more">{view.more}</li>}
      </ul>
      <p className="review-outside-note">{view.note}</p>
    </section>
  );
}
