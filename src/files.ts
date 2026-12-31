import { invoke } from "@tauri-apps/api/core";
import { basename, join as joinLocal } from "@tauri-apps/api/path";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as pick, save } from "@tauri-apps/plugin-dialog";
import { $, ask, menu } from "./dom";
import { edit } from "./edit";
import { errorText, t } from "./i18n";
import { icon } from "./icons";
import { mobile } from "./platform";
import { size, transfer } from "./transfers";

interface Entry {
  name: string;
  dir: boolean;
  link: boolean;
  size: number;
  usable: boolean;
}

const panel = $("files");
const list = $("files-list");
const pathBox = $<HTMLInputElement>("files-path");
const toggle = $<HTMLButtonElement>("toggle-files");
const following = $<HTMLInputElement>("files-follow");
const order = new Intl.Collator(undefined, { numeric: true });
const places = new Map<number, string>();
/** Where the shell of each session was last seen. */
const shells = new Map<number, string>();
/** Failed attempts to find the shell. A few are allowed, because it may still be starting. */
const misses = new Map<number, number>();
const ENOUGH = 3;
// On a phone the panel covers the terminal, so it only opens on request.
let wanted = !mobile && localStorage.getItem("files") !== "hidden";
const sidebar = $("sidebar");
/** On the left the files share one column with the saved sessions, and one of the two is on show. */
let left = !mobile && localStorage.getItem("files-side") !== "right";
/** The panels that take turns in the left column. */
const sides = { sessions: "sidebar", tools: "tools-panel", macros: "macros-panel", files: "files" };
type Side = keyof typeof sides;
/** The one chosen last. A new session brings its files up again. */
let side: Side = left ? "files" : "sessions";
/** Without files to show on the left, the sessions take their place. */
const shownSide = (): Side => (side === "files" && (!left || id === undefined) ? "sessions" : side);
const met = new Set<number>();
const columnOpen = () => localStorage.getItem("sidebar") !== "hidden";
/** The SSH session on show, and the folder listed for it once known. */
let id: number | undefined;
let path = "";
let turn = 0;

function say(text: string, error = false): void {
  $("files-note").textContent = text;
  $("files-note").classList.toggle("error", error);
}

const join = (name: string, folder = path) => (folder.endsWith("/") ? folder : `${folder}/`) + name;

/** A quiet open leaves the current folder on show if the new one cannot be listed. */
async function open(target: string, quiet = false): Promise<void> {
  if (id === undefined) return;
  const from = id;
  const mine = ++turn;
  if (!path) say(t("Loading files"));
  panel.setAttribute("aria-busy", "true");
  try {
    const found = await invoke<{ path: string; entries: Entry[] }>("list_files", { id: from, path: target });
    // Another folder or session was chosen while this one loaded.
    if (mine !== turn) return;
    path = found.path;
    places.set(from, path);
    say(found.entries.length ? "" : t("This folder is empty."));
    found.entries.sort((a, b) => Number(b.dir) - Number(a.dir) || order.compare(a.name, b.name));
    list.replaceChildren(...found.entries.map(row));
  } catch (error) {
    if (mine !== turn) return;
    if (quiet && !path) return open("");
    if (!quiet) say(errorText(error), true);
  }
  panel.removeAttribute("aria-busy");
  pathBox.value = path;
}

/** Runs a change, then lists the folder again if it is still on show. */
async function change(command: string, args: Record<string, unknown>): Promise<void> {
  const from = id;
  const where = path;
  let failure: unknown;
  try {
    await invoke(command, { id: from, ...args });
  } catch (error) {
    failure = error;
  }
  if (id !== from || path !== where) return;
  await open(where);
  if (failure !== undefined && id === from) say(errorText(failure), true);
}

async function editFile(name: string): Promise<void> {
  if (id === undefined) return;
  const from = id;
  const where = path;
  const here = () => id === from && path === where;
  try {
    await edit(from, join(name), () => {
      if (here()) void open(where);
    });
  } catch (error) {
    if (here()) say(errorText(error), true);
  }
}

async function rename(name: string): Promise<void> {
  const from = join(name);
  const to = await ask(t("Rename {}", name), t("Rename"), name);
  if (to && to !== name) await change("rename_file", { from, to: from.slice(0, -name.length) + to });
}

