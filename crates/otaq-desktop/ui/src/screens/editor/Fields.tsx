// The editor's form (UI-05, TKT-03, TKT-09, DEP-02, DEP-04; d0019, d0051, d0065, d0067; *08 · Ticket editor → Full
// form · filled, Validation · empty form, Row · base branch per ticket*): Title, Priority, What and why, Waits for (a
// new ticket only: an existing one's dependencies are Overview's, `screens/dependencies`), Start from and merge into.
// Text fields are the webview's own (selection, IME,
// undo); What and why is the Markdown editor with its toolbar (TKT-10; d0078 D5; *08 → b · Filled · edit mode,
// i · At max height, scrolled*). Used by the modal (new ticket, ⌘N) and the Ticket tab.
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";

import { Button, Field, Kbd, Popover, Segmented, Select, StageChoices, PLAIN_TEXT } from "../../components";
import type { DependencySearchRow } from "../../generated/DependencySearchRow";
import type { EditorForm } from "../../generated/EditorForm";
import type { EditorRefusal } from "../../generated/EditorRefusal";
import type { EditorView } from "../../generated/EditorView";
import type { MenuItem } from "../../generated/MenuItem";
import {
  ExpandButton,
  FullView,
  fullViewToolbar,
  MarkdownSurface,
  MarkdownToolbar,
  openingMode,
  rememberMode,
  SourceArea,
  SourceToggle,
  useFocusOnLeave,
  useFullView,
  useMarkdownEditor,
  useSourceMode,
} from "../../markdown";
import { request } from "../../tauri";
import { Icon } from "../../theme/Icon";
import { LinkedRow, PickerBody, useWaitSearch } from "../dependencies/Dependencies";
import { isSaveKey, refusalFor, SAVE_KEYS, shownPriority } from "./logic";

const ignore = () => undefined;

export function RefusalBox({ refusal }: { refusal: EditorRefusal | null }) {
  if (refusal === null) return null;
  return (
    <div className="editor-refusal" role="alert">
      <Icon name={refusal.icon} size={14} />
      <div>
        <p className="editor-refusal-title">{refusal.title}</p>
        <p className="editor-refusal-message">{refusal.message}</p>
      </div>
    </div>
  );
}

/**
 * "Stage choices" under Priority (AGM-09; *08 → Row · Stage choices (update AG §9)*): a select per stage the flow lets
 * tickets skip, each running as the flow says until Skip is picked (a ticket picks no model, UX-65); none on the
 * default flow. The picks stay in the
 * form and go with Create or Save (`form.choices`).
 */
function ChoicesField({
  view,
  form,
  onChange,
}: {
  view: EditorView;
  form: EditorForm;
  onChange: (form: EditorForm) => void;
}) {
  if (view.choices === null) return null;
  const picks = Object.fromEntries(form.choices.map((c) => [c.stage_id, c.choice]));
  return (
    <div className="editor-field">
      <StageChoices
        view={view.choices}
        look="form"
        picks={picks}
        onPick={(stage, choice) => {
          onChange({
            ...form,
            choices: [...form.choices.filter((c) => c.stage_id !== stage), { stage_id: stage, choice }],
          });
        }}
      />
    </div>
  );
}

/**
 * A new ticket's "Waits for": the tickets it will wait for, each with its ✕, and Add to search the project for one
 * (the same search as Overview's). The picked keys go with Create, which links them (`form.waits_for`); a link the
 * service refuses shows under the form, the ticket created.
 */
