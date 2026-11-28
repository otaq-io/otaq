// @vitest-environment happy-dom
// Each repo's MCP servers on its page (tuq 140; several-repos piece 7, frame E2-A1): after warm builds, "MCP servers"
// and one row per server ("db", "from backend/.mcp.json · in a session: backend-db") with its switch, on by default; a
// switch is that repo's edit (`mcp_servers.<name>` with the repo), and the page shows what the service answers.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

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

const row = (field: string, label: string, description: string, control: SettingsControl): SettingsRow => ({
  field,
  label,
  description,
  control,
  dimmed: false,
  reset: null,
  button: null,
  set_by: null,
});

/** backend's page, ending with its two servers; `stripe` off when `stripeOn` is false. */
function view(stripeOn: boolean): ProjectSettingsView {
  const backend: SettingsSection<string> = {
    id: "repo:r2",
    title: "backend",
    intro: "These run in backend’s folder, in every ticket’s copy of it.",
    rows: [
      row("warm_builds", "Start new worktrees from a warm build", "", { kind: "toggle", on: true }),
      row(
        "",
        "MCP servers",
        "backend’s own servers start in its folder for every ticket, named after it. On by default.",
        {
          kind: "note",
          text: "",
        },
      ),
      row("mcp_servers.db", "db", "from backend/.mcp.json · in a session: backend-db", {
        kind: "toggle",
        on: true,
      }),
      row("mcp_servers.stripe", "stripe", "from backend/.mcp.json · in a session: backend-stripe", {
        kind: "toggle",
        on: stripeOn,
      }),
    ],
    note: null,
  };
  return {
    key: "SHOP",
    name: "shop",
    path: "~/code/shop",
    nav: [{ id: "repo:r2", label: "backend" }],
    app_settings: "App-wide settings (agents, notifications, appearance) are under the gear on the rail.",
    page: {
      page: "project",
      key: "SHOP",
      title: "shop",
      intro: "",
      sections: [backend] as SettingsSection<never>[],
    },
  };
}

const app = registerScreens({ projectSettings });
let root: Root;
let host: HTMLElement;
const ask = vi.mocked(request);

beforeEach(() => {
  ask.mockReset();
  ask.mockImplementation((method: string) => Promise.resolve(view(method !== "project_settings.edit")));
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

const page = () => host.querySelector<HTMLElement>(`.project-settings-card[data-section="repo:r2"]`);
const switchOf = (label: string) =>
  page()?.querySelector<HTMLButtonElement>(`[role="switch"][aria-label="${label}"]`);

describe("A repo's MCP servers in Project settings", () => {
  it("lists each server with where it comes from and its name in a session, on by default", async () => {
    await draw();
    const text = page()?.textContent ?? "";
    expect(text).toContain("MCP servers");
    expect(text).toContain("from backend/.mcp.json · in a session: backend-db");
    expect(text).toContain("from backend/.mcp.json · in a session: backend-stripe");
    expect(switchOf("db")?.getAttribute("aria-checked")).toBe("true");
    expect(switchOf("stripe")?.getAttribute("aria-checked")).toBe("true");
  });

  it("switches one off as the repo's edit and shows the answer", async () => {
    await draw();
    act(() => {
      switchOf("stripe")?.click();
    });
    await settle();
    expect(ask).toHaveBeenCalledWith("project_settings.edit", {
      project: "SHOP",
      field: "mcp_servers.stripe",
      value: false,
      repo: "r2",
    });
    expect(switchOf("stripe")?.getAttribute("aria-checked")).toBe("false");
    expect(switchOf("db")?.getAttribute("aria-checked")).toBe("true");
  });
});
