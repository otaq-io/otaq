// What every Settings section reads: the open page from the Rust view and the calls back to it. The Settings overlay
// provides it; the section components (registered per id) take their rows from it.
import { type ReactNode, createContext, useContext } from "react";

import type { SettingsButtonAction } from "../../generated/SettingsButtonAction";
import type { SettingsNavRow } from "../../generated/SettingsNavRow";
import type { SettingsPage } from "../../generated/SettingsPage";
import type { SettingsSection } from "../../generated/SettingsSection";
import type { SettingsValue } from "../../generated/SettingsValue";

export interface SettingsContextValue {
  page: SettingsPage;
  /** The project whose page is open; `null` on the global page. */
  project: string | null;
  /** With several repos, the repo whose page this section is (tuq 137); absent elsewhere. */
  repo?: string;
  /** Saves one field (`settings.edit`); the fresh view replaces the page. */
  edit: (field: string, value: SettingsValue) => void;
  /** A button's action; `target` is what it acts on: the row's field (`edit_field`: `apps.add`, `apps.1.remove`) or
   * the app whose "Set by" line it undoes (`undo_run_command`, agents run the app). */
  act: (action: SettingsButtonAction, target?: string | null) => void;
  /** The header's place for a topic's own buttons (Keyboard shortcuts' Reset all, T-0395); `null` until it is
   * drawn, absent in the gallery. */
  headerSlot?: HTMLElement | null;
  /** Puts a topic's own heading in place of its nav label (one agent's page, T-0410); `null` gives the label back.
   * Absent in the gallery. */
  setHeading?: (heading: ReactNode | null) => void;
  /** Draws only this section of the open topic while it shows a page of its own (one agent on Agents, without the
   * tools above it); `null` gives the topic back. Absent in the gallery. */
  setSolo?: (section: string | null) => void;
  /** Counts the nav clicks: a topic showing a page of its own (one agent) goes back to its first page on one. */
  visit?: number;
  /** The agent Settings was opened on: Agents opens its page (Open agent…, T-0411). */
  agent?: string;
  /** Opens a project's page at one of its sections (What this agent reads' Edit in <project>'s settings →, T-0440).
   * Absent in the gallery. */
  openProject?: (project: string, section: string) => void;
  /** Opens another topic of app settings at one of its sections, as its nav row does (Settings → Noyan's Set up
   * <Tool> opens Tools). Absent in the gallery. */
  openTopic?: (section: string) => void;
}

export const SettingsContext = createContext<SettingsContextValue | null>(null);

export function useSettings(): SettingsContextValue {
  const value = useContext(SettingsContext);
  if (value === null) throw new Error("a settings section outside Settings");
  return value;
}

/** The section of that id on the open page, if it has one. */
export function sectionOf(page: SettingsPage, id: string): SettingsSection<string> | undefined {
  const sections: readonly SettingsSection<string>[] = page.sections;
  return sections.find((s) => s.id === id);
}

/** The DOM id of a field's input. */
export function fieldId(field: string): string {
  return `settings-field-${field.replace(/[^a-z0-9_]/gi, "-")}`;
}

/** The open global topic's nav row: the one holding `topic` (any of its sections), else the first. */
export function topicRow(rows: readonly SettingsNavRow[], topic: string | null): SettingsNavRow | undefined {
  const sections = (row: SettingsNavRow): readonly string[] => row.target.sections;
  return rows.find((r) => topic !== null && sections(r).includes(topic)) ?? rows[0];
}
