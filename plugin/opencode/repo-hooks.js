// Each repo's own OpenCode plugins in a session started above several repos (tuq 139, several-repos piece 8).
//
// Started at a room's root, OpenCode loads none of a repo's `.opencode/plugins/`. This imports them in place (nothing
// is copied) and gives each a context whose `tool.hook` passes on only the calls meant for its repo: a call that names
// a file goes to the repo holding that file, and a call that names none (a shell command) to every repo. A repo
// plugin that throws in `execute.before` refuses the call, with its message, as it would started in its repo. They run
// inside OpenCode's process, so their `process.cwd()` stays the room's root (the probe's finding).
//
// Both plugin shapes run: OpenCode 2's (`export default { id, setup(ctx) }`, with `ctx.tool.hook`) and OpenCode 1's,
// which many repos still have (`export const X = async ({ directory, client, $ }) => ({ "tool.execute.before":
// async (input, output) => { … } })`, the arguments in `output.args`; opencode.ai/docs/build/plugins/migrate-v1).
// OpenCode 2 itself runs no OpenCode 1 plugin ("V1 plugin implementations do not run in V2"), and started at the
// room's root it loads no repo's `.opencode/plugins/` (above), so none of these runs twice. A file exporting one
// function under two names runs it once.
//
// The repos come from `otaq hook-dispatch --tool opencode --repos` once per session (the service's answer; nothing
// when the service isn't running, and none for a one-repo room). Only repos OpenCode may run (it keeps no folder
// trust) and never the home, whose plugins OpenCode loads itself because the session starts there.
import { spawn } from "node:child_process";
import { readdir } from "node:fs/promises";
import { isAbsolute, join, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";

// The hooks every tool call goes through; a repo plugin's other `tool.hook` names are added as they come.
const TOOL_HOOKS = ["execute.before", "execute.after"];
// How long a tool call waits for the repos' plugins to load before it goes on without them.
const LOAD_WAIT_MS = 10000;
// A repo's plugin folders, as OpenCode reads them in a project.
const PLUGIN_FOLDERS = [join(".opencode", "plugins"), join(".opencode", "plugin")];
const PLUGIN_FILE = /\.(m?js|ts)$/;
// The start of an OpenCode 1 plugin's tool hooks' names (`tool.execute.before`).
const CLASSIC_PREFIX = "tool.";

/** The session's repos, from Otaq's service; `[]` without one, or when anything goes wrong. */
export function askRepos() {
  return new Promise((done) => {
    let out = "";
    let child;
    try {
      child = spawn("otaq", ["hook-dispatch", "--tool", "opencode", "--repos"], {
        stdio: ["ignore", "pipe", "ignore"],
      });
    } catch {
      done([]);
      return;
    }
    child.stdout.on("data", (chunk) => (out += chunk));
    child.on("error", () => done([]));
    child.on("close", () => {
      try {
        done(JSON.parse(out).repos ?? []);
      } catch {
        done([]);
      }
    });
  });
}

/** The files a tool call names: its input's path, or the files of a patch. */
export function touchedFiles(call) {
  const input = call?.input ?? call?.args ?? {};
  const files = [];
  for (const key of ["path", "filePath", "file_path"]) {
    if (typeof input[key] === "string" && input[key].trim()) files.push(input[key]);
  }
  for (const key of ["patchText", "patch", "command"]) {
    const text = input[key];
    if (typeof text !== "string" || !text.includes("*** Begin Patch")) continue;
    for (const line of text.split("\n")) {
      const m = /^\*\*\* (?:Add|Update|Delete) File: (.+)$|^\*\*\* Move to: (.+)$/.exec(line.replace(/\r$/, ""));
      if (m) files.push((m[1] ?? m[2]).trim());
    }
  }
  return files;
}

const comparable = (p) => (process.platform === "win32" ? p.replace(/\//g, "\\").toLowerCase() : p);

/** The repo holding `file`: the deepest repo folder it is in. */
export function repoOf(repos, file) {
  const f = comparable(resolve(file));
  let best;
  for (const repo of repos) {
    const folder = comparable(resolve(repo.folder));
    const inside = f === folder || f.startsWith(folder.endsWith(sep) ? folder : folder + sep);
    if (inside && (!best || folder.length > comparable(resolve(best.folder)).length)) best = repo;
  }
  return best;
}

/** Whether a call goes to `repo`'s plugins: one of its files, or a call that names no file. */
export function reaches(allRepos, repo, call, base) {
  const files = touchedFiles(call);
  if (files.length === 0) return true;
  return files.some((f) => repoOf(allRepos, isAbsolute(f) ? f : resolve(base, f)) === repo);
}

async function pluginFiles(folder) {
  const found = [];
  for (const sub of PLUGIN_FOLDERS) {
    let names = [];
    try {
      names = await readdir(join(folder, sub));
    } catch {
      continue;
    }
    for (const name of names.sort()) if (PLUGIN_FILE.test(name)) found.push(join(folder, sub, name));
  }
  return found;
}

/**
 * The plugins a repo's plugin file holds, each once: `{ setup }` for OpenCode 2's shape (a default export, or the
 * module itself, with `setup(ctx)`), `{ classic }` for OpenCode 1's (every exported function, default or named, that
 * takes the context and returns its hooks; a default export's `server`). A default export with both `setup` and
 * `server` (a package for both versions) is OpenCode 2's: only `setup` runs.
 */
export function pluginsOf(mod) {
  if (!mod || (typeof mod !== "object" && typeof mod !== "function")) return [];
  if (typeof mod.default?.setup !== "function" && typeof mod.setup === "function") {
    return [{ setup: (ctx) => mod.setup(ctx) }];
  }
  const out = [];
  const seen = new Set();
  const add = (value) => {
    if (!value || seen.has(value)) return;
    seen.add(value);
    if (typeof value.setup === "function") out.push({ setup: (ctx) => value.setup(ctx) });
    else if (typeof value === "function") out.push({ classic: value });
    else if (typeof value.server === "function") out.push({ classic: (ctx) => value.server(ctx) });
  };
  add(mod.default);
  for (const [name, value] of Object.entries(mod)) if (name !== "default") add(value);
  return out;
}

/**
 * An OpenCode 1 plugin's context (`{ project, client, $, directory, worktree, … }`) from the repo's scoped one: its
 * `directory` and `worktree` are the repo's folder, as if OpenCode had started there; the rest is OpenCode's own.
 */
function classicContext(ctx, repo) {
  return new Proxy(ctx, {
    get: (target, prop) => (prop === "directory" || prop === "worktree" ? repo.folder : Reflect.get(target, prop)),
  });
}

/**
 * An OpenCode 1 `tool.execute.before` / `tool.execute.after` hook, `(input, output)`, called from OpenCode 2's one
 * event: `input` is `{ tool, sessionID, callID }` and `output.args` the call's arguments (the event's own `input`,
 * so a hook that changes them changes the call), with the result's `title`, `output` and `metadata` after it.
 */
export function classicHook(name, fn) {
  return (event = {}) => {
    const input = { tool: event.tool, sessionID: event.sessionID, callID: event.callID };
    const output = { args: event.input ?? event.args ?? {} };
    if (name === "execute.after") {
      output.title = event.title;
      output.output = event.output ?? event.result;
      output.metadata = event.metadata;
    }
    return fn(input, output);
  };
}

const wait = (promise, ms) => Promise.race([promise, new Promise((r) => setTimeout(r, ms).unref?.())]);

/**
 * Loads the repos' plugins with scoped contexts and routes OpenCode's tool hooks to them. Registers Otaq's own hooks at
 * once (OpenCode waits for every plugin's setup); the loading runs on its own. The promise ends when it is done.
 */
export function repoHooks(ctx, options = {}) {
  const ask = options.ask ?? askRepos;
  const load = options.importer ?? ((file) => import(pathToFileURL(file).href));
  const base = options.base ?? process.cwd();
  if (typeof ctx?.tool?.hook !== "function") return Promise.resolve();
  const table = new Map();
  let all = [];
  const register = (name) => {
    if (table.has(name)) return;
    table.set(name, []);
    ctx.tool.hook(name, async (...args) => {
      await wait(ready, LOAD_WAIT_MS);
      for (const { repo, fn } of table.get(name)) {
        // A throw refuses the call, with the repo plugin's own message.
        if (reaches(all, repo, args[0], base)) await fn(...args);
      }
    });
  };
  const scoped = (repo) => {
    const bound = (target, value) => (typeof value === "function" ? value.bind(target) : value);
    const tool = new Proxy(ctx.tool, {
      get: (target, prop) =>
        prop === "hook"
          ? (name, fn) => {
              register(name);
              table.get(name).push({ repo, fn });
            }
          : bound(target, Reflect.get(target, prop)),
    });
    return new Proxy(ctx, {
      get: (target, prop) => (prop === "tool" ? tool : bound(target, Reflect.get(target, prop))),
    });
  };
  // An OpenCode 1 plugin's returned hooks: its `tool.*` ones (`tool.execute.before` is `execute.before`), scoped to
  // its repo like an OpenCode 2 plugin's. Its other hooks have no tool call to scope by and are left out.
  const addClassic = (repo, hooks) => {
    if (!hooks || typeof hooks !== "object") return;
    for (const [key, fn] of Object.entries(hooks)) {
      if (!key.startsWith(CLASSIC_PREFIX) || typeof fn !== "function") continue;
      const name = key.slice(CLASSIC_PREFIX.length);
      register(name);
      table.get(name).push({ repo, fn: classicHook(name, fn) });
    }
  };
  for (const name of TOOL_HOOKS) register(name);
  const ready = (async () => {
    const repos = (await ask()).filter((r) => r && r.folder);
    all = repos;
    for (const repo of repos.filter((r) => !r.home && r.trusted)) {
      for (const file of await pluginFiles(repo.folder)) {
        let mod;
        try {
          mod = await load(file);
        } catch {
          // A repo plugin that doesn't load is left out; the session goes on.
          continue;
        }
        for (const plugin of pluginsOf(mod)) {
          try {
            if (plugin.setup) await plugin.setup(scoped(repo));
            else addClassic(repo, await plugin.classic(classicContext(scoped(repo), repo)));
          } catch {
            // A repo plugin whose setup throws is left out; the session goes on.
          }
        }
      }
    }
  })().catch(() => {});
  return ready;
}
