// @vitest-environment happy-dom
// Follow up on a closed repo (tuq 136, frames E3-A1, E3-A2): a partly merged ticket's row for the repo that didn't land
// has Follow up on frontend, which sends that row's repo; once followed up, the row names the new ticket and the
// button is gone. The words are Rust's (`ticket_repos.rs`); the row has it only on a partly merged ticket.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";

import type { TicketReposSection } from "../../generated/TicketReposSection";
import { Repos } from "./Repos";

const PARTLY: TicketReposSection = {
  heading: "Pull requests · frontend didn’t land",
  hint: null,
  rows: [
    { repo: "r1", name: "backend", home: null, files: "5 files", status: "PR #12 merged" },
    {
      repo: "r2",
      name: "frontend",
      home: null,
      files: "3 files",
      status: "PR #31 closed unmerged",
      follow_up: "Follow up on frontend",
    },
  ],
};

const FOLLOWED: TicketReposSection = {
  ...PARTLY,
  rows: [
    { repo: "r1", name: "backend", home: null, files: "5 files", status: "PR #12 merged" },
    {
      repo: "r2",
      name: "frontend",
      home: null,
      files: "3 files",
      status: "PR #31 closed unmerged · followed up in SHOP-47",
    },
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

const rows = () =>
  [...host.querySelectorAll(".overview-repo")].map((li) => [
    li.getAttribute("data-repo"),
    li.querySelector(".overview-repo-status")?.textContent,
    [...li.querySelectorAll("button")].map((b) => b.textContent),
  ]);

describe("Follow up on a partly merged ticket's closed repo", () => {
  it("shows on the repo that didn't land and sends that repo", () => {
    const followed: string[] = [];
    act(() => {
      root.render(createElement(Repos, { view: PARTLY, onFollowUp: (repo: string) => followed.push(repo) }));
    });
    expect(rows()).toEqual([
      ["r1", "PR #12 merged", []],
      ["r2", "PR #31 closed unmerged", ["Follow up on frontend"]],
    ]);
    act(() => {
      (host.querySelector('.overview-repo[data-repo="r2"] button') as HTMLButtonElement).click();
    });
    expect(followed).toEqual(["r2"]);
  });

  it("names the follow-up once filed, with no button", () => {
    act(() => {
      root.render(createElement(Repos, { view: FOLLOWED, onFollowUp: () => undefined }));
    });
    expect(rows()).toEqual([
      ["r1", "PR #12 merged", []],
      ["r2", "PR #31 closed unmerged · followed up in SHOP-47", []],
    ]);
  });
});
