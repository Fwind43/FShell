import { invoke } from "@tauri-apps/api/core";
import { $, ask, button, menu } from "./dom";
import { toggleShared } from "./files";
import { errorText, t } from "./i18n";
import { icon } from "./icons";
import { importSessions } from "./moba";
import { openPanes, Tab } from "./panes";
import { mobile } from "./platform";
import type { Jump, SerialOptions } from "./session";

interface Profile {
  id: string;
  name: string;
  group: string;
  host: string;
  port: number;
  user: string;
  keyPath: string | null;
  x11: boolean;
  hasPassword: boolean;
  hasPassphrase: boolean;
  serial: SerialOptions | null;
  telnet: boolean;
  rdp: boolean;
  vnc: boolean;
  forwards: unknown[];
  jumps: Jump[];
}

const list = $("profiles");
const filter = $<HTMLInputElement>("filter");
const dialog = $<HTMLDialogElement>("editor");
const form = dialog.querySelector("form")!;
const field = (name: string) => form.elements.namedItem(name) as HTMLInputElement;
const folded = new Set<string>();
let profiles: Profile[] = [];
let editing: Profile | undefined;
/** What the editor was filled from, also when that makes a copy. */
let source: Profile | undefined;

const address = ({ serial, telnet, rdp, vnc, user, host, port }: Profile) =>
  serial
    ? `${serial.path} ${serial.baud}`
    : `${telnet ? "telnet " : rdp ? "rdp " : vnc ? "vnc " : ""}${!telnet && user ? `${user}@` : ""}${host}:${port}`;

async function connect(profile: Profile): Promise<void> {
  const { id, name, host, port, keyPath, x11, serial, telnet, rdp, vnc, jumps } = profile;
  if (serial) return void new Tab({ kind: "serial", options: serial }, name);
  if (telnet) return void new Tab({ kind: "telnet", options: { host, port } }, name);
  // VNC signs in with a password alone, so there is no user to ask for.
  if (vnc) return void new Tab({ kind: "desktop", options: { vnc, host, port, user: "", jumps }, profile: id }, name);
  // Imported sessions may lack the user. It is kept for the next time.
  const user = profile.user || (await ask(t("User name on {}", host), t("Connect"), ""))?.trim();
  if (!user) return;
  if (!profile.user) {
    try {
      await invoke("save_profile", { profile: { ...profile, user }, password: null });
    } catch (error) {
      console.error(error);
    }
    void refresh();
  }
  if (rdp) return void new Tab({ kind: "desktop", options: { vnc, host, port, user, jumps }, profile: id }, name);
  new Tab({ kind: "ssh", options: { host, port, user, keyPath: keyPath ?? undefined, x11, jumps }, profile: id }, name);
}

export const savedSessions = () =>
  profiles.map((profile) => ({ name: t("Connect to {}", profile.name), detail: address(profile), run: () => connect(profile) }));
export const newSession = () => edit();

function note(text: string, ...actions: HTMLElement[]): void {
  const p = document.createElement("p");
  p.textContent = text;
  list.replaceChildren(p, ...actions);
}

/** Marks the rows whose session is connected in some pane. */
function mark(): void {
  const live = openPanes().filter((pane) => pane.state === "connected").map((pane) => pane.target);
  for (const profile of profiles) {
    const el = list.querySelector<HTMLElement>(`.profile[data-id="${CSS.escape(profile.id)}"]`);
    if (!el) continue;
    const on = live.some((target) => {
      if (target.kind === "ssh" || target.kind === "desktop") return target.profile === profile.id;
      if (target.kind === "serial") return target.options.path === profile.serial?.path;
      return target.kind === "telnet" && profile.telnet && target.options.host === profile.host && target.options.port === profile.port;
    });
    el.classList.toggle("live", on);
    (el.firstElementChild as HTMLElement).title = address(profile) + (on ? `\n${t("Connected")}` : "");
  }
}
document.addEventListener("sessions", mark);
document.addEventListener("profiles", () => void refresh());
document.addEventListener("language", render);

export async function refresh(): Promise<void> {
  try {
    profiles = await invoke<Profile[]>("list_profiles");
    render();
  } catch (error) {
    note(errorText(error));
  }
}

function render(): void {
  const words = filter.value.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = profiles
    .filter((p) => {
      const text = `${p.name} ${p.group} ${address(p)}`.toLowerCase();
      return words.every((word) => text.includes(word));
    })
    .sort((a, b) => Number(!a.group) - Number(!b.group) || a.group.localeCompare(b.group) || a.name.localeCompare(b.name, undefined, { numeric: true }));
  if (!profiles.length) return note(t("No saved sessions yet."), button(t("New session"), () => edit()), button(t("Import from MobaXterm"), importSessions));
  if (!shown.length) {
    const clear = button(t("Clear search"), () => {
      filter.value = "";
      render();
      filter.focus();
    });
    return note(t("No matching sessions."), clear);
  }
  const groups = new Map<string, HTMLElement[]>();
  for (const profile of shown) groups.set(profile.group, [...(groups.get(profile.group) ?? []), row(profile)]);
  list.replaceChildren(...[...groups].flatMap(([name, rows]) => (name ? [folder(name, rows)] : rows)));
  mark();
}

