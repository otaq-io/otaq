// @vitest-environment happy-dom
// A several-repo project's Files view (tuq 122, frame D6-3): the tree opens on the project's repos, the home first
// with its badge, each with its base; an opened repo shows its own base's tree below it, its files named
// `<repo>/<path>` (what the page sends back to read one). A one-repo project's tree is today's.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { FilesTreeRow } from "../../generated/FilesTreeRow";
import type { FilesViewPage } from "../../generated/FilesViewPage";
import { FilesViewBody } from "./FilesView";

vi.mock("../../tauri", () => ({
  request: vi.fn(() => new Promise(() => undefined)),
  subscribeEvents: vi.fn(() => ({ ready: new Promise(() => undefined), stop: () => undefined })),
}));

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

const row = (path: string, extra: Partial<FilesTreeRow> = {}): FilesTreeRow => ({
  name: path.split("/").pop() ?? path,
  path,
  kind: "file",
  depth: 0,
  mark: null,
  quiet: true,
  opens: true,
  tags: [],
  child: null,
  chips: [],
  changed_below: null,
  branch: null,
  struck: false,
  repo: null,
  ...extra,
});

const repoRow = (name: string, base: string, home: string | null = null) =>
  row(name, { kind: "folder", quiet: false, repo: { home, base } });

const PAGE: FilesViewPage = {
  project: "SHOP",
  base_branch: "main",
  source: { title: "main · every ticket’s changes", subtitle: "the base branch · 1 ticket, 3 files" },
  search: { placeholder: "Search files by name", keys: "⌥⌘P" },
  filters: [],
  filter: "all",
  loading: null,
  rows: [],
  empty: null,
  pick: "Pick a file in the tree to read it, or search for one by name.",
  checking: "on main · checking which tickets change it…",
  menu: [],
  working: false,
};

let root: Root;
let pressed: FilesTreeRow[];

beforeEach(() => {
  document.body.innerHTML = "";
  pressed = [];
  root = createRoot(document.body.appendChild(document.createElement("div")));
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
});

function render(rows: FilesTreeRow[], open: string[] = []) {
  act(() => {
    root.render(
      createElement(FilesViewBody, {
        project: "SHOP",
        page: PAGE,
        rows,
        open: new Set(open),
        file: null,
        found: null,
        query: "",
        onQuery: () => undefined,
        selectedMatch: -1,
        onOpenMatch: () => undefined,
        onRow: (r: FilesTreeRow) => {
          pressed.push(r);
        },
        onFilter: () => undefined,
      }),
    );
  });
}

const shown = () =>
  [...document.querySelectorAll(".files-list .files-row")].map((el) => ({
    text: el.textContent.trim(),
    base: el.querySelector(".files-repo-base")?.textContent ?? null,
  }));

describe("a several-repo project's Files view", () => {
  it("opens on the repos, the home first, each with its base", () => {
    render([repoRow("shop", "main", "home"), repoRow("backend", "main"), repoRow("frontend", "develop")]);
    expect(shown()).toEqual([
      { text: "shophomemain", base: "main" },
      { text: "backendmain", base: "main" },
      { text: "frontenddevelop", base: "develop" },
    ]);
  });

  it("shows an opened repo's own tree below it, and a file of it by its repo's path", () => {
    render(
      [
        repoRow("backend", "main"),
        row("backend/src", { kind: "folder", depth: 1, quiet: false }),
        row("backend/src/users.ts", { depth: 2 }),
        repoRow("frontend", "develop"),
      ],
      ["backend", "backend/src"],
    );
    expect(shown().map((r) => r.text)).toEqual(["backendmain", "src", "users.ts", "frontenddevelop"]);
    const file = [...document.querySelectorAll<HTMLElement>(".files-row")].find((el) =>
      el.textContent.includes("users.ts"),
    );
    act(() => {
      file?.click();
    });
    expect(pressed.map((r) => r.path)).toEqual(["backend/src/users.ts"]);
  });
});

describe("a one-repo project's Files view", () => {
  it("is today's: its folders at the top, no repo base", () => {
    render([row("src", { kind: "folder", quiet: false }), row("README.md")]);
    expect(shown()).toEqual([
      { text: "src", base: null },
      { text: "README.md", base: null },
    ]);
  });
});
