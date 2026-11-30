import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { createRegistries, registered } from "../../app/registry";
import type { ApproveView } from "../../generated/ApproveView";
import type { ReviewChanged } from "../../generated/ReviewChanged";
import { review } from ".";
import type { DecisionChangeView } from "../../generated/DecisionChangeView";
import { passOverlay } from "./CheckDialogs";
import { ChangeDecisionBody, MergingSteps, ResultDialog } from "./Dialogs";
import { isSubmitKey } from "../../components/logic";
import { afterApproveAnyway, afterChoice, afterMerge, firstStep, messageAfter } from "./logic";

const CHANGED: ReviewChanged = {
  title: "SHOP-18 changed since you reviewed it · 1 new commit",
  commits: [{ sha: "4d9e2b1", subject: "fix(checkout): handle missing payment_intent" }],
  files: ["src/app/api/checkout/route.ts"],
  reviewed: "abc",
  reviewed_in: [],
  note: "Only the new commits are shown. Approve anyway merges them too.",
  anyway: "Approve anyway",
  send_back: "Send back…",
};

const VIEW: ApproveView = {
  key: "SHOP-18",
  menu: {
    key: "SHOP-18",
    title: "Approve SHOP-18 Checkout API",
    delivery_note: "Your flow delivers either way. Change it at the Done end of Edit flow.",
    items: [
      {
        choice: "local_merge",
        number: 1,
        icon: "git-merge",
        title: "Local merge",
        detail: "Squash into main",
        enabled: true,
      },
    ],
    note: "Both open a confirmation step before anything runs.",
    direct: null,
  },
  push_to_pr: false,
  confirm: {
    title: "Merge SHOP-18 into main",
    lead: "Squashed into one commit on main. Your folder fast-forwards if main is checked out and clean.",
    prepared: null,
    writing: null,
    asks: null,
    into: "Into (SHOP-18’s base branch)",
    target: "main",
    repo: "~/code/shop-web",
    locked: false,
    message_label: "Squash commit message",
    message: "SHOP-18: Checkout API",
    proposed: "SHOP-18: Checkout API",
    use_proposed: "Use the proposed message",
    note: "The worktree for SHOP-18 is removed unless it has uncommitted changes.",
    conflict: null,
    merge_check: { text: "No merge check · ", link: "set one in project settings", project: "SHOP" },
    manual_checks: null,
    merge: "Squash & merge",
    cancel: "Cancel",
    hint: "cancel · ⌘↵ merge",
  },
  merging: {
    title: "Local merge SHOP-18 Checkout API",
    steps: ["Merge main into the branch"],
    current: 0,
    hook: null,
    stop: null,
    label: "Merging…",
    note: "",
    close: "Close",
  },
  changed: null,
};