async function remove({ name, dir, link }: Entry): Promise<void> {
  const target = join(name);
  const question = dir && !link ? "Delete {} and everything in it? This cannot be undone." : "Delete {}? This cannot be undone.";
  if ((await ask(t(question, target), t("Delete"))) !== undefined) {
    await change("remove_file", { path: target });
  }
}

async function download({ name, dir }: Entry): Promise<void> {
  const from = id;
  const remote = join(name);
  const safe = name.replace(/[<>:"\\|?*]/g, "_");
  if (dir) {
    const parent = await pick({ directory: true, title: t("Download {} into", name) });
    if (parent && from !== undefined) await transfer(from, false, await joinLocal(parent, safe), remote, false);
    return;
  }
  // The system dialog already asks before it replaces a file.
  const local = await save({ defaultPath: safe });
  if (local && from !== undefined) await transfer(from, false, local, remote, true);
}

async function upload(files: string[]): Promise<void> {
  const from = id;
  const where = path;
  if (from === undefined || !where) return;
  for (const local of files) await transfer(from, true, local, join(await basename(local), where), false);
  if (id === from && path === where) await open(where);
}

function row(entry: Entry): HTMLButtonElement {
  const el = document.createElement("button");
  const name = document.createElement("span");
  el.type = "button";
  el.className = entry.dir ? "file dir" : "file";
  el.title = entry.usable ? entry.name : `${entry.name}\n${t("This name is not valid UTF-8, so it cannot be used here.")}`;
  el.disabled = !entry.usable;
  name.className = "name";
  name.textContent = entry.dir ? `${entry.name}/` : entry.name;
  el.append(name);
  if (!entry.dir) {
    const bytes = document.createElement("span");
    bytes.className = "size";
    bytes.textContent = size(entry.size);
    el.append(bytes);
  }
  // Placed first by the style sheet.
  el.append(icon(entry.dir ? "folder" : "file"));
  const actions = (x: number, y: number) => menu(x, y, [
    ...(entry.dir ? [] : [[t("Edit"), () => void editFile(entry.name)] as [string, () => void]]),
    [t("Download"), () => void download(entry)],
    [t("Rename"), () => void rename(entry.name)],
    [t("Delete"), () => void remove(entry)],
  ]);
  el.onclick = () => {
    if (entry.dir) return void open(join(entry.name));
    const box = el.getBoundingClientRect();
    actions(box.left + 12, box.bottom);
  };
  el.ondblclick = () => {
    if (entry.dir) return;
    // Each click opened a menu. The first one is closed but may not be removed yet.
    document.querySelector<HTMLElement>(".menu:popover-open")?.hidePopover();
    void editFile(entry.name);
  };
  el.oncontextmenu = (e) => {
    e.preventDefault();
    actions(e.clientX, e.clientY);
  };
  return el;
}

function show(): void {
  const shown = columnOpen();
  const now = shownSide();
  const visible = id !== undefined && (left ? shown && now === "files" : wanted);
  if (!mobile) {
    for (const name of Object.keys(sides) as Side[]) {
      const chosen = shown && name === now;
      if (name !== "files") $(sides[name]).hidden = !chosen;
      $(`side-${name}`).setAttribute("aria-pressed", String(chosen));
    }
    $("toggle-sidebar").setAttribute("aria-pressed", String(!sidebar.hidden));
    $("side-tabs").hidden = false;
    $("side-files").hidden = !left;
    $<HTMLButtonElement>("side-files").disabled = id === undefined;
    const sizer = $("sidebar-sizer");
    const host = $(sides[now]);
    if (sizer.parentElement !== host) host.append(sizer);
  }
  toggle.disabled = id === undefined;
  toggle.setAttribute("aria-pressed", String(visible));
  panel.hidden = !visible;
  // A hidden panel costs the server nothing.
  if (!visible) return;
  if (!path) void open(places.get(id!) ?? "", places.has(id!));
  void locate(id!);
}

/** Goes where the shell went. A folder chosen by hand stays until the shell moves again. */
function moved(session: number, folder: string): void {
  if (shells.get(session) === folder) return;
  shells.set(session, folder);
  if (!following.checked) return;
  if (session !== id || panel.hidden) {
    places.set(session, folder);
    if (session === id) path = "";
  } else if (folder !== path) void open(folder, true);
}

/** The shell named its folder itself, so there is no need to ask the server. */
export function reported(session: number, folder: string): void {
  misses.set(session, ENOUGH);
  moved(session, folder);
}

/** Asks the server where the shell is. False while another program has the terminal. */
export async function locate(session: number): Promise<boolean> {
  if (session !== id || panel.hidden || !following.checked) return true;
  const missed = misses.get(session) ?? 0;
  if (missed >= ENOUGH) return true;
  try {
    const folder = await invoke<string | null>("shell_dir", { id: session });
    if (folder === null) return false;
    if (misses.get(session) !== ENOUGH) moved(session, folder);
  } catch {
    misses.set(session, Math.max(missed + 1, misses.get(session) ?? 0));
  }
  return true;
}

/** Points the panel at a connected SSH session, or at nothing. */
export function follow(next: number | undefined): void {
  if (next === id) return;
  id = next;
  if (next !== undefined && !met.has(next)) {
    met.add(next);
    if (left) side = "files";
  }
  panel.removeAttribute("aria-busy");
  path = "";
  turn++;
  pathBox.value = "";
  say("");
  list.replaceChildren();
  show();
}

/** Brings up one panel in the left column, or closes the column. */
function showSide(next: Side, open = true): void {
  if (open) side = next;
  localStorage.setItem("sidebar", open ? "shown" : "hidden");
  show();
}

/** Handles the sessions button where the panels share a column. False on phones. */
export function toggleShared(): boolean {
  if (!mobile) showSide("sessions", !!sidebar.hidden);
  return !mobile;
}

export function moveFiles(): void {
  left = !left;
  wanted = true;
  localStorage.setItem("files-side", left ? "left" : "right");
  localStorage.setItem("files", "shown");
  document.documentElement.classList.toggle("files-left", left);
  if (left) return showSide("files");
  if (side === "files") side = "sessions";
  show();
}

export function toggleFiles(): void {
  if (id === undefined) return;
  if (left) return showSide("files", !!panel.hidden);
  wanted = !wanted;
  localStorage.setItem("files", wanted ? "shown" : "hidden");
  show();
}

toggle.onclick = toggleFiles;
for (const name of Object.keys(sides) as Side[]) {
  // The tab of the open panel closes it.
  $(`side-${name}`).onclick = () => showSide(name, !columnOpen() || shownSide() !== name);
}
$("files-side").onclick = moveFiles;
if (mobile) $("files-side").hidden = true;
document.documentElement.classList.toggle("files-left", left);
if (!mobile) show();
following.checked = localStorage.getItem("files-follow") !== "off";
following.onchange = async () => {
  localStorage.setItem("files-follow", following.checked ? "on" : "off");
  const session = id;
  if (!following.checked || session === undefined) return;
  const last = shells.get(session);
  shells.delete(session);
  misses.delete(session);
  await locate(session);
  if (last && !shells.has(session)) moved(session, last);
};
$("files-refresh").onclick = () => void open(path);
document.addEventListener("language", () => {
  if (path) void open(path);
});
$("files-up").onclick = () => void open(path.replace(/\/[^/]*\/?$/, "") || "/");
async function pickUpload(directory: boolean): Promise<void> {
  const from = id;
  const where = path;
  const chosen = await pick({ multiple: true, directory });
  if (chosen && id === from && path === where) await upload(chosen);
}
$("files-upload").onclick = () => void pickUpload(false);
$("files-upload-folder").onclick = () => void pickUpload(true);
void getCurrentWebview().onDragDropEvent(({ payload }) => {
  let inside = false;
  if (payload.type !== "leave" && !panel.hidden && !document.querySelector("dialog[open]")) {
    const box = panel.getBoundingClientRect();
    const x = payload.position.x / devicePixelRatio;
    const y = payload.position.y / devicePixelRatio;
    inside = x >= box.left && x < box.right && y >= box.top && y < box.bottom;
  }
  panel.classList.toggle("drop", inside && payload.type !== "drop");
  if (inside && payload.type === "drop") void upload(payload.paths);
});
$("files-mkdir").onclick = async () => {
  if (!path) return;
  const from = id;
  const where = path;
  const name = await ask(t("New folder"), t("Create"), "");
  if (name && id === from && path === where) await change("make_dir", { path: join(name) });
};
pathBox.onkeydown = (e) => {
  if (e.key === "Enter") void open(pathBox.value.trim());
};
show();
