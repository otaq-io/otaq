// @vitest-environment happy-dom
// Each repo's own base branch (d0051, tuq 137): with two repos on different bases (backend main, frontend develop),
// each repo's page has its Base branch row; its dropdown lists that repo's branches and a pick saves that repo's base
// alone (the edit carries the repo). A one-repo project's row asks for its one repo, as always.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import { RegistriesContext, registerScreens } from "../../app/registry";
import type { MenuItem } from "../../generated/MenuItem";
import type { ProjectSettingsView } from "../../generated/ProjectSettingsView";
import type { SettingsSection } from "../../generated/SettingsSection";
import { request } from "../../tauri";
import { projectSettings } from ".";
import { ProjectSettings } from "./ProjectSettings";

vi.mock("../../tauri", async (original) => ({
  ...(await original<typeof import("../../tauri")>()),
  request: vi.fn(),
}));

// The view loads at once, with no event stream.
vi.mock("../../service", async (original) => ({
  ...(await original<typeof import("../../service")>()),
  watchView: (load: () => Promise<unknown>, _on: unknown, onChange: (state: { view?: unknown }) => void) => {
    void load().then((view) => {
      onChange({ view });
    });
    return () => undefined;
  },
}));

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

const search = { placeholder: "Search branches", empty: "No branch" };

const repoPage = (id: string, name: string, base: string): SettingsSection<string> => ({
  id: `repo:${id}`,
  title: name,
  intro: null,
  rows: [
    {
      field: "base_branch",
      label: "Base branch",
      description: `Agents start here in ${name}; its work merges here.`,
      control: { kind: "branch", value: base, repo: id, search },
      dimmed: false,
      reset: null,
      button: null,
      set_by: null,
    },
  ],
  note: null,
});

function view(): ProjectSettingsView {
  return {
    key: "SHOP",
    name: "shop",
    path: "~/code/shop",
    nav: [
      { id: "repo:r1", label: "backend" },
      { id: "repo:r2", label: "frontend" },
    ],
    app_settings: "App-wide settings (agents, notifications, appearance) are under the gear on the rail.",
    page: {
      page: "project",
      key: "SHOP",
      title: "shop",
      intro: "",
      sections: [
        repoPage("r1", "backend", "main"),
        repoPage("r2", "frontend", "develop"),
      ] as SettingsSection<never>[],
    },
  };
}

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

const app = registerScreens({ projectSettings });
let root: Root;
let host: HTMLElement;
const ask = vi.mocked(request);

beforeEach(() => {
  ask.mockReset();
  ask.mockImplementation((method: string) =>
    Promise.resolve(method === "settings.branches" ? [item("develop"), item("release/2.3")] : view()),
  );
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
  document.body.replaceChildren();
});

async function settle() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

async function draw() {
  act(() => {
    root.render(
      createElement(RegistriesContext, { value: app }, createElement(ProjectSettings, { project: "SHOP" })),
    );
  });
  await settle();
}

const card = (section: string) =>
  host.querySelector<HTMLElement>(`.project-settings-card[data-section="${section}"]`);

describe("A repo's Base branch row", () => {
  it("shows each repo's own base", async () => {
    await draw();
    expect(card("repo:r1")?.querySelector(".settings-branch")?.textContent).toBe("main");
    expect(card("repo:r2")?.querySelector(".settings-branch")?.textContent).toBe("develop");
  });

  it("lists that repo's branches and saves that repo's base alone", async () => {
    await draw();
    act(() => {
      card("repo:r2")?.querySelector<HTMLButtonElement>(".settings-branch")?.click();
    });
    await settle();
    expect(ask).toHaveBeenCalledWith("settings.branches", { project: "SHOP", repo: "r2" });
    const release = [...document.querySelectorAll<HTMLButtonElement>(".menu-item")].find(
      (b) => b.textContent === "release/2.3",
    );
    act(() => {
      release?.click();
    });
    await settle();
    expect(ask).toHaveBeenCalledWith("project_settings.edit", {
      project: "SHOP",
      field: "base_branch",
      value: "release/2.3",
      repo: "r2",
    });
  });
});
