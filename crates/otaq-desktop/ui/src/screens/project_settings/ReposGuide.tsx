// The multi-repo setup guide (tuq 134, 137; frame E1-B): a sheet when a project gets its second repo (added with
// several, or a second added later) and from Settings → Repos → Shared docs. It asks where the shared docs live with
// three equal answers, none picked: Otaq makes the home (only where the repos share a folder of their own, with the
// warning and exactly what Otaq writes), Use my own home (a repo of the project, or a folder added as one), No home.
// Where Otaq can't make the home, a line says why. Under it, Still empty names each repo's empty settings. A home
// already marked while adding answers the question: only Still empty shows, with Done. Closing it leaves the question
// in Settings → Repos (Shared docs). Every word comes from Rust (`repos_guide.view`, `otaq-view`'s `repos_guide.rs`).
import { useEffect, useRef, useState } from "react";

import type { OverlayProps } from "../../app/registry";
import { Button, Dialog, Radio } from "../../components";
import type { ReposGuideAnswer } from "../../generated/ReposGuideAnswer";
import type { ReposGuideAnswerId } from "../../generated/ReposGuideAnswerId";
import type { ReposGuideView } from "../../generated/ReposGuideView";
import { asRequestError } from "../../service";
import { pickFolder, request } from "../../tauri";
import { Icon } from "../../theme/Icon";

/** What the confirm button sends for the answer picked: the request and its params. */
export function answerRequest(
  project: string,
  answer: ReposGuideAnswerId,
  repo: string | null,
  folder: string | null,
): { method: string; params: Record<string, unknown> } | null {
  switch (answer) {
    case "make_home":
      return { method: "repos_guide.make", params: { project } };
    case "no_home":
      return { method: "repos_guide.no_home", params: { project } };
    case "own_home":
      if (folder !== null) return { method: "repos_guide.own", params: { project, path: folder } };
      if (repo !== null) return { method: "repos_guide.own", params: { project, repo } };
      return null;
  }
}

