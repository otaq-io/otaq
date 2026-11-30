// The project's Settings page (the view switch's Settings): everything about this repository on one page in the
// project's main area. On the left the project's name and folder over the section list, which follows the scroll and
// jumps to a card on a click, and the line saying where app settings are; on the right one card per section, each
// drawn by the component registered for its id (`app.settings.project`). Every word and row comes from Rust
// (`project_settings.view`); an edit (`project_settings.edit`) answers with the fresh view.
import {
  type ComponentType,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { type ProjectSection, useRegistries } from "../../app/registry";
import type { ProjectSectionId } from "../../generated/ProjectSectionId";
import type { ProjectSettingsView } from "../../generated/ProjectSettingsView";
import type { RemoveProjectDialog } from "../../generated/RemoveProjectDialog";
import type { RequestError } from "../../generated/RequestError";
import type { SettingsButtonAction } from "../../generated/SettingsButtonAction";
import type { SettingsValue } from "../../generated/SettingsValue";
import { asRequestError, watchView } from "../../service";
import { request } from "../../tauri";
import { SettingsContext, type SettingsContextValue, sectionOf } from "../settings/context";
import { RemoveDialog } from "../settings/Dialogs";
import { Section } from "../settings/Rows";
import { activeCard, ownSection, repoId } from "./logic";
import { AddRepo, ReposCard } from "./Repos";

/** The service events after which the page is fetched again: a setting, the project, its warm build, its flow. */
const REFETCH_ON = ["settings_changed", "projects_changed", "warm_build_changed", "flow_changed"];

/** One card of the page: a registered section's component, or one the page draws itself (Repos, a repo's page). */
interface Card {
  id: ProjectSectionId;
  label: string;
  section: "repos" | "repo" | null;
  Component: ComponentType<{ project: string }> | null;
}

export interface ProjectSettingsProps {
  project: string;
  /** The section asked for from outside, counted: each new count scrolls to it once. */
  wanted?: { section: ProjectSectionId | null; n: number } | null;
}

export function ProjectSettings({ project, wanted = null }: ProjectSettingsProps) {
  const app = useRegistries();
  const [view, setView] = useState<ProjectSettingsView | null>(null);
  const [error, setError] = useState<RequestError | null>(null);
  const [remove, setRemove] = useState<RemoveProjectDialog | null>(null);
  const [active, setActive] = useState(0);
  const body = useRef<HTMLDivElement>(null);

  const load = useCallback(
    () => request("project_settings.view", { project }) as Promise<ProjectSettingsView>,
    [project],
  );
  useEffect(
    () =>
      watchView(load, REFETCH_ON, (state) => {
        if (state.view) setView(state.view);
        setError(state.error ?? null);
      }),
    [load],
  );
  // Another project's page is never drawn while this one loads.
  const shown = view?.key === project ? view : null;

  const failed = useCallback((e: unknown) => {
    setError(asRequestError(e));
  }, []);
  // An edit on a repo's page (137) is that repo's setting: it carries the repo's id.
  const editIn = useCallback(
    (repo: string | null, field: string, value: SettingsValue) => {
      const params = repo === null ? { project, field, value } : { project, field, value, repo };
      request("project_settings.edit", params).then((fresh) => {
        setView(fresh as ProjectSettingsView);
        setError(null);
      }, failed);
    },
    [project, failed],
  );
  const edit = useCallback(
    (field: string, value: SettingsValue) => {
      editIn(null, field, value);
    },
    [editIn],
  );
  const actIn = useCallback(
    (repo: string | null, action: SettingsButtonAction, target?: string | null) => {
      switch (action) {
        // "Set by Dev on SHOP-27 · Undo" (agents run the app): the page refetches on the `projects_changed` it sends.
        case "undo_run_command":
          request("run.command_undo", { project, app: target ?? null }).catch(failed);
          return;
        // Add app and Remove app (agents run the app): the row's own field, sent as an edit.
        case "edit_field":
          if (target) editIn(repo, target, "");
          return;
        case "remove_project":
          request("project_settings.remove_preview", { project }).then((d) => {
            setRemove(d as RemoveProjectDialog);
          }, failed);
          return;
        // The app's own rows: never on a project's page.
        case "cleanup":
        case "credits":
        case "allow_notifications":
        case "open_system_settings":
          return;
      }
    },
    [project, editIn, failed],
  );
  const act = useCallback(
    (action: SettingsButtonAction, target?: string | null) => {
      actIn(null, action, target);
    },
    [actIn],
  );

  const page = shown?.page;
  const context = useMemo<SettingsContextValue | null>(
    () => (page ? { page, project, edit, act } : null),
    [page, project, edit, act],
  );
  // Each repo's page edits that repo (137).
  const repoContext = useCallback(
    (id: ProjectSectionId): SettingsContextValue | null => {
      const repo = repoId(id);
      if (!context || repo === null) return context;
      return {
        ...context,
        repo,
        edit: (field, value) => {
          editIn(repo, field, value);
        },
        act: (action, target) => {
          actIn(repo, action, target);
        },
      };
    },
    [context, editIn, actIn],
  );
  // The page's own cards: Repos and a page per repo (frame E2-A); the rest are the registered sections.
  const cards = useMemo(
    () =>
      (shown?.nav ?? []).flatMap((item): Card[] => {
        const section = ownSection(item.id);
        if (section !== null) return [{ id: item.id, label: item.label, section, Component: null }];
        const entry = app.settings.project.get(item.id as ProjectSection);
        return entry ? [{ id: item.id, label: item.label, section: null, Component: entry.Component }] : [];
      }),
    [shown, app],
  );

  const cardElements = useCallback(
    () => Array.from(body.current?.querySelectorAll<HTMLElement>(":scope > .project-settings-card") ?? []),
    [],
  );
  const follow = useCallback(() => {
    const box = body.current;
    if (!box) return;
    const atBottom = box.scrollTop + box.clientHeight >= box.scrollHeight - 2;
    setActive(
      activeCard(
        cardElements().map((c) => c.offsetTop),
        box.scrollTop,
        atBottom,
      ),
    );
  }, [cardElements]);
  const jump = (i: number) => {
    const box = body.current;
    const card = cardElements()[i];
    if (!box || !card) return;
    box.scrollTo({ top: i === 0 ? 0 : card.offsetTop });
    setActive(i);
  };

  // Opened at a section from outside: scroll to it once its card is drawn.
  const scrolled = useRef(0);
  useLayoutEffect(() => {
    if (!wanted || wanted.n === scrolled.current || cards.length === 0) return;
    scrolled.current = wanted.n;
    const i = wanted.section === null ? 0 : cards.findIndex((c) => c.id === wanted.section);
    const box = body.current;
    const card = cardElements()[Math.max(0, i)];
    if (box && card) box.scrollTop = i <= 0 ? 0 : card.offsetTop;
    follow();
  }, [wanted, cards, cardElements, follow]);

  if (!shown || !context)
    return (
      <div className="project-settings" aria-busy={!error || undefined}>
        {error && (
          <p className="settings-problem" role="alert">
            {error.message}
          </p>
        )}
      </div>
    );
  return (
    <div className="project-settings">
      <nav className="project-settings-nav" aria-label={shown.name}>
        <div className="project-settings-head">
          <span className="project-settings-name">{shown.name}</span>
          <span className="project-settings-path">{shown.path}</span>
        </div>
        {cards.map((card, i) => (
          <button
            key={card.id}
            type="button"
            className="project-settings-nav-item"
            data-section={card.id}
            data-nested={card.section === "repo" || undefined}
            aria-current={i === active || undefined}
            onClick={() => {
              jump(i);
            }}
          >
            {card.label}
          </button>
        ))}
        <p className="project-settings-note">{shown.app_settings}</p>
      </nav>
      <div ref={body} className="project-settings-body" onScroll={follow}>
        {error && (
          <p className="settings-error" role="alert">
            {error.message}
          </p>
        )}
        <SettingsContext value={context}>
          {cards.map(({ id, section, Component }) => {
            const own = section === null ? undefined : sectionOf(shown.page, id);
            return (
              <div key={`${project}-${id}`} className="project-settings-card" data-section={id}>
                {Component !== null && <Component project={project} />}
                {section === "repos" && own && (
                  <ReposCard
                    project={project}
                    section={own}
                    onView={setView}
                    sharedDocs={shown.shared_docs}
                  />
                )}
                {section === "repo" && own && (
                  <SettingsContext value={repoContext(id)}>
                    <Section section={own} />
                  </SettingsContext>
                )}
                {id === "repository" && shown.add_repo !== undefined && (
                  <AddRepo project={project} add={shown.add_repo} onView={setView} guideAfter />
                )}
              </div>
            );
          })}
        </SettingsContext>
      </div>
      {remove !== null && (
        <RemoveDialog
          dialog={remove}
          onCancel={() => {
            setRemove(null);
          }}
          onConfirm={() => {
            setRemove(null);
            request("project_settings.remove", { project }).catch(failed);
          }}
        />
      )}
    </div>
  );
}
