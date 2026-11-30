// @vitest-environment happy-dom
// Each repo's page holds its own settings (tuq 137; several-repos piece 4, frame E2-A): an edit on a repo's page is
// that repo's (it carries the repo), an edit on the project's cards is the project's; an app name another repo has
// shows the service's refusal under its row; Remove app on a repo's page edits that repo.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import { overlays } from "../../app/overlays";
import { RegistriesContext, registerScreens } from "../../app/registry";
import type { ProjectSettingsView } from "../../generated/ProjectSettingsView";
import type { SettingsControl } from "../../generated/SettingsControl";
import type { SettingsRow } from "../../generated/SettingsRow";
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

const row = (field: string, label: string, control: SettingsControl): SettingsRow => ({
  field,
  label,
  description: "",
  control,
  dimmed: false,
  reset: null,
  button: null,
  set_by: null,
});

const text = (value: string, problem: string | null = null): SettingsControl => ({
  kind: "text",
  value,
  placeholder: "",
  mono: true,
  multiline: false,
  problem,
});

const removeApp: SettingsControl = {
  kind: "button",
  label: "Remove api",
  icon: "trash-2",
  destructive: true,
  action: "edit_field",
};

/** frontend's page with no app yet: its run command to set, with Ask the agent (tuq 143 refined). */
const frontendPage: SettingsSection<string> = {
  id: "repo:r3",
  title: "frontend",
  intro: null,
  rows: [
    {
      ...row("run_command", "Run command", text("")),
      button: { label: "Ask the agent", icon: "sparkles", tooltip: null },
    },
  ],
  note: null,
};

/** backend's page: its setup command and its app `api`, the name flagged when `taken`. */
const backendPage = (taken: string | null): SettingsSection<string> => ({
  id: "repo:r2",
  title: "backend",
  intro: "These run in backend’s folder, in every ticket’s copy of it.",
  rows: [
    row("setup_command", "Setup command", text("make deps")),
    row("apps.0.name", "App", text("api", taken)),
    row("apps.0.remove", "", removeApp),
  ],
  note: null,
});

const notes: SettingsSection<string> = {
  id: "project_notes",
  title: "Notes for agents",
  intro: null,
  rows: [row("project_notes", "Notes", text("Be kind"))],
  note: null,
};

function view(taken: string | null = null): ProjectSettingsView {
  return {
    key: "SHOP",
    name: "shop",
    path: "~/code/shop",
    nav: [
      { id: "repo:r2", label: "backend" },
      { id: "repo:r3", label: "frontend" },
      { id: "run", label: "Run" },
      { id: "project_notes", label: "Notes for agents" },
    ],
    app_settings: "App-wide settings (agents, notifications, appearance) are under the gear on the rail.",
    page: {
      page: "project",
      key: "SHOP",
      title: "shop",
      intro: "",
      sections: [
        backendPage(taken),
        frontendPage,
        { ...frontendPage, id: "run", title: "Run" },
        notes,
      ] as SettingsSection<never>[],
    },
  };
}

const app = registerScreens({ projectSettings });
let root: Root;
let host: HTMLElement;
const ask = vi.mocked(request);

