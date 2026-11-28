// @vitest-environment happy-dom
// SHOP-40's card once its PRs ended mixed (tuq 136, E3-A card A): "Done · partly merged" in amber, never a clean
// Done's green, and the muted note under it naming the repo that didn't land. The words and colours are Rust's
// (`card_line.rs`: the line's `warning` tone and `paused` dot; the note from `ticket_repos::did_not_land`).
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";

import type { TicketCardView } from "../generated/TicketCardView";
import { TicketCard } from ".";
import { paletteInk, toneInk } from "./look";

const SHOP_40: TicketCardView = {
  key: "SHOP-40",
  priority: null,
  title: "Show the user’s avatar",
  status: { text: "Done · partly merged", dot: "paused", tone: "warning", icon: null },
  blocks: null,
  avatar: null,
  who: null,
  time: { text: "today", stale: false },
  edge: null,
  action: null,
  note: { icon: "git-pull-request", text: "frontend didn’t land" },
  opens: null,
  hover: { status: "Done · partly merged", details: [] },
  faded: null,
  fresh: false,
  open_sheet: "Open panel",
  open_sheet_keys: "↵",
  open_terminal: "Open terminal",
};

// SHOP-35 for comparison: a clean Done.
const SHOP_35: TicketCardView = {
  ...SHOP_40,
  key: "SHOP-35",
  title: "Product image zoom",
  status: { text: "Merged into main", dot: "approved", tone: "secondary", icon: null },
  note: null,
};

let host: HTMLElement;
let root: Root;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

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
});

function render(card: TicketCardView) {
  act(() => {
    root.render(createElement(TicketCard, { card }));
  });
}

describe("a partly merged card", () => {
  it("reads Done · partly merged in amber, with the repo that didn't land under it", () => {
    render(SHOP_40);
    const text = host.querySelector(".card-status-text") as HTMLElement;
    expect(text.textContent).toBe("Done · partly merged");
    expect(text.style.color).toBe(toneInk("warning").fg);
    const dot = host.querySelector(".card-status-dot") as HTMLElement;
    expect(dot.style.background).toBe(paletteInk("paused"));
    expect(host.querySelector(".card-note")?.textContent).toContain("frontend didn’t land");
    // No count of landed repos (tuq 136): not "1 of 2 PRs merged".
    expect(host.textContent).not.toMatch(/\d of \d/);
  });

  it("isn't drawn like a clean Done", () => {
    render(SHOP_35);
    const clean = (host.querySelector(".card-status-text") as HTMLElement).style.color;
    expect(host.querySelector(".card-note")).toBeNull();
    expect(clean).not.toBe(toneInk("warning").fg);
  });
});
