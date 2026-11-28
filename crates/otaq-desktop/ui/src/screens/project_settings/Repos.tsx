// Project settings → Repos (tuq 133, 121, 138; frame E2-A): the project's repos with their folders and base branches
// and which one is the home ("also in FE" on one another project has too), each with Mark as home (or Not the home)
// and Remove, then Add repo; a repo's own page
// under the list; and a one-repo project's quiet "Add a repo…" in its Repository card (frame FE). Every word comes
// from Rust (`project_settings.rs`). Remove asks the service first: a repo an open ticket changed is refused, the
// reason under its row ("backend has changes in SHOP-40 and SHOP-42. …"); otherwise a question confirms it. Each
// change answers with the fresh page.
import { useState } from "react";

import { openOverlay } from "../../app/overlays";
import { Button, ConfirmDialog } from "../../components";
import type { ProjectSettingsView } from "../../generated/ProjectSettingsView";
import type { RemoveRepoDialog } from "../../generated/RemoveRepoDialog";
import type { SettingsAddRepo } from "../../generated/SettingsAddRepo";
import type { SettingsSection } from "../../generated/SettingsSection";
import type { SharedDocsView } from "../../generated/SharedDocsView";
import { asRequestError } from "../../service";
import { pickFolder, request } from "../../tauri";
import { Icon } from "../../theme/Icon";

export interface RepoActionsProps {
  project: string;
  /** The fresh page a change answers with. */
  onView: (view: ProjectSettingsView) => void;
}

/** Add repo (or "Add a repo…"): the folder picker, then the service's check; a refused folder says why under it.
 * `guideAfter`: the repo added is the second, so the setup guide follows (134). */
export function AddRepo({
  project,
  add,
  onView,
  guideAfter = false,
}: RepoActionsProps & { add: SettingsAddRepo; guideAfter?: boolean }) {
  const [problem, setProblem] = useState<string | null>(null);
  const pick = () => {
    void pickFolder(add.picker_title).then((path) => {
      if (path === null) return;
      request("project_settings.add_repo", { project, path }).then(
        (fresh) => {
          setProblem(null);
          onView(fresh as ProjectSettingsView);
          if (guideAfter) openOverlay("repos_guide", { project, from: "added" });
        },
        (e: unknown) => {
          setProblem(asRequestError(e).message);
        },
      );
    });
  };
  return (
    <div className="project-settings-add-repo">
      <Button label={add.label} variant="secondary" icon="plus" compact onClick={pick} />
      <span className="project-settings-add-repo-hint">{add.hint}</span>
      {problem !== null && (
        <p className="settings-problem" role="alert">
          {problem}
        </p>
      )}
    </div>
  );
}

/** Repos → Shared docs (134; frames S-1, E1-B3, E2-A5, E2-A6): where the shared docs live, with Choose… or Change…,
 * and without a home the line that MCP servers and hooks for every agent go in one; each link opens the guide. */
export function SharedDocs({ project, docs }: { project: string; docs: SharedDocsView }) {
  const guide = () => {
    openOverlay("repos_guide", { project, from: "settings" });
  };
  return (
    <div className="project-settings-shared-docs" role="group" aria-label={docs.title}>
      <div className="project-settings-shared-docs-head">
        <h4 className="project-settings-shared-docs-title">{docs.title}</h4>
        <button type="button" className="settings-link" onClick={guide}>
          {docs.action}
        </button>
      </div>
      <p className="project-settings-shared-docs-text">
        <span>{docs.text}</span>
        {docs.detail !== null && <span className="project-settings-shared-docs-detail">{docs.detail}</span>}
      </p>
      {docs.home_note !== null && (
        <p className="project-settings-shared-docs-note">
          {docs.home_note.text}{" "}
          <button type="button" className="settings-link" onClick={guide}>
            {docs.home_note.link}
          </button>
        </p>
      )}
    </div>
  );
}

/** The Repos card: its title and line, the list, then Add repo and Shared docs. */
export function ReposCard({
  project,
  section,
  onView,
  sharedDocs,
}: RepoActionsProps & { section: SettingsSection<string>; sharedDocs?: SharedDocsView }) {
  const control = section.rows[0]?.control;
  const [refused, setRefused] = useState<{ repo: string; message: string } | null>(null);
  const [asking, setAsking] = useState<RemoveRepoDialog | null>(null);
  if (control?.kind !== "repos") return null;

  const fresh = (view: unknown) => {
    setRefused(null);
    onView(view as ProjectSettingsView);
  };
  const failed = (repo: string) => (e: unknown) => {
    setRefused({ repo, message: asRequestError(e).message });
  };
  const remove = (repo: string) => {
    request("project_settings.remove_repo_check", { project, repo }).then((dialog) => {
      setRefused(null);
      setAsking(dialog as RemoveRepoDialog);
    }, failed(repo));
  };
  const home = (repo: string, on: boolean) => {
    request("project_settings.set_home", { project, repo, home: on }).then(fresh, failed(repo));
  };

  return (
    <section
      className="settings-section project-settings-repos"
      data-section={section.id}
      aria-label={section.title ?? ""}
    >
      {section.title !== null && <h3 className="settings-section-title">{section.title}</h3>}
      {section.intro !== null && <p className="settings-intro">{section.intro}</p>}
      <table className="project-settings-repos-table">
        <thead>
          <tr>
            {control.columns.map((c) => (
              <th key={c} scope="col">
                {c}
              </th>
            ))}
            <th scope="col" aria-label="Actions" />
          </tr>
        </thead>
        <tbody>
          {control.repos.map((repo) => (
            <tr key={repo.id} data-repo={repo.id} data-home={repo.home !== null || undefined}>
              <td className="project-settings-repo-name">
                <span>{repo.name}</span>
                {repo.home !== null && <span className="project-settings-repo-home">{repo.home}</span>}
                {refused?.repo === repo.id && (
                  <p className="settings-problem project-settings-repo-refused" role="alert">
                    <Icon name="triangle-alert" size={13} />
                    <span>{refused.message}</span>
                  </p>
                )}
              </td>
              <td className="project-settings-repo-folder">{repo.folder}</td>
              <td>{repo.base_branch}</td>
              <td className="project-settings-repo-actions">
                {repo.also_in !== null && (
                  <span className="project-settings-repo-also-in">{repo.also_in}</span>
                )}
                <button
                  type="button"
                  className="settings-link"
                  onClick={() => {
                    home(repo.id, repo.home === null);
                  }}
                >
                  {repo.home_action}
                </button>
                <button
                  type="button"
                  className="settings-link project-settings-repo-remove"
                  aria-label={repo.remove_label}
                  onClick={() => {
                    remove(repo.id);
                  }}
                >
                  {repo.remove}
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <AddRepo project={project} add={control.add} onView={onView} />
      {sharedDocs !== undefined && <SharedDocs project={project} docs={sharedDocs} />}
      {asking !== null && (
        <ConfirmDialog
          title={asking.title}
          destructive
          confirmLabel={asking.confirm}
          cancelLabel={asking.cancel}
          confirmIcon="trash-2"
          width={480}
          onCancel={() => {
            setAsking(null);
          }}
          onConfirm={() => {
            const repo = asking.repo;
            setAsking(null);
            request("project_settings.remove_repo", { project, repo }).then(fresh, failed(repo));
          }}
          body={
            <div className="project-settings-remove-repo">
              <p>{asking.text}</p>
              <p className="project-settings-remove-repo-note">{asking.note}</p>
            </div>
          }
        />
      )}
    </section>
  );
}
