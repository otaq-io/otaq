// @vitest-environment happy-dom
// The run-command dialog in a project with several repos (tuq 143): a new app's form asks which repo it belongs to,
// Save waits for the pick and carries it (`repo`); an existing app shows its repo, locked, and keeps it; a one-repo
// project's dialog and request are as before.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { MenuItem } from "../../generated/MenuItem";
import type { RunCommandOpened } from "../../generated/RunCommandOpened";
import type { RunCommandRepo } from "../../generated/RunCommandRepo";
import type { RunCommandView } from "../../generated/RunCommandView";
import { request } from "../../tauri";
import { RunCommandDialog } from "./RunCommand";

vi.mock("../../tauri", () => ({ request: vi.fn(), subscribeEvents: vi.fn(), windowAction: vi.fn() }));
vi.mock("../../service", async (original) => ({
  ...(await original<typeof import("../../service")>()),
  pageEvents: { listen: () => ({ stop: () => undefined }) },
}));

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

const item = (id: string, label: string, checked: boolean): MenuItem => ({
  id,
  label,
  icon: null,
  shortcut: null,
  danger: false,
  disabled: false,
  hint: null,
  separated: false,
  checked,
  header: false,
});

/** The Repo choice with `picked` (`r-be` backend, `r-fe` frontend); `editable` false for an existing app. */
function repo(picked: string | null, editable = true): RunCommandRepo {
  const names: Record<string, string> = { "r-be": "backend", "r-fe": "frontend" };
  return {
    label: "Repo",
    value: picked === null ? "Choose a repo…" : (names[picked] ?? picked),
    picked,
    items: [item("r-be", "backend", picked === "r-be"), item("r-fe", "frontend", picked === "r-fe")],
    editable,
    hint: !editable
      ? "An app stays in its repo."
      : picked === null
        ? "Pick the repo this app belongs to."
        : null,
  };
}

function view(choice: RunCommandRepo | null, canSave: boolean): RunCommandView {
  return {
    project: "SHOP",
    title: "What command runs shop?",
    intro: "Runs in the repo’s folder, in the ticket’s copy of it, when you press Run.",
    repo: choice,
    command_placeholder: "e.g. pnpm dev",
    url_label: "Open URL",
    optional: "optional",
    url_placeholder: "e.g. http://localhost:$PORT",
    url_hint: "Leave empty for backends, CLIs and libraries — then there’s no Open button.",
    ask: null,
    thinking: null,
    why: null,
    saved: null,
    error: null,
    save: "Save & start",
    can_save: canSave,
    cancel: "Cancel",
    done: "Done",
    fill: null,
  };
}

let host: HTMLDivElement;
let root: Root;
const ask = vi.mocked(request);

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
  ask.mockReset();
});

/** The dialog opened from SHOP-40's Run (or with `params`) with `opened`; `after` answers the other requests. */
async function open(
  opened: RunCommandOpened,
  after: (method: string) => RunCommandView,
  params: object = { project: "SHOP", ticket: "SHOP-40", app: null },
) {
  ask.mockImplementation((method: string) =>
    Promise.resolve(method === "run.command_open" ? opened : after(method)),
  );
  await act(async () => {
    root.render(
      createElement(RunCommandDialog, {
        params,
        close: () => undefined,
      } as never),
    );
    await Promise.resolve();
  });
}

const button = (label: string) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent === label);
const select = () => document.querySelector<HTMLButtonElement>("button.select");

async function click(el: Element | null | undefined) {
  await act(async () => {
    (el as HTMLElement | null | undefined)?.click();
    await Promise.resolve();
  });
}

describe("the run-command dialog with several repos (tuq 143)", () => {
  it("asks for the repo, keeps Save disabled until the pick, and saves to the repo picked", async () => {
    await open({ view: view(repo(null), false), command: "pnpm dev", open_url: "" }, (method) =>
      method === "run.command_repo" ? view(repo("r-fe"), true) : view(repo("r-fe"), false),
    );
    expect(document.body.textContent).toContain("Repo");
    expect(select()?.textContent).toContain("Choose a repo…");
    expect(document.body.textContent).toContain("Pick the repo this app belongs to.");
    expect(button("Save & start")?.disabled).toBe(true);

    await click(select());
    const frontend = [...document.querySelectorAll('[role="menuitemradio"]')].find((e) =>
      e.textContent.includes("frontend"),
    );
    expect(frontend).toBeDefined();
    await click(frontend);
    expect(ask).toHaveBeenCalledWith("run.command_repo", {
      project: "SHOP",
      command: "pnpm dev",
      repo: "r-fe",
    });
    expect(select()?.textContent).toContain("frontend");
    expect(document.body.textContent).not.toContain("Pick the repo this app belongs to.");
    expect(button("Save & start")?.disabled).toBe(false);

    await click(button("Save & start"));
    expect(ask).toHaveBeenCalledWith("run.command_save", {
      project: "SHOP",
      command: "pnpm dev",
      open_url: "",
      app: null,
      repo: "r-fe",
    });
  });

  it("shows an existing app's repo locked and saves it there", async () => {
    await open({ view: view(repo("r-be", false), true), command: "cargo run", open_url: "" }, () =>
      view(repo("r-be", false), false),
    );
    expect(select()?.textContent).toContain("backend");
    expect(select()?.disabled).toBe(true);
    expect(document.body.textContent).toContain("An app stays in its repo.");
    await click(button("Save & start"));
    expect(ask).toHaveBeenCalledWith("run.command_save", {
      project: "SHOP",
      command: "cargo run",
      open_url: "",
      app: null,
      repo: "r-be",
    });
  });

  // tuq 143 refined (0.4 regression issue 7): a repo page's Ask the agent opens the form with its repo chosen, and
  // the title names the app.
  it("opened from a repo's page, asks for that repo's app with the repo chosen", async () => {
    const chosen = { ...view(repo("r-be"), false), title: "What command runs backend?" };
    await open({ view: chosen, command: "", open_url: "" }, () => chosen, {
      project: "SHOP",
      ask: true,
      repo: "r-be",
    });
    expect(ask).toHaveBeenCalledWith("run.command_open", {
      project: "SHOP",
      ticket: null,
      app: null,
      repo: "r-be",
    });
    expect(ask).toHaveBeenCalledWith("run.command_ask", { project: "SHOP", command: "" });
    expect(select()?.textContent).toContain("backend");
    expect(document.body.textContent).toContain("What command runs backend?");
  });

  it("is unchanged in a one-repo project: no Repo choice, and the request carries no repo", async () => {
    await open({ view: view(null, true), command: "pnpm dev", open_url: "" }, () => view(null, false));
    expect(ask).toHaveBeenCalledWith("run.command_open", { project: "SHOP", ticket: "SHOP-40", app: null });
    expect(select()).toBeNull();
    expect(document.body.textContent).not.toContain("Repo");
    await click(button("Save & start"));
    expect(ask).toHaveBeenCalledWith("run.command_save", {
      project: "SHOP",
      command: "pnpm dev",
      open_url: "",
      app: null,
    });
  });
});