beforeEach(() => {
  ask.mockReset();
  ask.mockImplementation(() => Promise.resolve(view()));
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
  document.body.replaceChildren();
  overlays.store.set([]);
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

/** Types `value` into the field without saving it. */
function type(input: HTMLInputElement | null | undefined, value: string) {
  if (!input) throw new Error("no field");
  act(() => {
    // The prototype's setter, so React's value tracker sees a change.
    Reflect.set(HTMLInputElement.prototype, "value", value, input);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function retype(input: HTMLInputElement | null | undefined, value: string) {
  if (!input) throw new Error("no field");
  type(input, value);
  act(() => {
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  });
  await settle();
}

describe("A repo's page in Project settings", () => {
  it("saves its own setup command: the edit carries the repo", async () => {
    await draw();
    await retype(card("repo:r2")?.querySelector("input"), "make all");
    expect(ask).toHaveBeenCalledWith("project_settings.edit", {
      project: "SHOP",
      field: "setup_command",
      value: "make all",
      repo: "r2",
    });
  });

  it("leaves the project's own cards the project's", async () => {
    await draw();
    await retype(card("project_notes")?.querySelector("input"), "Be brief");
    expect(ask).toHaveBeenCalledWith("project_settings.edit", {
      project: "SHOP",
      field: "project_notes",
      value: "Be brief",
    });
  });

  it("shows a taken app name's refusal under its row", async () => {
    const taken = "frontend already has an app called web";
    ask.mockImplementation((method: string, params?: unknown) =>
      Promise.resolve(
        method === "project_settings.edit" && (params as { field?: string }).field === "apps.0.name"
          ? view(taken)
          : view(),
      ),
    );
    await draw();
    const inputs = card("repo:r2")?.querySelectorAll("input");
    await retype(inputs?.[1], "web");
    expect(ask).toHaveBeenCalledWith("project_settings.edit", {
      project: "SHOP",
      field: "apps.0.name",
      value: "web",
      repo: "r2",
    });
    expect(card("repo:r2")?.querySelector(".settings-problem")?.textContent).toBe(taken);
  });

  // 0.4 regression issue 3: the refusal clears as soon as the name is unique again, as the user types, and is back
  // while the refused name is in the field.
  it("clears a taken app name's refusal as the name is typed unique again", async () => {
    const taken = "frontend already has an app called web";
    ask.mockImplementation((method: string, params?: unknown) =>
      Promise.resolve(
        method === "project_settings.edit" && (params as { field?: string }).field === "apps.0.name"
          ? view(taken)
          : view(),
      ),
    );
    await draw();
    const name = () => card("repo:r2")?.querySelectorAll("input")[1];
    await retype(name(), "web");
    expect(card("repo:r2")?.querySelector(".settings-problem")?.textContent).toBe(taken);
    type(name(), "api");
    expect(card("repo:r2")?.querySelector(".settings-problem")).toBeNull();
    expect(name()?.getAttribute("aria-invalid")).not.toBe("true");
    type(name(), "web");
    expect(card("repo:r2")?.querySelector(".settings-problem")?.textContent).toBe(taken);
  });

  it("keeps a problem of the saved value while the user types, as before", async () => {
    ask.mockImplementation(() => Promise.resolve(view("api is not a good name")));
    await draw();
    const name = () => card("repo:r2")?.querySelectorAll("input")[1];
    type(name(), "ap");
    expect(card("repo:r2")?.querySelector(".settings-problem")?.textContent).toBe("api is not a good name");
  });

  // tuq 143 refined (0.4 regression issue 7): a repo with no run command has Ask the agent, as a one-repo project's
  // Run card has; the dialog opens with that repo chosen.
  it("opens the run-command dialog from a repo's Ask the agent with that repo chosen", async () => {
    await draw();
    const askAgent = [...(card("repo:r3")?.querySelectorAll("button") ?? [])].find(
      (b) => b.textContent === "Ask the agent",
    );
    expect(askAgent).toBeDefined();
    act(() => {
      askAgent?.click();
    });
    expect(overlays.store.get()).toEqual([
      { id: "run_command", params: { project: "SHOP", ask: true, repo: "r3" } },
    ]);
  });

  it("opens it from a project's own Run card with no repo, as before", async () => {
    await draw();
    const askAgent = [...(card("run")?.querySelectorAll("button") ?? [])].find(
      (b) => b.textContent === "Ask the agent",
    );
    act(() => {
      askAgent?.click();
    });
    expect(overlays.store.get()).toEqual([{ id: "run_command", params: { project: "SHOP", ask: true } }]);
  });

  it("removes an app from its repo", async () => {
    await draw();
    const remove = [...(card("repo:r2")?.querySelectorAll("button") ?? [])].find(
      (b) => b.textContent === "Remove api",
    );
    act(() => {
      remove?.click();
    });
    await settle();
    expect(ask).toHaveBeenCalledWith("project_settings.edit", {
      project: "SHOP",
      field: "apps.0.remove",
      value: "",
      repo: "r2",
    });
  });
});