function AnswerBody({
  answer,
  repo,
  folder,
  onRepo,
  onFolder,
}: {
  answer: ReposGuideAnswer;
  repo: string | null;
  folder: string | null;
  onRepo: (id: string) => void;
  onFolder: (path: string) => void;
}) {
  return (
    <div className="repos-guide-answer-body">
      {answer.warning !== null && (
        <p className="repos-guide-warning" role="note">
          <Icon name="triangle-alert" size={13} />
          <span>{answer.warning}</span>
        </p>
      )}
      {answer.writes !== null && (
        <div className="repos-guide-writes" aria-label={answer.writes.heading}>
          <p className="repos-guide-writes-heading">{answer.writes.heading}</p>
          {answer.writes.files.map((file) => (
            <div key={file.label} className="repos-guide-file">
              <p className="repos-guide-file-label">{file.label}</p>
              <pre className="repos-guide-file-lines">{file.lines.join("\n")}</pre>
            </div>
          ))}
          <p className="repos-guide-writes-note">{answer.writes.note}</p>
        </div>
      )}
      {answer.choose_repo !== null && (
        <div className="repos-guide-own" role="radiogroup" aria-label={answer.choose_repo}>
          <p className="repos-guide-own-label">{answer.choose_repo}</p>
          {answer.repos.map((r) => (
            <Radio
              key={r.id}
              name="repos-guide-own"
              checked={folder === null && repo === r.id}
              label={
                <>
                  <span className="repos-guide-own-name">{r.name}</span>
                  <span className="repos-guide-own-folder">{r.folder}</span>
                </>
              }
              onChange={(on) => {
                if (on) onRepo(r.id);
              }}
            />
          ))}
          {answer.choose_folder !== null && (
            <div className="repos-guide-own-folder-pick">
              <Button
                label={answer.choose_folder}
                variant="secondary"
                icon="folder-open"
                compact
                onClick={() => {
                  void pickFolder(answer.picker_title ?? answer.choose_folder ?? "").then((path) => {
                    if (path !== null) onFolder(path);
                  });
                }}
              />
              {folder !== null && <span className="repos-guide-own-picked">{folder}</span>}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** The sheet for one view. */
export function ReposGuideSheet({ view, close }: { view: ReposGuideView; close: () => void }) {
  const [picked, setPicked] = useState<ReposGuideAnswerId | null>(null);
  const [repo, setRepo] = useState<string | null>(null);
  const [folder, setFolder] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const question = view.question;
  const answer = question?.answers.find((a) => a.id === picked) ?? null;
  const sent = answer === null ? null : answerRequest(view.project, answer.id, repo, folder);

  const confirm = () => {
    if (question === null) {
      close();
      return;
    }
    if (sent === null || busy) return;
    setBusy(true);
    request(sent.method, sent.params).then(
      () => {
        setBusy(false);
        close();
      },
      (e: unknown) => {
        setBusy(false);
        setProblem(asRequestError(e).message);
      },
    );
  };

  return (
    <Dialog
      title={view.title}
      width={560}
      hint="close"
      onCancel={close}
      onConfirm={confirm}
      footer={
        <>
          <span className="onboarding-spacer" />
          {question === null ? (
            <Button label={view.done} onClick={close} />
          ) : (
            <Button
              label={answer?.confirm ?? question.answers[0]?.confirm ?? view.done}
              disabled={sent === null}
              loading={busy}
              onClick={confirm}
            />
          )}
        </>
      }
    >
      <div className="repos-guide">
        {question !== null && (
          <section className="repos-guide-question" aria-label={question.heading}>
            <h3 className="repos-guide-heading">{question.heading}</h3>
            <p className="repos-guide-intro">{question.intro}</p>
            {question.not_offered !== null && (
              <p className="repos-guide-not-offered">{question.not_offered}</p>
            )}
            <div className="repos-guide-answers" role="radiogroup" aria-label={question.heading}>
              {question.answers.map((a) => (
                <div
                  key={a.id}
                  className="repos-guide-answer"
                  data-answer={a.id}
                  data-picked={a.id === picked || undefined}
                >
                  <Radio
                    name="repos-guide-answer"
                    checked={a.id === picked}
                    label={<span className="repos-guide-answer-title">{a.title}</span>}
                    onChange={(on) => {
                      if (on) {
                        setPicked(a.id);
                        setProblem(null);
                      }
                    }}
                  />
                  <p className="repos-guide-answer-text">{a.text}</p>
                  {a.id === picked && (
                    <AnswerBody
                      answer={a}
                      repo={repo}
                      folder={folder}
                      onRepo={(id) => {
                        setRepo(id);
                        setFolder(null);
                      }}
                      onFolder={setFolder}
                    />
                  )}
                  {a.id === picked && problem !== null && (
                    <p className="settings-problem" role="alert">
                      {problem}
                    </p>
                  )}
                </div>
              ))}
            </div>
          </section>
        )}
        {view.still_empty !== null && (
          <section className="repos-guide-empty" aria-label={view.still_empty.title}>
            <h3 className="repos-guide-empty-title">{view.still_empty.title}</h3>
            <ul>
              {view.still_empty.rows.map((row) => (
                <li key={row.repo}>
                  <strong>{row.name}</strong> {row.text}
                </li>
              ))}
            </ul>
            <p className="repos-guide-empty-note">{view.still_empty.note}</p>
          </section>
        )}
      </div>
    </Dialog>
  );
}

/** The overlay: asks for the sheet, and closes at once when there is nothing to show (one repo). */
export function ReposGuideOverlay({ params, close }: OverlayProps<"repos_guide">) {
  const [view, setView] = useState<ReposGuideView | null>(null);
  // The host passes a new `close` on each draw: the sheet is asked for once per project and opening.
  const closeRef = useRef(close);
  useEffect(() => {
    closeRef.current = close;
  });
  useEffect(() => {
    let live = true;
    request("repos_guide.view", { project: params.project, from: params.from }).then(
      (answer) => {
        if (!live) return;
        if (answer === null) closeRef.current();
        else setView(answer as ReposGuideView);
      },
      () => {
        if (live) closeRef.current();
      },
    );
    return () => {
      live = false;
    };
  }, [params.project, params.from]);
  if (view === null) return null;
  return <ReposGuideSheet view={view} close={close} />;
}
