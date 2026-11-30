// @vitest-environment happy-dom
// A several-repo ticket delivered by PRs (tuq 136, 134; frames PR-1, PR-2, E3-A): the Repos section is PULL REQUESTS,
// each open PR's row has Mark closed and Mark merged (that PR only), the header Mark all merged, and the home without a
// remote reads `merged locally: no remote` with no marks. Once the ticket ended partly merged the heading names the
// repo that didn't land and no marks are left. The words are Rust's (`ticket_repos.rs`).
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const { opened } = vi.hoisted(() => ({ opened: [] as string[] }));
vi.mock("../../markdown/link/url", () => ({
  openInBrowser: (url: string) => opened.push(url),
}));

import type { TicketReposSection } from "../../generated/TicketReposSection";
import { Repos } from "./Repos";

const OPEN: TicketReposSection = {
  heading: "Pull requests",
  hint: null,
  rows: [
    { repo: "r0", name: "shop", home: "home", files: "1 file", status: "merged locally: no remote" },
    {
      repo: "r1",
      name: "backend",
      home: null,
      files: "5 files",
      status: "PR #12 open",
      mark_merged: "Mark merged",
      mark_closed: "Mark closed",
    },
    {
      repo: "r2",
      name: "frontend",
      home: null,
      files: "3 files",
      status: "PR #31 open",
      mark_merged: "Mark merged",
      mark_closed: "Mark closed",
    },
  ],
  mark_all: "Mark all merged",
  note:
    "Otaq never watches pull requests. Mark each one when it merges or closes; the ticket ends when every PR is " +
    "marked. shop has no remote, so it merged locally on Approve.",
};

const PARTLY: TicketReposSection = {
  heading: "Pull requests · frontend didn’t land",
  hint: null,
  rows: [
    { repo: "r0", name: "shop", home: "home", files: "1 file", status: "merged locally: no remote" },
    { repo: "r1", name: "backend", home: null, files: "5 files", status: "PR #12 merged" },
    { repo: "r2", name: "frontend", home: null, files: "3 files", status: "PR #31 closed unmerged" },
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

describe("the PR rows of a ticket delivered by PRs", () => {
  it("marks one repo's PR at a time, or all from the header", () => {
    const marked: [string, boolean][] = [];
    let all = 0;
    act(() => {
      root.render(
        createElement(Repos, {
          view: OPEN,
          onMarkPr: (repo: string, merged: boolean) => marked.push([repo, merged]),
          onMarkAll: () => (all += 1),
        }),
      );
    });
    expect(host.querySelector(".editor-section-name")?.textContent).toBe("PULL REQUESTS");
    expect(rows()).toEqual([
      ["r0", "merged locally: no remote", []],
      ["r1", "PR #12 open", ["Mark closed", "Mark merged"]],
      ["r2", "PR #31 open", ["Mark closed", "Mark merged"]],
    ]);
    const button = (repo: string, label: string) =>
      [...host.querySelectorAll(`.overview-repo[data-repo="${repo}"] button`)].find(
        (b) => b.textContent === label,
      ) as HTMLButtonElement;
    act(() => {
      button("r1", "Mark merged").click();
      button("r2", "Mark closed").click();
    });
    expect(marked).toEqual([
      ["r1", true],
      ["r2", false],
    ]);
    const header = host.querySelector(".overview-repos-head button") as HTMLButtonElement;
    expect(header.textContent).toBe("Mark all merged");
    act(() => {
      header.click();
    });
    expect(all).toBe(1);
    expect(host.textContent).toContain("shop has no remote, so it merged locally on Approve.");
    // No order and no count of merged PRs (tuq 136).
    expect(host.textContent).not.toMatch(/\d of \d/);
  });

  it("names the repo that didn't land once the ticket is partly merged, with no marks left", () => {
    act(() => {
      root.render(
        createElement(Repos, { view: PARTLY, onMarkPr: () => undefined, onMarkAll: () => undefined }),
      );
    });
    expect(host.querySelector(".editor-section-name")?.textContent).toBe(
      "PULL REQUESTS · FRONTEND DIDN’T LAND",
    );
    expect(rows()).toEqual([
      ["r0", "merged locally: no remote", []],
      ["r1", "PR #12 merged", []],
      ["r2", "PR #31 closed unmerged", []],
    ]);
    expect(host.querySelector("button")).toBeNull();
    expect(host.querySelector(".overview-repos-note")).toBeNull();
  });

  it("opens every open PR at once from the header (PR-1, PR-2)", () => {
    opened.length = 0;
    const view: TicketReposSection = {
      ...OPEN,
      open_all: {
        label: "Open all on GitHub ↗",
        urls: ["https://github.com/shop/backend/pull/12", "https://github.com/shop/frontend/pull/31"],
      },
    };
    act(() => {
      root.render(createElement(Repos, { view, onMarkPr: () => undefined, onMarkAll: () => undefined }));
    });
    const header = [...host.querySelectorAll(".overview-repos-head button")].map((b) => b.textContent);
    expect(header).toEqual(["Open all on GitHub ↗", "Mark all merged"]);
    act(() => {
      (host.querySelector(".overview-repos-head button") as HTMLButtonElement).click();
    });
    expect(opened).toEqual([
      "https://github.com/shop/backend/pull/12",
      "https://github.com/shop/frontend/pull/31",
    ]);
  });
});
