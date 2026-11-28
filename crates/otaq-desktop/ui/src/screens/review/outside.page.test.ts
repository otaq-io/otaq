// @vitest-environment happy-dom
// Review's "Not delivered: outside any repo" (tuq 141; several-repos piece 13, frame R-2): SHOP-40, in a project of
// two repos without a home, left `notes.md` in its starting folder; Review lists it under the heading with the way to
// keep it (send back with a comment). With nothing left outside, with a home, before Review or for a one-repo ticket
// `overview.view` leaves `outside` out, and nothing shows.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";

import type { ReviewOutside } from "../../generated/ReviewOutside";
import { Outside } from "./Outside";

const NOTES: ReviewOutside = {
  heading: "Not delivered: outside any repo",
  rows: [
    { path: "notes.md", lines: "+64" },
    { path: "logo.png", lines: null },
  ],
  more: null,
  note: "These sit in the ticket’s starting folder, which belongs to no repo, so Approve won’t deliver them. To keep one, send the ticket back with a comment saying which repo it goes in.",
};

let host: HTMLElement;
let root: Root;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
  host.remove();
});

function render(view: ReviewOutside | null | undefined) {
  act(() => {
    root.render(createElement(Outside, { view }));
  });
}

const rows = () =>
  [...host.querySelectorAll(".review-outside-file")].map((li) =>
    [...li.querySelectorAll("span")].map((s) => s.textContent).filter((t) => t !== ""),
  );

describe("Not delivered: outside any repo", () => {
  it("lists the files left in the starting folder under the heading, and how to keep one", () => {
    render(NOTES);
    expect(host.querySelector(".editor-section-name")?.textContent).toBe("NOT DELIVERED: OUTSIDE ANY REPO");
    expect(rows()).toEqual([["notes.md", "+64"], ["logo.png"]]);
    expect(host.querySelector(".review-outside-note")?.textContent).toContain(
      "send the ticket back with a comment",
    );
    expect(host.querySelector(".review-outside-more")).toBeNull();
    // Nothing to click: Send back stays the ticket's own button.
    expect(host.querySelector("button")).toBeNull();
  });

  it("counts the files past those listed", () => {
    render({ ...NOTES, more: "and 12 more files" });
    expect(host.querySelector(".review-outside-more")?.textContent).toBe("and 12 more files");
  });

  it("is gone when nothing is left outside, with a home, or for a one-repo ticket", () => {
    render(null);
    expect(host.innerHTML).toBe("");
    render(undefined);
    expect(host.innerHTML).toBe("");
  });
});