function folder(name: string, rows: HTMLElement[]): HTMLElement {
  const box = document.createElement("details");
  const summary = document.createElement("summary");
  const label = document.createElement("span");
  label.textContent = name;
  // Drawn by the style sheet, so the folder is still named after the group alone.
  summary.dataset.count = String(rows.length);
  summary.append(icon("chevron"), icon("folder"), label);
  box.open = filter.value !== "" || !folded.has(name);
  summary.onclick = () => (box.open ? folded.add(name) : folded.delete(name));
  box.append(summary, ...rows);
  return box;
}

function row(profile: Profile): HTMLElement {
  const el = document.createElement("div");
  el.className = "profile";
  const open = button(profile.name, () => connect(profile));
  // A double click is one request, not two sessions.
  open.onclick = (e) => {
    if (e.detail < 2) connect(profile);
  };
  open.title = address(profile);
  open.prepend(icon(profile.serial ? "serial" : profile.rdp || profile.vnc ? "desktop" : "server"));
  el.dataset.id = profile.id;
  const actions = (x: number, y: number) =>
    menu(x, y, [
      [t("Connect"), () => connect(profile)],
      [t("Edit"), () => edit(profile)],
      [t("Duplicate"), () => edit({ ...profile, name: t("{} copy", profile.name), hasPassword: false, hasPassphrase: false }, true)],
      [t("Delete"), () => menu(x, y, [[t("Delete {}", profile.name), () => void remove(profile)], [t("Keep"), () => {}]])],
    ]);
  const more = button("⋯", () => {
    const r = more.getBoundingClientRect();
    actions(r.left, r.bottom);
  });
  more.className = "more";
  more.setAttribute("aria-label", t("Actions for {}", profile.name));
  el.oncontextmenu = (e) => {
    e.preventDefault();
    actions(e.clientX, e.clientY);
  };
  el.append(open, more);
  return el;
}

async function remove(profile: Profile): Promise<void> {
  try {
    await invoke("delete_profile", { id: profile.id });
    await refresh();
  } catch (error) {
    note(errorText(error));
  }
}

/** One row per jump host, in the order the connection passes them. */
function addJump(jump?: Jump): HTMLInputElement {
  const row = document.createElement("div");
  row.className = "jump";
  const input = (label: string, key: string, value: string) => {
    const box = document.createElement("label");
    const el = document.createElement("input");
    el.dataset.key = key;
    el.value = value;
    box.append(`${t(label)} `, el);
    return box;
  };
  const pair = (...parts: HTMLElement[]) => {
    const box = document.createElement("div");
    box.className = "pair";
    box.append(...parts);
    return box;
  };
  const host = input("Jump host", "host", jump?.host ?? "");
  const port = input("Port", "port", String(jump?.port ?? 22));
  const user = input("Jump user", "user", jump?.user ?? "");
  const key = input("Jump key path", "keyPath", jump?.keyPath ?? "");
  const first = host.querySelector("input")!;
  first.required = true;
  first.pattern = "[^\\s@]+";
  first.title = t("Host name or address, without the user");
  Object.assign(port.querySelector("input")!, { type: "number", min: "1", max: "65535", required: true });
  user.querySelector("input")!.placeholder = t("Same as the session");
  const remove = document.createElement("button");
  remove.type = "button";
  remove.textContent = t("Remove jump host");
  remove.onclick = () => row.remove();
  row.append(pair(host, port), user, key, remove);
  $("jumps").append(row);
  return first;
}

const readJumps = (): Jump[] =>
  [...$("jumps").children].map((row) => {
    const text = (key: string) => row.querySelector<HTMLInputElement>(`[data-key="${key}"]`)!.value.trim();
    return {
      host: text("host").replace(/^\[(.*)\]$/, "$1"),
      port: Number(text("port")),
      user: text("user"),
      keyPath: text("keyPath") || null,
      hasPassword: false,
      hasPassphrase: false,
    };
  });

$("add-jump").onclick = () => addJump().focus();

function edit(profile?: Profile, copy = false): void {
  form.reset();
  $("jumps").replaceChildren();
  for (const jump of profile?.jumps ?? []) addJump(jump);
  editing = copy ? undefined : profile;
  source = profile;
  $("editor-error").textContent = "";
  $("editor-title").textContent = t(editing ? "Edit session" : "New session");
  if (profile) {
    for (const name of ["name", "group", "host", "user"] as const) field(name).value = profile[name];
    if (profile.serial) {
      field("protocol").value = "serial";
      for (const [name, value] of Object.entries(profile.serial)) field(name).value = String(value);
    } else {
      if (profile.telnet) field("protocol").value = "telnet";
      if (profile.rdp) field("protocol").value = "rdp";
  if (profile.vnc) field("protocol").value = "vnc";
      field("port").value = String(profile.port);
    }
    field("keyPath").value = profile.keyPath ?? "";
    field("x11").checked = profile.x11;
  }
  field("password").placeholder = t(editing?.hasPassword ? "Saved. Leave empty to keep it" : "Optional, asked when needed");
  const holders = editing ? [editing, ...editing.jumps] : [];
  $("forget-password").hidden = !holders.some((h) => h.hasPassword || h.hasPassphrase);
  const names = [...new Set(profiles.map((p) => p.group).filter(Boolean))];
  $("groups").replaceChildren(...names.map((name) => new Option(name)));
  dialog.showModal();
  showProtocol();
}