export function WaitsForField({
  view,
  form,
  onChange,
}: {
  view: EditorView;
  form: EditorForm;
  onChange: (form: EditorForm) => void;
}) {
  const add = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  // The titles of the picked tickets, as the search showed them.
  const [titles, setTitles] = useState<Readonly<Record<string, string>>>({});
  const rows = useWaitSearch(open, { mode: "new", project: view.project, picked: form.waits_for }, query);
  const close = useCallback(() => {
    setOpen(false);
    setQuery("");
  }, []);
  const field = view.waits_for;
  if (field === null) return null;
  const pick = (row: DependencySearchRow) => {
    setTitles((t) => ({ ...t, [row.key]: row.title }));
    onChange({ ...form, waits_for: [...form.waits_for, row.key] });
    close();
  };
  return (
    <div className="editor-field">
      <div className="editor-label">
        <span>{field.label}</span>
        <span className="editor-hint">{field.hint}</span>
        <span className="editor-spacer" />
        <button
          ref={add}
          type="button"
          className="overview-add"
          aria-expanded={open}
          onClick={() => {
            if (open) close();
            else setOpen(true);
          }}
        >
          <Icon name="plus" size={12} />
          {field.add}
        </button>
      </div>
      {form.waits_for.map((key) => (
        <LinkedRow
          key={key}
          row={{ key, title: titles[key] ?? "" }}
          remove={field.remove}
          opens={false}
          onRemove={() => {
            onChange({ ...form, waits_for: form.waits_for.filter((k) => k !== key) });
          }}
        />
      ))}
      {open && (
        <Popover label={field.add} anchor={add} align="end" onClose={close}>
          <PickerBody
            search={field.search}
            rule={null}
            query={query}
            onQuery={setQuery}
            rows={rows}
            refusal={null}
            onPick={pick}
          />
        </Popover>
      )}
    </div>
  );
}

/**
 * The base branch: one dropdown for a one-repo ticket; with several repos one per repo, each named and listing that
 * repo's branches, and a pick moves that repo's base alone (`repo_bases`).
 */
export function BaseSelect({
  view,
  form,
  onChange,
}: {
  view: EditorView;
  form: EditorForm;
  onChange: (f: EditorForm) => void;
}) {
  const repos = form.repo_bases ?? [];
  if (repos.length === 0) {
    return (
      <BranchSelect
        view={view}
        repo={null}
        label={view.texts.base}
        value={form.base_branch ?? ""}
        onPick={(id) => {
          onChange({ ...form, base_branch: id });
        }}
      />
    );
  }
  return (
    <div className="editor-repo-bases">
      {repos.map((r) => (
        <div key={r.repo} className="editor-repo-base">
          <span className="editor-repo-base-name">{r.name}</span>
          <BranchSelect
            view={view}
            repo={r.repo}
            label={`${view.texts.base} · ${r.name}`}
            value={r.base_branch}
            onPick={(id) => {
              onChange({
                ...form,
                repo_bases: repos.map((o) => (o.repo === r.repo ? { ...o, base_branch: id } : o)),
              });
            }}
          />
        </div>
      ))}
    </div>
  );
}

function BranchSelect({
  view,
  repo,
  label,
  value,
  onPick,
}: {
  view: EditorView;
  repo: string | null;
  label: string;
  value: string;
  onPick: (id: string) => void;
}) {
  const [items, setItems] = useState<readonly MenuItem[]>([]);
  const editable = view.base.kind === "editable";
  useEffect(() => {
    if (!editable) return;
    let live = true;
    const params = repo === null ? { project: view.project } : { project: view.project, repo };
    (request("editor.branches", params) as Promise<MenuItem[]>).then((list) => {
      if (live) setItems(list);
    }, ignore);
    return () => {
      live = false;
    };
  }, [editable, view.project, repo]);
  if (view.base.kind !== "editable") {
    return (
      <Select
        label={label}
        value={`${value} · ${view.base.text}`}
        icon="git-branch"
        mono
        trailing="lock"
        disabled
        items={[]}
        onChange={ignore}
      />
    );
  }
  const shown = items.find((i) => i.id === value)?.label ?? value;
  return (
    <Select
      label={label}
      value={shown}
      icon="git-branch"
      mono
      trailing="chevrons-up-down"
      search={view.texts.base_search}
      items={items.map((i) => ({ ...i, checked: !i.header && i.id === value }))}
      onChange={onPick}
    />
  );
}