describe("the review screen", () => {
  it("shows the step git is on and the hook that runs under it, not the first step for the whole merge", () => {
    const merging: ApproveView["merging"] = {
      ...VIEW.merging,
      steps: ["Fetch main and bring it up to date", "Merge main into the branch", "Squash into main"],
      current: 2,
      hook: "running your pre-commit hook · 40 s",
    };
    const html = renderToStaticMarkup(createElement(MergingSteps, { merging }));
    expect(html.match(/data-done="true"/g)).toHaveLength(2);
    expect(html).toMatch(/data-current="true">.*?<span>Squash into main<\/span>/);
    expect(html).toContain("running your pre-commit hook · 40 s");
    const quiet = renderToStaticMarkup(
      createElement(MergingSteps, { merging: { ...merging, current: 0, hook: null } }),
    );
    expect(quiet).not.toContain("running your");
    expect(quiet.match(/data-current="true"/g)).toHaveLength(1);
    expect(quiet).not.toContain("Stop");
    const stoppable = renderToStaticMarkup(
      createElement(MergingSteps, { merging: { ...merging, stop: "Stop" } }),
    );
    expect(stoppable).toMatch(
      /running your pre-commit hook · 40 s<\/span><button[^>]*>.*?<span>Stop<\/span>/,
    );
  });

  it("registers both dialogs and ⌘↵ / ⌘⌫", () => {
    const app = createRegistries();
    review(app);
    const r = registered(app);
    expect(r.overlays).toEqual(
      expect.arrayContaining(["local_merge", "send_back", "change_decision", "send_back_pr"]),
    );
    expect(r.shortcuts).toEqual(expect.arrayContaining(["approve", "send_back"]));
  });

  it("Pass opens today's delivery choices only when a click Delivery comes next (FLW-14)", () => {
    expect(passOverlay("SHOP-18", "moved", false)).toBeNull();
    expect(passOverlay("SHOP-18", "local_merge", false)).toEqual({
      id: "local_merge",
      params: { ticket: "SHOP-18" },
    });
    // Open recorded decisions: the choice first (DEC-05).
    expect(passOverlay("SHOP-18", "local_merge", true)).toEqual({
      id: "local_merge",
      params: { ticket: "SHOP-18", menu: true },
    });
    expect(passOverlay("SHOP-18", "open_pr", false)).toEqual({
      id: "open_pr",
      params: { ticket: "SHOP-18" },
    });
    // The default flow's Done (`either`): Local merge or Open PR, as Approve offered them.
    expect(passOverlay("NOTE-1", "either", false)).toEqual({
      id: "local_merge",
      params: { ticket: "NOTE-1", menu: true },
    });
  });

  it("draws the conflict and uncommitted results with their texts", () => {
    const conflict = renderToStaticMarkup(
      createElement(ResultDialog, {
        ticket: "SHOP-18",
        result: {
          kind: "conflict",
          title: "Merging main in stopped — conflict",
          text: "main moved since SHOP-18 was built.",
          files: ["src/lib/stripe/session.ts", "package.json"],
          output: null,
          help: "SHOP-18 went back to its agent",
          worktree: "~/.otaq/wt/shop-web/SHOP-18",
          close: "Close",
        },
        close: () => undefined,
        retry: () => undefined,
        toSendBack: () => undefined,
      }),
    );
    for (const text of [
      "Merging main in stopped — conflict",
      "package.json",
      "SHOP-18 went back to its agent",
      "Close",
    ]) {
      expect(conflict).toContain(text);
    }
    expect(conflict).not.toContain("review-output");
    // A failed Merge check: its output in the box, no empty files list.
    const checkFailed = renderToStaticMarkup(
      createElement(ResultDialog, {
        ticket: "SHOP-14",
        result: {
          kind: "conflict",
          title: "Merge check failed on main",
          text: "Merge check `npm test` failed on the result with main merged in (exit 1).",
          files: [],
          output: "FAIL src/cart.test.ts\n  expected 2, got 3",
          help: "Nothing was merged into main.",
          worktree: null,
          close: "Close",
        },
        close: () => undefined,
        retry: () => undefined,
        toSendBack: () => undefined,
      }),
    );
    expect(checkFailed).toContain(
      '<pre class="review-output" data-tone="error">FAIL src/cart.test.ts\n  expected 2, got 3</pre>',
    );
    expect(checkFailed).not.toContain("review-files");
    const uncommitted = renderToStaticMarkup(
      createElement(ResultDialog, {
        ticket: "SHOP-19",
        result: {
          kind: "uncommitted",
          title: "SHOP-19 has 2 uncommitted files",
          files: ["src/components/pricing/PriceTable.tsx"],
          text: "Send it back so the agent commits them, or look at them first.",
          view: "View",
          send_back: "Send back…",
          cancel: "Cancel",
        },
        close: () => undefined,
        retry: () => undefined,
        toSendBack: () => undefined,
      }),
    );
    for (const text of ["SHOP-19 has 2 uncommitted files", "View", "Send back…", "PriceTable.tsx"]) {
      expect(uncommitted).toContain(text);
    }
  });
});

