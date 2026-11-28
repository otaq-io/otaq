// @vitest-environment happy-dom
// The multi-repo setup guide (tuq 134, 137; several-repos piece 14, frame E1-B): three equal answers with none picked,
// each sending its own request (Make the home, Use my own home with a repo or a folder, No home); separate folders show
// two answers and why; a home marked while adding shows only Still empty with Done; a one-repo project's guide closes
// at once. Settings' Shared docs opens the guide.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import { overlays } from "../../app/overlays";
import type { ReposGuideAnswer } from "../../generated/ReposGuideAnswer";
import type { ReposGuideView } from "../../generated/ReposGuideView";
import type { SharedDocsView } from "../../generated/SharedDocsView";
import { pickFolder, request } from "../../tauri";
import { answerRequest, ReposGuideOverlay, ReposGuideSheet } from "./ReposGuide";
import { SharedDocs } from "./Repos";

vi.mock("../../tauri", async (original) => ({
  ...(await original<typeof import("../../tauri")>()),
  request: vi.fn(),
  pickFolder: vi.fn(),
}));

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

const MAKE: ReposGuideAnswer = {
  id: "make_home",
  title: "Otaq makes the home",
  text: "~/code/shop already holds backend and frontend. Otaq turns it into a git repo that tracks only the shared docs, and keeps its index of the repos up to date.",
  warning:
    "Only if ~/code/shop holds just this product: Claude Code reads every parent folder’s CLAUDE.md, so other repos inside it would read shop’s too.",
  writes: {
    heading: "What Otaq writes in ~/code/shop",
    files: [
      {
        label: "AGENTS.md · Otaq’s block",
        lines: [
          "<!-- otaq:repos -->",
          "- `backend/` · The shop’s API. Read backend/AGENTS.md before changing it.",
          "<!-- /otaq:repos -->",
        ],
      },
      { label: "CLAUDE.md", lines: ["@AGENTS.md"] },
      { label: ".gitignore", lines: ["# otaq:repos", "/backend/", "/frontend/", "# /otaq:repos"] },
    ],
    note: "Nothing else: no folders, templates or sample docs. It starts local, with no remote.",
  },
  repos: [],
  choose_repo: null,
  choose_folder: null,
  picker_title: null,
  confirm: "Make the home",
};

const OWN: ReposGuideAnswer = {
  id: "own_home",
  title: "Use my own home",
  text: "Pick a repo you already keep as one: its AGENTS.md, docs and decisions become the shared ones.",
  warning: null,
  writes: null,
  repos: [
    { id: "b", name: "backend", folder: "~/code/shop/backend" },
    { id: "f", name: "frontend", folder: "~/code/shop/frontend" },
  ],
  choose_repo: "Choose a repo…",
  choose_folder: "Choose folder…",
  picker_title: "Choose your home’s git repository",
  confirm: "Use this home",
};

const NONE: ReposGuideAnswer = {
  id: "no_home",
  title: "No home: my docs live elsewhere",
  text: "Confluence, Notion, a wiki, or none. The repos stay as they are.",
  warning: null,
  writes: null,
  repos: [],
  choose_repo: null,
  choose_folder: null,
  picker_title: null,
  confirm: "Keep the repos as they are",
};

function sheet(answers: ReposGuideAnswer[], notOffered: string | null = null): ReposGuideView {
  return {
    project: "SHOP",
    title: "shop has 2 repos now",
    question: {
      heading: "Where do shop’s shared docs live?",
      intro: "Agents work across every repo.",
      not_offered: notOffered,
      answers,
    },
    still_empty: {
      title: "Still empty",
      rows: [{ repo: "f", name: "frontend", text: "has no setup command yet" }],
      note: "backend keeps the settings this project had. Fill it in Settings, or let an agent set it as it works.",
    },
    done: "Done",
    close: "Close",
  };
}

let host: HTMLDivElement;
let root: Root;
const sent = vi.mocked(request);

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  sent.mockReset();
  sent.mockResolvedValue(null);
  vi.mocked(pickFolder).mockReset();
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
  host.remove();
  overlays.store.set([]);
});

async function draw(element: ReturnType<typeof createElement>) {
  await act(async () => {
    root.render(element);
    await Promise.resolve();
  });
}

const text = () => document.body.textContent;

function radio(label: string): HTMLInputElement {
  const found = Array.from(document.querySelectorAll<HTMLLabelElement>("label.choice")).find((l) =>
    l.textContent.includes(label),
  );
  const input = found?.querySelector("input");
  if (!input) throw new Error(`no choice ${label}`);
  return input;
}

function button(label: string): HTMLButtonElement {
  const found = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent.trim() === label,
  );
  if (!found) throw new Error(`no button ${label}`);
  return found;
}

async function click(el: HTMLElement) {
  await act(async () => {
    el.click();
    await Promise.resolve();
  });
}

