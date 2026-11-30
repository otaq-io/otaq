// @vitest-environment happy-dom
// The editor's base per repo (d0051, tuq 137): a ticket of two repos on different bases (backend main, frontend
// develop) shows each repo's base; frontend's dropdown lists frontend's branches, and a pick moves frontend's base
// alone in the form. A one-repo ticket keeps its one dropdown and the project's branches.
import { act, createElement, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { EditorForm } from "../../generated/EditorForm";
import type { MenuItem } from "../../generated/MenuItem";
import { request } from "../../tauri";
import { FORM, VIEW } from "./editor_fixtures";
import { BaseSelect } from "./Fields";

vi.mock("../../tauri", async (original) => ({
  ...(await original<typeof import("../../tauri")>()),
  request: vi.fn(),
}));

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

const item = (id: string): MenuItem => ({
  id,
  label: id,
  icon: "git-branch",
  shortcut: null,
  danger: false,
  disabled: false,
  hint: null,
  separated: false,
  checked: false,
  header: false,
});

const TWO: EditorForm = {
  ...FORM,
  base_branch: null,
  repo_bases: [
    { repo: "r1", name: "backend", base_branch: "main" },
    { repo: "r2", name: "frontend", base_branch: "develop" },
  ],
};

let root: Root;
let host: HTMLElement;
// Every form the field handed back, the latest last.
const changes: EditorForm[] = [];
const ask = vi.mocked(request);

function Harness({ start }: { start: EditorForm }) {
  const [form, setForm] = useState(start);
  return createElement(BaseSelect, {
    view: VIEW,
    form,
    onChange: (f: EditorForm) => {
      changes.push(f);
      setForm(f);
    },
  });
}

beforeEach(() => {
  ask.mockReset();
  ask.mockImplementation(() => Promise.resolve([item("develop"), item("release/2.3")]));
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
  document.body.replaceChildren();
});

async function draw(start: EditorForm) {
  act(() => {
    root.render(createElement(Harness, { start }));
  });
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

describe("The editor's base with several repos", () => {
  it("shows each repo's base, by name", async () => {
    await draw(TWO);
    const shown = [...host.querySelectorAll(".editor-repo-base")].map((r) => r.textContent);
    expect(shown).toEqual(["backendmain", "frontenddevelop"]);
    expect(ask).toHaveBeenCalledWith("editor.branches", { project: "SHOP", repo: "r1" });
    expect(ask).toHaveBeenCalledWith("editor.branches", { project: "SHOP", repo: "r2" });
  });

  it("moves frontend's base alone", async () => {
    await draw(TWO);
    act(() => {
      host
        .querySelector<HTMLButtonElement>('button[aria-label="Start from and merge into · frontend"]')
        ?.click();
    });
    const release = [...document.querySelectorAll<HTMLButtonElement>(".menu-item")].find(
      (b) => b.textContent === "release/2.3",
    );
    act(() => {
      release?.click();
    });
    const latest = changes.at(-1);
    expect(latest?.base_branch).toBeNull();
    expect(latest?.repo_bases).toEqual([
      { repo: "r1", name: "backend", base_branch: "main" },
      { repo: "r2", name: "frontend", base_branch: "release/2.3" },
    ]);
  });

  it("keeps one dropdown for one repo", async () => {
    await draw(FORM);
    expect(host.querySelectorAll(".editor-repo-base")).toHaveLength(0);
    expect(ask).toHaveBeenCalledWith("editor.branches", { project: "SHOP" });
  });
});