/**
 * What and why: the description editor with its toolbar. The form keeps the stored string until the user edits the
 * text (the editor reports nothing for an untouched description), so an untouched open → Save stores it byte for
 * byte. The field grows up to its max height, then the text scrolls under the pinned toolbar (editor.css).
 *
 * The toolbar's "Markdown" toggle shows the raw source instead (d0078 D9): it opens in the mode last chosen, and a
 * switch is remembered for every editor (`editor.source_mode`). Switching alone never changes the form.
 *
 * Expand opens the same editor over the whole window (d0078 D11, `useFullView`): the instance and the toggle's mode
 * live here, so only where they're drawn changes, and text, caret, undo and mode carry over both ways. Cancel there
 * collapses and the form keeps the edits; Save collapses and saves the form.
 */
export function Description({
  view,
  body,
  title,
  onChange,
  onSave,
  caret,
  placeholder,
  name,
}: {
  view: EditorView;
  body: string;
  /** The ticket's title as typed, for the full view's header. */
  title: string;
  onChange: (body: string) => void;
  onSave: () => void;
  /**
   * Overview's click to edit (SHT-03): the caret goes to this position of the text once it shows (where the read view
   * was clicked; both are loaded from the same Markdown), and the text takes the keyboard.
   */
  caret?: number;
  /** The muted text while it is empty, when not the form's ("Type / for blocks"). */
  placeholder?: string;
  /** The field's name, when not the description's ("Plan", T-0540). */
  name?: string;
}) {
  const t = view.texts;
  const fieldName = name ?? t.body;
  const mode = useSourceMode(body, openingMode(view.source_mode));
  const editor = useMarkdownEditor({
    value: mode.editorValue,
    onChange,
    placeholder: placeholder ?? t.body_placeholder,
    label: fieldName,
    // ⌘↵ saves the form (`useFormKeys` on the form's root): the editor leaves it, or Tiptap would add a line break.
    onKeyDown: (e) => isSaveKey(e) || undefined,
  });
  useFocusOnLeave(editor, mode);
  const placed = useRef(false);
  useEffect(() => {
    if (caret === undefined || placed.current || mode.on) return;
    placed.current = true;
    const at = Math.min(Math.max(caret, 0), editor.state.doc.content.size);
    editor.chain().focus(at, { scrollIntoView: false }).run();
  }, [editor, caret, mode.on]);
  const full = useFullView();
  const expanded = full.slot !== null;
  // The caret goes where the text now shows, after each Expand and Collapse (the view moved, so the focus was lost).
  // A frame later, once the moved text has settled in its new place.
  const shownIn = useRef(expanded);
  useEffect(() => {
    if (shownIn.current === expanded) return;
    shownIn.current = expanded;
    const frame = requestAnimationFrame(() => {
      if (editor.isDestroyed) return;
      const source = editor.view.dom.closest(".md-editor")?.querySelector<HTMLElement>(".md-source");
      if (source) source.focus({ preventScroll: true });
      else editor.view.focus();
    });
    return () => {
      cancelAnimationFrame(frame);
    };
  }, [editor, expanded]);
  // The toolbar's hairline shadow once the text scrolls under it.
  const [scrolled, setScrolled] = useState(false);
  // The field's height while the text shows over the window, so the form behind keeps its layout.
  const [held, setHeld] = useState<number | undefined>(undefined);
  const wrapper = useRef<HTMLDivElement>(null);
  const toggle = (on: boolean) => {
    mode.toggle();
    setScrolled(false);
    rememberMode(on);
    request("editor.source_mode", { on }).catch(ignore);
  };
  const surface = (inView: boolean) => (
    <MarkdownSurface
      editor={editor}
      {...(inView ? { className: "md-fullview-field" } : {})}
      toolbar={
        inView
          ? fullViewToolbar(toolbarFor(false))
          : toolbarFor(
              <ExpandButton
                label={t.expand}
                onExpand={() => {
                  setHeld(wrapper.current?.offsetHeight);
                  full.expand();
                }}
              />,
            )
      }
      {...(mode.on
        ? {
            source: (
              <SourceArea value={body} label={fieldName} takeFocus={mode.switched} onChange={onChange} />
            ),
          }
        : {})}
    />
  );
  const toolbarFor = (expand: ReactNode) => (
    <MarkdownToolbar
      disabled={mode.on}
      expand={expand}
      sourceToggle={<SourceToggle on={mode.on} label={t.markdown} onChange={toggle} />}
    />
  );
  return (
    <>
      <div
        ref={wrapper}
        className="editor-description"
        data-scrolled={scrolled || undefined}
        style={expanded ? { height: held } : undefined}
        onScrollCapture={(e) => {
          const el = e.target as HTMLElement;
          if (el.classList.contains("md-content")) setScrolled(el.scrollTop > 0);
        }}
      >
        {!expanded && surface(false)}
      </div>
      {full.slot !== null && (
        <FullView
          slot={full.slot}
          ticketKey={view.key}
          name={fieldName}
          title={title}
          state={t.editing}
          collapseLabel={t.collapse}
          onCollapse={full.collapse}
          onSave={() => {
            full.collapse();
            onSave();
          }}
          editor={surface(true)}
          footer={
            <>
              <span className="dialog-hint">
                <Kbd keys={SAVE_KEYS} />
                <span>{t.save_word}</span>
                <Kbd keys="esc" />
                <span>{t.collapse_word}</span>
              </span>
              <Button variant="ghost" label={t.cancel} onClick={full.collapse} />
              <Button
                label={t.primary}
                onClick={() => {
                  full.collapse();
                  onSave();
                }}
              />
            </>
          }
        />
      )}
    </>
  );
}