describe("the guide's answers", () => {
  it("sends Make the home, and shows what Otaq writes only once it is picked", async () => {
    const close = vi.fn();
    await draw(createElement(ReposGuideSheet, { view: sheet([MAKE, OWN, NONE]), close }));
    expect(text()).toContain("Where do shop’s shared docs live?");
    expect(text()).toContain("Still empty");
    expect(text()).toContain("has no setup command yet");
    // None picked: nothing to confirm, and the preview waits.
    expect(button("Make the home").disabled).toBe(true);
    expect(text()).not.toContain("What Otaq writes in ~/code/shop");
    await click(radio("Otaq makes the home"));
    expect(text()).toContain("What Otaq writes in ~/code/shop");
    expect(text()).toContain("@AGENTS.md");
    expect(text()).toContain("would read shop’s too");
    await click(button("Make the home"));
    expect(sent).toHaveBeenCalledWith("repos_guide.make", { project: "SHOP" });
    expect(close).toHaveBeenCalled();
  });

  it("sends Use my own home with the repo picked, or a folder chosen", async () => {
    const close = vi.fn();
    await draw(createElement(ReposGuideSheet, { view: sheet([MAKE, OWN, NONE]), close }));
    await click(radio("Use my own home"));
    expect(button("Use this home").disabled).toBe(true);
    await click(radio("frontend"));
    await click(button("Use this home"));
    expect(sent).toHaveBeenCalledWith("repos_guide.own", { project: "SHOP", repo: "f" });

    vi.mocked(pickFolder).mockResolvedValue("/Users/me/code/shop-docs");
    await click(button("Choose folder…"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(text()).toContain("/Users/me/code/shop-docs");
    await click(button("Use this home"));
    expect(sent).toHaveBeenLastCalledWith("repos_guide.own", {
      project: "SHOP",
      path: "/Users/me/code/shop-docs",
    });
  });

  it("sends No home, and a refusal stays under the answer", async () => {
    const close = vi.fn();
    await draw(createElement(ReposGuideSheet, { view: sheet([MAKE, OWN, NONE]), close }));
    await click(radio("No home: my docs live elsewhere"));
    await click(button("Keep the repos as they are"));
    expect(sent).toHaveBeenCalledWith("repos_guide.no_home", { project: "SHOP" });
    expect(close).toHaveBeenCalledTimes(1);

    sent.mockRejectedValueOnce({ message: "~/code/shop is a git repo already" });
    await click(radio("Otaq makes the home"));
    await click(button("Make the home"));
    expect(document.querySelector("[role=alert]")?.textContent).toBe("~/code/shop is a git repo already");
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("separate folders show two answers and why", async () => {
    await draw(
      createElement(ReposGuideSheet, {
        view: sheet(
          [OWN, NONE],
          "backend and frontend are in separate folders, with no folder of their own to make a home from.",
        ),
        close: vi.fn(),
      }),
    );
    expect(text()).toContain("are in separate folders");
    expect(text()).not.toContain("Otaq makes the home");
    expect(document.querySelectorAll("[data-answer]").length).toBe(2);
  });

  it("a home marked while adding shows only Still empty, with Done", async () => {
    const close = vi.fn();
    await draw(
      createElement(ReposGuideSheet, {
        view: { ...sheet([]), question: null, title: "shop has 3 repos now" },
        close,
      }),
    );
    expect(text()).not.toContain("Where do");
    expect(text()).toContain("frontend");
    await click(button("Done"));
    expect(close).toHaveBeenCalled();
    expect(sent).not.toHaveBeenCalled();
  });

  it("a one-repo project's guide asks and closes without showing anything", async () => {
    const close = vi.fn();
    sent.mockResolvedValue(null);
    await draw(createElement(ReposGuideOverlay, { params: { project: "SHOP", from: "added" }, close }));
    expect(sent).toHaveBeenCalledWith("repos_guide.view", { project: "SHOP", from: "added" });
    expect(close).toHaveBeenCalled();
    expect(host.textContent).toBe("");
  });

  it("maps each answer to its request", () => {
    expect(answerRequest("SHOP", "own_home", null, null)).toBeNull();
    expect(answerRequest("SHOP", "own_home", "b", "/x")).toEqual({
      method: "repos_guide.own",
      params: { project: "SHOP", path: "/x" },
    });
  });
});

describe("Settings → Repos → Shared docs", () => {
  it("says there's no home, and its link opens the guide from Settings", async () => {
    const docs: SharedDocsView = {
      title: "Shared docs",
      text: "No home: shop’s docs live elsewhere.",
      detail: null,
      action: "Change…",
      home_note: { text: "MCP servers and hooks for every agent go in a home.", link: "Choose a home…" },
    };
    await draw(createElement(SharedDocs, { project: "SHOP", docs }));
    expect(text()).toContain("MCP servers and hooks for every agent go in a home.");
    await click(button("Choose a home…"));
    expect(overlays.store.get()).toEqual([
      { id: "repos_guide", params: { project: "SHOP", from: "settings" } },
    ]);
  });
});
