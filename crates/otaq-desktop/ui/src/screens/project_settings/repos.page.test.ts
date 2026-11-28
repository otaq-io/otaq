// @vitest-environment happy-dom
// Project settings → Repos (tuq 133, 121, 138; several-repos piece 2, frame E2-A): with two repos the page lists them
// with the home and a page per repo under Repos; Remove on a repo an open ticket changed shows the refusal under its
// row, Remove on another asks and removes it; Add repo picks a folder and a refused one says why; Mark as home sends
// the switch. A one-repo project keeps today's page, with a quiet "Add a repo…" in its Repository card.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import { RegistriesContext, registerScreens } from "../../app/registry";
import type { ProjectSettingsView } from "../../generated/ProjectSettingsView";
import type { SettingsRepoRow } from "../../generated/SettingsRepoRow";
import type { SettingsSection } from "../../generated/SettingsSection";
import { pickFolder, request } from "../../tauri";
import { projectSettings } from ".";
import { ProjectSettings } from "./ProjectSettings";

vi.mock("../../tauri", async (original) => ({
  ...(await original<typeof import("../../tauri")>()),
  request: vi.fn(),
  pickFolder: vi.fn(),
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

const ADD = {
  label: "Add repo…",
  hint: "Pick any git repository on your machine, even one in another project.",
  picker_title: "Choose a git repository",
};

const repoRow = (id: string, name: string, folder: string, home: boolean): SettingsRepoRow => ({
  id,
  name,
  folder,
  base_branch: "main",
  home: home ? "home" : null,
  home_action: home ? "Not the home" : "Mark as home",
  remove: "Remove…",
  remove_label: `Remove ${name}`,
  also_in: null,
});

const repository: SettingsSection<string> = {
  id: "repository",
  title: "Repository",
  intro: "Where agents start, how work leaves, and what runs before a merge.",
  rows: [
    {
      field: "name",
      label: "Name",
      description: "",
      control: { kind: "value", text: "shop", mono: false, boxed: false },
      dimmed: false,
      reset: null,
      button: null,
      set_by: null,
    },
  ],
  note: null,
};

const repoPage = (id: string, name: string, folder: string): SettingsSection<string> => ({
  id: `repo:${id}`,
  title: name,
  intro: `These run in ${name}’s folder, in every ticket’s copy of it.`,
  rows: [
    {
      field: "",
      label: "Folder",
      description: "",
      control: { kind: "value", text: folder, mono: true, boxed: false },
      dimmed: false,
      reset: null,
      button: null,
      set_by: null,
    },
  ],
  note: null,
});

/** shop with its repos: the home first when `home`. One repo: today's page. */
function view(repos: SettingsRepoRow[]): ProjectSettingsView {
  const several = repos.length > 1;
  const reposCard: SettingsSection<string> = {
    id: "repos",
    title: "Repos",
    intro: "Agents see every repo. Each repo’s own settings are on its page.",
    rows: [
      {
        field: "",
        label: "",
        description: "",
        control: { kind: "repos", columns: ["Repo", "Folder", "Base branch"], repos, add: ADD },
        dimmed: false,
        reset: null,
        button: null,
        set_by: null,
      },
    ],
    note: null,
  };
  const pages = repos.map((r) => repoPage(r.id, r.name, r.folder));
  return {
    key: "SHOP",
    name: "shop",
    path: "~/code/shop",
    nav: [
      ...(several
        ? [
            { id: "repos" as const, label: "Repos" },
            ...repos.map((r) => ({ id: `repo:${r.id}` as const, label: r.name })),
          ]
        : []),
      { id: "repository", label: "Repository" },
    ],
    app_settings: "App-wide settings (agents, notifications, appearance) are under the gear on the rail.",
    page: {
      page: "project",
      key: "SHOP",
      title: "shop",
      intro: "",
      sections: [...(several ? [reposCard, ...pages] : []), repository] as SettingsSection<never>[],
    },
    ...(several
      ? {}
      : { add_repo: { ...ADD, label: "Add a repo…", hint: "For a product kept in several repos." } }),
  };
}

const TWO = [
  repoRow("r1", "shop", "~/code/shop", true),
  repoRow("r2", "backend", "~/code/shop/backend", false),
];

const app = registerScreens({ projectSettings });
let root: Root;
let host: HTMLElement;
const ask = vi.mocked(request);
const picker = vi.mocked(pickFolder);

beforeEach(() => {
  ask.mockReset();
  picker.mockReset();
  ask.mockImplementation(() => Promise.resolve(view(TWO)));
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

const button = (text: string) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent === text) ?? null;

const rowOf = (repo: string) => host.querySelector<HTMLElement>(`tr[data-repo="${repo}"]`);

async function click(element: HTMLElement | null | undefined) {
  if (!element) throw new Error("nothing to click");
  act(() => {
    element.click();
  });
  await settle();
}

describe("Project settings → Repos", () => {
  it("lists both repos with the home, and a page per repo under Repos", async () => {
    await draw();
    const nav = [...host.querySelectorAll<HTMLElement>(".project-settings-nav-item")].map((b) => [
      b.textContent,
      b.dataset.nested === "true",
    ]);
    expect(nav).toEqual([
      ["Repos", false],
      ["shop", true],
      ["backend", true],
      ["Repository", false],
    ]);
    const names = [...host.querySelectorAll(".project-settings-repo-name > span:first-child")].map(
      (s) => s.textContent,
    );
    expect(names).toEqual(["shop", "backend"]);
    expect(rowOf("r1")?.querySelector(".project-settings-repo-home")?.textContent).toBe("home");
    expect(rowOf("r2")?.textContent).toContain("~/code/shop/backend");
    expect(host.querySelector('.project-settings-card[data-section="repo:r2"]')?.textContent).toContain(
      "These run in backend’s folder",
    );
    expect(button("Add repo…")).not.toBeNull();
    // Several repos: no quiet line in the Repository card.
    expect(host.textContent).not.toContain("Add a repo…");
  });

  it("notes a repo another project has too (138), and nothing on one only this project has", async () => {
    const shared = [TWO[0] as SettingsRepoRow, { ...(TWO[1] as SettingsRepoRow), also_in: "also in FE" }];
    ask.mockImplementation(() => Promise.resolve(view(shared)));
    await draw();
    expect(rowOf("r2")?.querySelector(".project-settings-repo-also-in")?.textContent).toBe("also in FE");
    expect(rowOf("r1")?.querySelector(".project-settings-repo-also-in")).toBeNull();
  });

  it("refuses removing a repo an open ticket changed, naming the ticket under its row", async () => {
    const refusal = "backend has changes in SHOP-1. It can be removed once they’re finished.";
    ask.mockImplementation((method: string) =>
      method === "project_settings.remove_repo_check"
        ? Promise.reject(new Error(refusal))
        : Promise.resolve(view(TWO)),
    );
    await draw();
    await click(rowOf("r2")?.querySelector<HTMLElement>('button[aria-label="Remove backend"]'));
    expect(ask).toHaveBeenCalledWith("project_settings.remove_repo_check", { project: "SHOP", repo: "r2" });
    expect(rowOf("r2")?.querySelector('[role="alert"]')?.textContent).toBe(refusal);
    expect(ask).not.toHaveBeenCalledWith("project_settings.remove_repo", expect.anything());
  });

  it("asks before removing a repo no open ticket changed, then shows the page without it", async () => {
    ask.mockImplementation((method: string) => {
      if (method === "project_settings.remove_repo_check")
        return Promise.resolve({
          repo: "r1",
          title: "Remove shop from shop?",
          text: "No open ticket in shop changed it. Tickets that start from now on won’t see it.",
          note: "Tickets already running keep the repos they started with.",
          cancel: "Cancel",
          confirm: "Remove shop",
        });
      if (method === "project_settings.remove_repo")
        return Promise.resolve(view([TWO[1] as SettingsRepoRow]));
      return Promise.resolve(view(TWO));
    });
    await draw();
    await click(rowOf("r1")?.querySelector<HTMLElement>('button[aria-label="Remove shop"]'));
    expect(document.body.textContent).toContain("Remove shop from shop?");
    expect(document.body.textContent).toContain("Tickets already running keep the repos they started with.");
    await click(button("Remove shop"));
    expect(ask).toHaveBeenCalledWith("project_settings.remove_repo", { project: "SHOP", repo: "r1" });
    // Back to one repo: today's page, with Add a repo… in the Repository card.
    expect(host.querySelector("tr[data-repo]")).toBeNull();
    expect(host.querySelector('.project-settings-card[data-section="repository"]')?.textContent).toContain(
      "Add a repo…",
    );
  });

  it("adds a picked folder, and says why when it isn't a git repository", async () => {
    const refused =
      "~/Downloads isn’t a git repository. Choose a folder that has one, or run git init in it first.";
    picker.mockResolvedValue("/Users/me/Downloads");
    ask.mockImplementation((method: string) =>
      method === "project_settings.add_repo"
        ? Promise.reject(new Error(refused))
        : Promise.resolve(view(TWO)),
    );
    await draw();
    await click(button("Add repo…"));
    expect(picker).toHaveBeenCalledWith("Choose a git repository");
    expect(ask).toHaveBeenCalledWith("project_settings.add_repo", {
      project: "SHOP",
      path: "/Users/me/Downloads",
    });
    expect(host.querySelector(".project-settings-add-repo [role='alert']")?.textContent).toBe(refused);
  });

  it("marks a repo as the home", async () => {
    await draw();
    await click(button("Mark as home"));
    expect(ask).toHaveBeenCalledWith("project_settings.set_home", {
      project: "SHOP",
      repo: "r2",
      home: true,
    });
  });

  it("gives a one-repo project today's page with a quiet Add a repo… that adds a second", async () => {
    ask.mockImplementation((method: string) =>
      Promise.resolve(method === "project_settings.add_repo" ? view(TWO) : view([TWO[0] as SettingsRepoRow])),
    );
    picker.mockResolvedValue("/Users/me/code/shop/backend");
    await draw();
    expect(host.querySelector('.project-settings-card[data-section="repos"]')).toBeNull();
    const repositoryCard = host.querySelector('.project-settings-card[data-section="repository"]');
    expect(repositoryCard?.textContent).toContain("For a product kept in several repos.");
    await click(button("Add a repo…"));
    expect(ask).toHaveBeenCalledWith("project_settings.add_repo", {
      project: "SHOP",
      path: "/Users/me/code/shop/backend",
    });
    expect(host.querySelectorAll("tr[data-repo]")).toHaveLength(2);
  });
});