/** Disabled fields are skipped by form validation. */
function showProtocol(): void {
  const protocol = field("protocol").value;
  const serial = protocol === "serial";
  const rdp = protocol === "rdp";
  const vnc = protocol === "vnc";
  const shown = [
    ["host-fields", !serial],
    ["ssh-fields", protocol === "ssh" || rdp || vnc],
    ["vnc-fields", vnc],
    ["telnet-fields", protocol === "telnet"],
    ["serial-fields", serial],
  ] as const;
  for (const [id, on] of shown) {
    const fields = $<HTMLFieldSetElement>(id);
    fields.disabled = fields.hidden = !on;
  }
  $("key-field").hidden = $("x11-field").hidden = rdp || vnc;
  // VNC knows only a password.
  field("user").closest("label")!.hidden = field("user").disabled = vnc;
  // Connecting asks for it.
  field("user").required = !rdp;
  field("name").placeholder = serial ? t("Serial port") : protocol === "telnet" || vnc ? t("Host") : "user@host";
  field(serial ? "path" : "host").focus();
  if (!serial) return;
  invoke<string[]>("list_serial_ports").then(
    (ports) => $("serial-ports").replaceChildren(...ports.map((port) => new Option(port))),
    (error) => ($("editor-error").textContent = errorText(error)),
  );
}

// The usual port follows the protocol, one typed by hand stays.
field("protocol").addEventListener("change", () => {
  const port = field("port");
  const usual: Record<string, string> = { ssh: "22", telnet: "23", rdp: "3389", vnc: "5900" };
  const next = usual[field("protocol").value];
  if (next && Object.values(usual).includes(port.value)) port.value = next;
});

form.onsubmit = async (e) => {
  e.preventDefault();
  const text = (name: string) => field(name).value.trim();
  const host = text("host").replace(/^\[(.*)\]$/, "$1");
  const serial = field("protocol").value !== "serial" ? null : {
    path: text("path"),
    baud: Number(text("baud")),
    dataBits: Number(text("dataBits")),
    stopBits: Number(text("stopBits")),
    parity: text("parity"),
    flow: text("flow"),
  };
  const telnet = field("protocol").value === "telnet";
  const rdp = field("protocol").value === "rdp";
  const vnc = field("protocol").value === "vnc";
  const ssh = !serial && !telnet && !rdp && !vnc;
  const profile: Profile = {
    id: editing?.id ?? crypto.randomUUID(),
    name: text("name") || (serial ? serial.path : telnet || vnc || !text("user") ? host : `${text("user")}@${host}`),
    group: text("group"),
    host: serial ? "" : host,
    port: serial ? 0 : Number(text("port")),
    user: ssh || rdp ? text("user") : "",
    keyPath: (ssh && text("keyPath")) || null,
    x11: ssh && field("x11").checked,
    hasPassword: false,
    hasPassphrase: false,
    serial,
    telnet,
    rdp,
    vnc,
    forwards: source?.forwards ?? [],
    jumps: ssh || rdp || vnc ? readJumps() : [],
  };
  const password = !(ssh || rdp || vnc) || field("forget").checked ? "" : field("password").value || null;
  try {
    await invoke("save_profile", { profile, password });
  } catch (error) {
    $("editor-error").textContent = errorText(error);
    return;
  }
  form.reset();
  dialog.close();
  await refresh();
  if ((e.submitter as HTMLButtonElement | null)?.value === "connect") connect(profile);
};

const showPressed = () => $("toggle-sidebar").setAttribute("aria-pressed", String(!$("sidebar").hidden));

export function toggleSidebar(): void {
  if (toggleShared()) return;
  const bar = $("sidebar");
  bar.hidden = !bar.hidden;
  if (!mobile) showPressed();
  localStorage.setItem("sidebar", bar.hidden ? "hidden" : "shown");
}

$("sidebar").hidden = localStorage.getItem("sidebar") === "hidden";
// On phones the panel also closes by itself, so its button is not a toggle there.
if (!mobile) showPressed();
$("toggle-sidebar").onclick = toggleSidebar;
$("new-profile").onclick = () => edit();
$("import-sessions").onclick = importSessions;
field("protocol").onchange = showProtocol;
if (mobile) for (const name of ["protocol", "x11"]) field(name).closest("label")!.hidden = true;
$("editor-cancel").onclick = () => dialog.close();
filter.oninput = render;