export interface FieldsProps {
  view: EditorView;
  form: EditorForm;
  onChange: (form: EditorForm) => void;
  titleMissing: boolean;
  refusal: EditorRefusal | null;
  autoFocusTitle?: boolean;
  /** Saves the form: the full-window view's Save and ⌘↵ (T-0260). */
  onSave: () => void;
}

export function EditorFields({
  view,
  form,
  onChange,
  titleMissing,
  refusal,
  autoFocusTitle = false,
  onSave,
}: FieldsProps) {
  const t = view.texts;
  const priority = shownPriority(view, form);
  return (
    <div className="editor-fields">
      <Field label={t.title} error={titleMissing && form.title.trim() === "" ? t.title_required : null}>
        {(id) => (
          <input
            {...PLAIN_TEXT}
            id={id}
            className="text-input editor-title"
            value={form.title}
            placeholder={t.title_placeholder}
            aria-invalid={(titleMissing && form.title.trim() === "") || undefined}
            // The form opens to be typed in: the title gets the keyboard.
            // eslint-disable-next-line jsx-a11y/no-autofocus -- opened by the user's own ⌘N, Edit or ⇧↵
            autoFocus={autoFocusTitle}
            onChange={(e) => {
              onChange({ ...form, title: e.target.value });
            }}
          />
        )}
      </Field>
      <div className="editor-field">
        <div className="editor-label">
          <span>{t.priority}</span>
          <span className="editor-hint">{t.priority_hint}</span>
        </div>
        <Segmented
          label={t.priority}
          options={view.priorities.map((p) => `${p.view.short} ${p.view.word}`)}
          selected={Math.max(
            view.priorities.findIndex((p) => p.number === priority),
            0,
          )}
          onSelect={(i) => {
            const picked = view.priorities[i];
            if (picked) onChange({ ...form, priority: picked.number });
          }}
        />
      </div>
      <ChoicesField view={view} form={form} onChange={onChange} />
      <div className="editor-field">
        <div className="editor-label">
          <span>{t.body}</span>
          <span className="editor-hint">{t.body_hint}</span>
        </div>
        <Description
          view={view}
          body={form.body}
          title={form.title}
          onChange={(body) => {
            onChange({ ...form, body });
          }}
          onSave={onSave}
        />
      </div>
      <WaitsForField view={view} form={form} onChange={onChange} />
      <div className="editor-field">
        <div className="editor-label">
          <span>{t.base}</span>
          <span className="editor-hint">{t.base_hint}</span>
        </div>
        <BaseSelect view={view} form={form} onChange={onChange} />
        <RefusalBox refusal={refusalFor(refusal, "base")} />
      </div>
      <RefusalBox refusal={refusalFor(refusal, "form")} />
    </div>
  );
}
