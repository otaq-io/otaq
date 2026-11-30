// Add project with a home (tuq 121; several-repos piece 2, frame D5-A3): a folder with git repos inside it offers
// "<folder> is the home"; while it is on, the repos found inside are listed, ticked, and an unticked one is sent back
// as left out. Another folder starts its choice from scratch.
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { AddProjectView } from "../../generated/AddProjectView";
import { AddProjectFields, staticAddProject } from "./AddProjectForm";
import { markHome, newForm, pickFolder, tickFound } from "./logic";

const FORM: AddProjectView = {
  first_run: false,
  title: "Add a project",
  text: null,
  folder: "~/code/shop",
  folder_look: "valid",
  choose: "Change…",
  choose_quiet: true,
  picker_title: "Add project",
  error: null,
  repo_path: "/code/shop",
  name: null,
  base: null,
  key: null,
  footnote: null,
  add: "Add project",
  adding: "Adding…",
  can_add: true,
  add_error: null,
  cancel: "Cancel",
  trust_line: null,
  trust_error: null,
  continue_label: "Continue",
  flow: null,
};

const HOME = {
  toggle: true,
  label: "shop is the home",
  note: "Its own files are the shared ones; the repos inside it are offered.",
  on: true,
  found_title: "Found inside shop",
  found: [
    {
      path: "/code/shop/backend",
      name: "backend",
      folder: "~/code/shop/backend",
      base_branch: "main",
      ticked: true,
    },
    {
      path: "/code/shop/frontend",
      name: "frontend",
      folder: "~/code/shop/frontend",
      base_branch: "develop",
      ticked: false,
    },
  ],
  foot: "Untick a repo to leave it out. Folders inside the home that aren’t git repos aren’t offered.",
};

const draw = (view: AddProjectView) =>
  renderToStaticMarkup(createElement(AddProjectFields, { state: staticAddProject(view) }));

describe("Add project with a home", () => {
  it("offers nothing new for a folder without repos inside", () => {
    expect(draw(FORM)).not.toContain("is the home");
  });

  it("lists the repos found inside the home, ticked or left out", () => {
    const html = draw({ ...FORM, home: HOME });
    expect(html).toContain("shop is the home");
    expect(html).toContain("Found inside shop");
    expect(html).toContain("~/code/shop/backend");
    expect(html).toContain("develop");
    expect(html.match(/type="checkbox"[^>]*checked/g)).toHaveLength(2);
    // Off: the choice alone.
    expect(draw({ ...FORM, home: { ...HOME, on: false, found: [] } })).not.toContain("Found inside");
  });

  // tuq 134 refined (0.4 regression issue 2): the repos' shared folder that isn't a git repo lists its repos at once,
  // with no home box to tick.
  it("lists a shared folder's repos with no home box", () => {
    const html = draw({
      ...FORM,
      home: {
        ...HOME,
        toggle: false,
        label: "",
        note: "product isn’t a git repo: the repos inside it are the project’s. With several, Otaq can make product their home next.",
        found_title: "Found inside product",
      },
    });
    expect(html).not.toContain("is the home");
    expect(html).toContain("Found inside product");
    expect(html).toContain("~/code/shop/backend");
    expect(html.match(/type="checkbox"/g)).toHaveLength(2);
  });

  it("sends the home and the repos left out, and forgets them for another folder", () => {
    let form = markHome(newForm(false, "/code/shop"), true);
    form = tickFound(form, "/code/shop/frontend", false);
    expect(form).toMatchObject({ home: true, left_out: ["/code/shop/frontend"] });
    expect(tickFound(form, "/code/shop/frontend", true).left_out).toEqual([]);
    const other = pickFolder(form, "/code/billing");
    expect(other.home).toBeUndefined();
    expect(other.left_out).toBeUndefined();
  });
});