describe("the approve flow", () => {
  it("starts at the confirmation from a button or a drop, at the choice from ⌘↵", () => {
    expect(firstStep(VIEW, false)).toEqual({ kind: "confirm" });
    expect(firstStep(VIEW, true)).toEqual({ kind: "menu" });
    expect(firstStep({ ...VIEW, push_to_pr: true }, false)).toEqual({ kind: "open_pr" });
  });

  it("goes straight to the choice the review bar's Approve or its menu names", () => {
    expect(firstStep(VIEW, false, "local_merge")).toEqual({ kind: "confirm" });
    expect(firstStep(VIEW, false, "open_pr")).toEqual({ kind: "open_pr" });
    expect(firstStep(VIEW, false, "done_not_merged")).toEqual({ kind: "done_not_merged" });
    const first = firstStep({ ...VIEW, changed: CHANGED }, false, "open_pr");
    if (first.kind !== "changed") throw new Error("not changed");
    expect(afterApproveAnyway(first, VIEW, false, "open_pr")).toEqual({ kind: "open_pr" });
  });

  it("fills in the agent's message when it arrives, unless the user typed", () => {
    const writing = { writing: "Strong is still writing the message.", message: "SHOP-18: Checkout API" };
    const ready = { writing: null, message: "SHOP-18 Retry once" };
    expect(messageAfter(writing, ready, false)).toBe("SHOP-18 Retry once");
    expect(messageAfter(writing, ready, true)).toBeNull();
    expect(messageAfter(writing, writing, false)).toBeNull();
    expect(messageAfter(ready, ready, false)).toBeNull();
  });

  it("with one way to deliver, goes past the choice to its dialog (dogfood #18)", () => {
    const one = { ...VIEW, menu: { ...VIEW.menu, direct: "local_merge" as const } };
    expect(firstStep(one, true)).toEqual({ kind: "confirm" });
    const first = firstStep({ ...one, changed: CHANGED }, true);
    if (first.kind !== "changed") throw new Error("not changed");
    expect(afterApproveAnyway(first, one, true)).toEqual({ kind: "confirm" });
  });

  it("shows new commits since the review first; Approve anyway goes on", () => {
    const first = firstStep({ ...VIEW, changed: CHANGED }, true);
    expect(first).toEqual({ kind: "changed", changed: CHANGED, checkedFirst: true });
    if (first.kind !== "changed") throw new Error("not changed");
    expect(afterApproveAnyway(first, VIEW, true)).toEqual({ kind: "menu" });
    expect(afterApproveAnyway(first, VIEW, false)).toEqual({ kind: "confirm" });
    expect(afterApproveAnyway(first, { ...VIEW, push_to_pr: true }, false)).toEqual({ kind: "open_pr" });
    expect(afterApproveAnyway({ ...first, checkedFirst: false }, VIEW, false)).toBe("merge");
  });

  it("with nothing to merge, always shows the choice, Done first, and Done finishes at once", () => {
    const local = {
      choice: "local_merge" as const,
      number: 2,
      icon: "git-merge" as const,
      title: "Local merge",
      detail: "No changes in the repo",
      enabled: false,
    };
    const nothing: ApproveView = {
      ...VIEW,
      menu: {
        ...VIEW.menu,
        items: [
          {
            choice: "done",
            number: 1,
            icon: "circle-check",
            title: "Done, nothing to merge",
            detail: "Nothing to merge into main · counts as merged; the branch is kept",
            enabled: true,
          },
          local,
        ],
      },
    };
    expect(firstStep(nothing, false)).toEqual({ kind: "menu" });
    expect(firstStep(nothing, true)).toEqual({ kind: "menu" });
    expect(afterChoice("done")).toEqual({ kind: "finish" });
  });

  it("hands Open PR and Push to PR to their dialog", () => {
    expect(afterChoice("local_merge")).toEqual({ kind: "confirm" });
    expect(afterChoice("open_pr")).toEqual({ kind: "open_pr" });
    expect(afterChoice("push_to_pr")).toEqual({ kind: "open_pr" });
    expect(afterChoice("merge_into")).toEqual({ kind: "merge_into" });
    expect(afterChoice("done_not_merged")).toEqual({ kind: "done_not_merged" });
  });

  it("closes after a merge and shows every other answer", () => {
    expect(afterMerge({ kind: "merged", toasts: [] })).toEqual({ kind: "done" });
    // A hook refused it: the refusal is on the ticket, the dialog closes.
    expect(
      afterMerge({
        kind: "on_ticket",
        toast: { title: "HOOK-1: your commit-msg hook refused the merge", text: null },
      }),
    ).toEqual({ kind: "done" });
    expect(afterMerge({ kind: "changed", changed: CHANGED })).toEqual({
      kind: "changed",
      changed: CHANGED,
      checkedFirst: false,
    });
    const refused = {
      kind: "refused",
      title: "Can’t merge into main yet",
      message: "m",
      retry: "Retry",
      close: "Close",
    } as const;
    expect(afterMerge(refused)).toEqual({ kind: "result", result: refused });
    const stopped = {
      kind: "stopped",
      title: "Merge check stopped",
      message: "The merge check was stopped; nothing was merged into main.",
      close: "Close",
    } as const;
    expect(afterMerge(stopped)).toEqual({ kind: "result", result: stopped });
  });

  it("merges with ⌘↵ or Ctrl+↵ in the message", () => {
    expect(isSubmitKey({ key: "Enter", metaKey: true, ctrlKey: false })).toBe(true);
    expect(isSubmitKey({ key: "Enter", metaKey: false, ctrlKey: true })).toBe(true);
    expect(isSubmitKey({ key: "Enter", metaKey: false, ctrlKey: false })).toBe(false);
  });
});

// Hand-written views, as `decision_change.rs` words them (*07 → Change… on SHOP-23*).
const SEND_BACK: DecisionChangeView = {
  kind: "send_back",
  id: "SHOP-23#1",
  key: "SHOP-23",
  title: "Change this decision",
  question: "Split fullName everywhere, or only in the profile form?",
  summary: "Built: only in the profile form · Other option: everywhere",
  label: "SEND BACK TO THE AGENT WITH",
  text: "everywhere",
  help: "Prefilled with the other option. Edit it or write your own.",
  note: "This is a Send back: SHOP-23 goes back to Dev with this message and any line comments you’ve written, and its agent continues in the same session. Its next submit is validated again.",
  comments: 0,
  confirm: "Send back to the agent",
  cancel: "Cancel",
  hint: "cancel",
};

const changeHtml = (view: DecisionChangeView) =>
  renderToStaticMarkup(createElement(ChangeDecisionBody, { view, close: () => undefined }));

describe("Change… on a recorded decision (DEC-06)", () => {
  it("on a ticket: Change this decision, prefilled with the other option, sends it back", () => {
    const out = changeHtml(SEND_BACK);
    for (const text of [
      "Change this decision",
      "Split fullName everywhere, or only in the profile form?",
      "Built: only in the profile form · Other option: everywhere",
      "SEND BACK TO THE AGENT WITH",
      // A growing text area, not a one-line field that scrolls sideways (dogfood #27).
      'data-grow="true">everywhere</textarea>',
      "Prefilled with the other option.",
      "This is a Send back:",
      "Send back to the agent",
    ]) {
      expect(out).toContain(text);
    }
    expect(out).not.toContain("decision-mark");
  });
});
