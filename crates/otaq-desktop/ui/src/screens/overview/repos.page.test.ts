// @vitest-environment happy-dom
// A several-repo ticket's REPOS on Overview (tuq 122, 123; frames D1-A, D3-A): SHOP-40 changed backend and frontend of
// shop's three repos, so two rows show (admin, only read, isn't listed), each the repo and one plain status; in
// Review the status says where it merges. A ticket that changed nothing yet, or a one-repo ticket, has no section
// (`overview.view` leaves `repos` out), so Overview reads as today.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";

import type { TicketReposSection } from "../../generated/TicketReposSection";
import { Repos } from "./Repos";

const WORKING: TicketReposSection = {
  heading: "Repos · changed so far",
  hint: "a repo it only read isn’t listed",
  rows: [
    { repo: "r1", name: "backend", home: null, files: "5 files", status: "+158 −3" },
    { repo: "r2", name: "frontend", home: null, files: "3 files", status: "+70 −4" },
  ],
};

const REVIEW: TicketReposSection = {
  heading: "Repos",
  hint: null,
  rows: [
    { repo: "r1", name: "backend", home: null, files: "5 files", status: "into main" },
    { repo: "r2", name: "frontend", home: null, files: "3 files", status: "into develop" },
    { repo: "r0", name: "shop", home: "home", files: "1 file", status: "into main" },
  ],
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

function render(view: TicketReposSection | null | undefined) {
  act(() => {
    root.render(createElement(Repos, { view }));
  });
}

const rows = () =>
  [...host.querySelectorAll(".overview-repo")].map((li) =>
    [...li.querySelectorAll("span")].map((s) => s.textContent).filter((t) => t !== ""),
  );

describe("the Repos section", () => {
  it("lists only the repos the ticket changed, with what each changed, while it works", () => {
    render(WORKING);
    expect(host.querySelector(".editor-section-name")?.textContent).toBe("REPOS · CHANGED SO FAR");
    expect(host.textContent).toContain("a repo it only read isn’t listed");
    expect(rows()).toEqual([
      ["backend", "5 files", "+158 −3"],
      ["frontend", "3 files", "+70 −4"],
    ]);
    expect(host.textContent).not.toContain("admin");
    // No per-repo step track and no verdict on a row (DESIGN-AGENT-FOLLOWUP-1).
    expect(host.textContent).not.toMatch(/Checked|Tested|Landed|passed/);
  });

  it("says where each repo merges in Review, the home with its badge", () => {
    render(REVIEW);
    expect(host.querySelector(".editor-section-name")?.textContent).toBe("REPOS");
    expect(rows()).toEqual([
      ["backend", "5 files", "into main"],
      ["frontend", "3 files", "into develop"],
      ["shop", "home", "1 file", "into main"],
    ]);
  });

  it("shows nothing for a ticket that changed no repo, or a one-repo ticket", () => {
    render(null);
    expect(host.innerHTML).toBe("");
    render(undefined);
    expect(host.innerHTML).toBe("");
  });
});
