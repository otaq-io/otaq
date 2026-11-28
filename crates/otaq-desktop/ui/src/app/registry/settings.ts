// Settings sections (*15 · Settings*), in nav order: the app's Settings page's, and the cards of a project's Settings
// page. The Settings screen (T-0234) and the project's page draw the sections the Rust view sends (`settings_page.rs`,
// `project_settings.rs`) that are registered here; each section's screen registers its own. Labels, rows and icons come from the Rust settings view; the ids are its
// `GlobalSectionId` / `ProjectSectionId`, and the lists below are checked against them both ways.
import type { ComponentType } from "react";

import type { GlobalSectionId } from "../../generated/GlobalSectionId";
import type { ProjectSectionId } from "../../generated/ProjectSectionId";

/** Every id of the union, once: a missing or unknown id fails the type check. */
type Every<U extends string, L extends readonly U[]> = [Exclude<U, L[number]>] extends [never] ? L : never;
const every =
  <U extends string>() =>
  <L extends readonly U[]>(list: Every<U, L>) =>
    list;

export const GLOBAL_SECTIONS = every<GlobalSectionId>()([
  /** M23, UX-65: Tools: the tools on this Mac and where each tool is used. Other screens open Settings here by this
   * id. */
  "tools",
  /** UX-70: Noyan, right after Tools: Noyan starts on. Other screens open Settings here by this id. */
  "noyan",
  /** Git & pull requests: git and the PR providers on this machine. Other screens open Settings here by this id. */
  "git",
  /** Limits & usage: the optional agent limit, then each tool's "% left". */
  "agent_limits",
  "usage",
  "notifications",
  "appearance",
  /** M29: the short list and every shortcut, with the single-letter switch (T-0395). */
  "keyboard_shortcuts",
  "data",
  /** The last one: Settings → About (d0071). */
  "about",
] as const);

/** The project page's cards it draws itself, not registered: Repos and a repo's own page (`repo:<id>`; several-repos,
 * frame E2-A). */
type OwnProjectSectionId = "repos" | `repo:${string}`;

export const PROJECT_SECTIONS = every<Exclude<ProjectSectionId, OwnProjectSectionId>>()([
  /** The project's flow: the strip of its stages and its actions (FLW-07). */
  "flow",
  /** Name, base branch, the flow's delivery, the PR provider, the merge check. */
  "repository",
  /** The apps: run commands and Open URLs. */
  "run",
  /** Setup command, the variables you set, files to copy, ticket resources, finished tickets, warm build. */
  "workspace",
  /** The notes every agent in the project gets (AGM-02). */
  "project_notes",
  "remove_project",
] as const);

export type GlobalSection = GlobalSectionId;
export type ProjectSection = Exclude<ProjectSectionId, OwnProjectSectionId>;

export type GlobalSectionEntries = Record<GlobalSection, { Component: ComponentType }>;
/** A project section is drawn for one project, by key. */
export type ProjectSectionEntries = Record<ProjectSection, { Component: ComponentType<{ project: string }> }>;
