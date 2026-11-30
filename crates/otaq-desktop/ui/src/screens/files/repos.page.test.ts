// @vitest-environment happy-dom
// A several-repo ticket's Changes tab (tuq 122, 123; frames CH-1, D6-3): the tree opens on the project's repos, each
// with its base (the home with its badge), and All changes groups the files By repo, only the repos the ticket
// changed; All files puts them in one list. A ticket that changed nothing shows today's empty list with no grouping,
// and a one-repo ticket's tab is today's: no repos at the top, no By repo.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { FilesChangeRow } from "../../generated/FilesChangeRow";
import type { FilesChangesView } from "../../generated/FilesChangesView";
import type { FilesTabView } from "../../generated/FilesTabView";
import type { FilesTreeRow } from "../../generated/FilesTreeRow";
import { FilesTabBody } from "./FilesTab";
import { type FilesState, NOTHING_OPEN } from "./logic";

vi.mock("../../tauri", () => ({
  request: vi.fn(() => new Promise(() => undefined)),
  subscribeEvents: vi.fn(() => ({ ready: new Promise(() => undefined), stop: () => undefined })),
}));

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

const node = (name: string, base: string, home: string | null = null): FilesTreeRow => ({
  name,
  path: name,
  kind: "folder",
  depth: 0,
  mark: null,
  quiet: false,
  opens: true,
  tags: [],
  child: null,
  chips: [],
  changed_below: null,
  branch: null,
  struck: false,
  repo: { home, base },
});

const change = (path: string): FilesChangeRow => ({
  id: path,
  path,
  label: path,
  child: null,
  mark: { letter: "M", status: "modified", counts: "+1 −1", uncommitted: null },
  note: null,
  collapsed: "Collapsed.",
  binary_label: null,
  rename_label: null,
  rows: 5,
  can_open: true,
  commentable: false,
  tags: [],
  pieces: [],
});

const view = (rows: FilesTreeRow[], changed: number): FilesTabView => ({
  key: "SHOP-40",
  source: {
    kind: "worktree",
    title: "SHOP-40’s worktree",
    subtitle: "otaq/SHOP-40 · from main",
    legend: [],
    stages: [],
  },
  search: { placeholder: "Search files by name", keys: "⌥⌘P" },
  filters: ["All files", `Changed · ${String(changed)}`],
  changed,
  opens_on: "all",
  rows,
  pick: "Pick a file.",
});

const FILES = ["backend/src/routes/users.ts", "backend/src/avatars.ts", "frontend/src/Header.tsx"];

const GROUPED: FilesChangesView = {
  key: "SHOP-40",
  revision: "r1",
  title: "All changes",
  summary: "3 files · +228 −7 in 2 repos",
  note: null,
  modes: ["Unified", "Split"],
  side_by_side: false,
  pieces: null,
  repos: {
    by_repo: "By repo",
    all_files: "All files",
    groups: [
      { name: "backend", label: "backend · 2", files: FILES.slice(0, 2) },
      { name: "frontend", label: "frontend · 1", files: FILES.slice(2) },
    ],
  },
  side_by_side_from: 900,
  files: FILES.map(change),
  tree: [],
  empty: null,
  open_file: "Open file",
  load_diff: "Load diff",
};

const NOTHING: FilesChangesView = {
  ...GROUPED,
  summary: "0 files against main",
  repos: null,
  files: [],
  empty: { title: "No changes", text: "SHOP-40 has no changes against main yet." },
};

let root: Root;

beforeEach(() => {
  document.body.innerHTML = "";
  root = createRoot(document.body.appendChild(document.createElement("div")));
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
});

function render(tab: FilesTabView, changes: FilesChangesView, state: FilesState = NOTHING_OPEN) {
  act(() => {
    root.render(
      createElement(FilesTabBody, {
        ticket: "SHOP-40",
        view: tab,
        comments: undefined,
        changes,
        state,
        onState: () => undefined,
        reload: () => undefined,
      }),
    );
  });
}

const THREE = [node("shop", "main", "home"), node("backend", "main"), node("frontend", "develop")];

const treeRows = () =>
  [...document.querySelectorAll(".files-list .files-row")].map((el) => el.textContent.trim());
const headings = () => [...document.querySelectorAll(".files-piece-head")].map((el) => el.textContent);
const sections = () =>
  [...document.querySelectorAll("section.files-change")].map((el) => el.getAttribute("aria-label"));

function press(label: string, within = "body") {
  const button = [...document.querySelectorAll<HTMLElement>(`${within} button`)].find(
    (b) => b.textContent === label,
  );
  if (!button) throw new Error(label);
  act(() => {
    button.click();
  });
}

describe("a several-repo ticket's Changes tab", () => {
  it("opens the tree on the repos, home first, each with its base", () => {
    render(view(THREE, 3), GROUPED, { ...NOTHING_OPEN, filter: "all" });
    expect(treeRows()).toEqual(["shophomemain", "backendmain", "frontenddevelop"]);
  });

  it("groups All changes by the repos it changed, and All files lists them together", () => {
    render(view(THREE, 3), GROUPED, { ...NOTHING_OPEN, filter: "changed" });
    expect(headings()).toEqual(["backend · 2", "frontend · 1"]);
    expect(sections()).toEqual(FILES);
    expect(document.body.textContent).toContain("3 files · +228 −7 in 2 repos");
    // The grouping's All files, beside By repo (not the tree's filter of the same name).
    press("All files", ".files-pieces");
    expect(headings()).toEqual([]);
    expect(sections()).toEqual(FILES);
  });

  it("shows today's empty list, ungrouped, before any repo changed", () => {
    render(view(THREE, 0), NOTHING, { ...NOTHING_OPEN, filter: "changed" });
    expect(headings()).toEqual([]);
    expect(document.body.textContent).toContain("SHOP-40 has no changes against main yet.");
    expect(document.body.textContent).not.toContain("By repo");
  });
});

describe("a one-repo ticket's Changes tab", () => {
  it("is today's: no repos at the top, no By repo", () => {
    const plain: FilesTreeRow = { ...node("src", "main"), repo: null };
    const one: FilesChangesView = {
      ...GROUPED,
      summary: "2 files · +2 −2 against main",
      repos: undefined,
      files: ["src/a.ts", "src/b.ts"].map(change),
    };
    render(view([plain], 2), one, { ...NOTHING_OPEN, filter: "changed" });
    expect(document.body.textContent).not.toContain("By repo");
    expect(headings()).toEqual([]);
    expect(sections()).toEqual(["src/a.ts", "src/b.ts"]);
    expect(document.querySelector(".files-repo-base")).toBeNull();
  });
});
