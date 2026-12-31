import "@xterm/xterm/css/xterm.css";
import "./style.css";
import "./resize";
import { copySelection } from "./clipboard";
import { macroChoices, recording, toggleRecording } from "./macros";
import { importSessions } from "./moba";
import { openLook } from "./appearance";
import { $, button, changed } from "./dom";
import { zoom } from "./look";
import { moveFiles, toggleFiles } from "./files";
import { openFind } from "./find";
import { currentLanguage, onLanguage, setLanguage, t } from "./i18n";
import { drawIcons } from "./icons";
import { menuBar, MenuItem } from "./menubar";
import { toggleMonitor } from "./monitor";
import "./keys";
import { mobile } from "./platform";
import { showPalette } from "./palette";
import { activate, activeTab, cycle, home, openTabs, setMulti, Tab, typingInAll } from "./panes";
import { newSession, refresh, savedSessions, toggleSidebar } from "./sidebar";
import "./status";
import "./tools";

function parseAddress(text: string): { user: string; host: string; port: number } | undefined {
  const m = /^([^@\s]+)@(?:\[([^\]\s]+)\]|([^:\s]+))(?::(\d{1,5}))?$/.exec(text.trim());
  const port = Number(m?.[4] ?? 22);
  return m && port > 0 && port < 65536 ? { user: m[1], host: m[2] ?? m[3], port } : undefined;
}

drawIcons();

const openLocal = () => void new Tab({ kind: "local" }, "Local");
$("new-local").onclick = openLocal;
$("new-tab").onclick = openLocal;
$("home").onclick = home;

const address = $<HTMLInputElement>("address");
address.oninput = () => address.setCustomValidity("");
$<HTMLFormElement>("connect").onsubmit = (e) => {
  e.preventDefault();
  const parsed = parseAddress(address.value);
  if (!parsed) {
    address.setCustomValidity("Use user@host or user@host:port");
    address.reportValidity();
    return;
  }
  new Tab({ kind: "ssh", options: { ...parsed, keyPath: keyPath.value.trim() || undefined } }, `${parsed.user}@${parsed.host}`);
};

const keyPath = $<HTMLInputElement>("key-path");
const keyToggle = $("toggle-key");
keyToggle.onclick = () => {
  keyPath.hidden = !keyPath.hidden;
  keyToggle.setAttribute("aria-expanded", String(!keyPath.hidden));
  // A key that is out of sight must not be used.
  if (keyPath.hidden) keyPath.value = "";
  (keyPath.hidden ? address : keyPath).focus();
};

function focusAddress(): void {
  if ($("sidebar").hidden) toggleSidebar();
  address.focus();
}

interface Command {
  name: string;
  /** Pressed together with Ctrl+Shift, or Cmd+Shift on a Mac. */
  code?: string;
  when?: () => boolean;
  /** Left out on phones. */
  desktop?: boolean;
  run: () => void;
}

const hasTab = () => activeTab() !== undefined;

const toggleMulti = () => setMulti(!typingInAll());
const paneTools: Record<string, () => void> = {
  "split-right": () => activeTab()?.split("row"),
  "split-down": () => activeTab()?.split("column"),
  "type-in-all": toggleMulti,
  "open-find": openFind,
};
for (const [id, run] of Object.entries(paneTools)) $(id).onclick = run;
document.addEventListener("sessions", () => {
  for (const id in paneTools) $<HTMLButtonElement>(id).disabled = !hasTab();
  $("type-in-all").setAttribute("aria-pressed", String(typingInAll()));
});
const enabled = (id: string) => () => !$<HTMLButtonElement>(id).disabled;

const allCommands: Command[] = [
  { name: "New local terminal", code: "KeyT", desktop: true, run: openLocal },
  { name: "New session", run: newSession },
  { name: "Import from MobaXterm", run: importSessions },
  { name: "Connect to an SSH address", desktop: true, run: focusAddress },
  { name: "Find in terminal", code: "KeyF", when: hasTab, run: openFind },
  { name: "Copy selection", code: "KeyC", when: hasTab, run: () => copySelection(activeTab()?.current.session?.term) },
  { name: "Home", desktop: true, when: hasTab, run: home },
  { name: "Split right", code: "KeyD", desktop: true, when: hasTab, run: () => activeTab()?.split("row") },
  { name: "Split down", code: "KeyE", desktop: true, when: hasTab, run: () => activeTab()?.split("column") },
  {
    name: "Close pane",
    code: "KeyW",
    when: hasTab,
    run: () => {
      const tab = activeTab();
      tab?.closePane(tab.current);
    },
  },
  { name: "Type in all terminals at once", desktop: true, when: hasTab, run: toggleMulti },
  { name: "Record a macro, or stop recording", desktop: true, when: () => hasTab() || recording(), run: toggleRecording },
  { name: "Show or hide sessions", code: "KeyB", run: toggleSidebar },
  { name: "Appearance", run: openLook },
  { name: "Show or hide files", code: "KeyO", when: enabled("toggle-files"), run: toggleFiles },
  { name: "Move files to the other side", desktop: true, run: moveFiles },
  { name: "Show or hide the server monitor", run: toggleMonitor },
  { name: "Port forwards", when: enabled("toggle-forwards"), run: () => $("toggle-forwards").click() },
];
const commands = allCommands.filter(({ desktop }) => !(mobile && desktop));
const mac = navigator.platform.startsWith("Mac");
const chord = `${mac ? "Cmd" : "Ctrl"}+Shift+`;
const keys = ({ code }: Command) => (code ? chord + code.slice(3) : "");
const titled = document.querySelectorAll<HTMLElement>("[title*='Ctrl+Shift+']");
onLanguage(() => {
  for (const el of titled) el.title = el.title.replace("Ctrl+Shift+", chord);
});

/** Named in the language it switches to, so it can be read by whoever needs it. */
const otherLanguage = () => (currentLanguage() === "zh" ? "Switch to English" : "切换到中文");
const switchLanguage = () => setLanguage(currentLanguage() === "zh" ? "en" : "zh");
$("language").onclick = switchLanguage;
onLanguage(() => {
  $("language").textContent = currentLanguage() === "zh" ? "English" : "中文";
  $("language").title = otherLanguage();
  $("language").lang = currentLanguage() === "zh" ? "en" : "zh-CN";
  changed();
});

function openPalette(): void {
  showPalette([
    ...openTabs().filter((tab) => tab !== activeTab()).map((tab) => ({ name: t("Go to {}", tab.title), detail: t("Open tab"), run: () => activate(tab) })),
    ...savedSessions(),
    ...macroChoices(),
    ...commands.filter(({ when }) => !when || when()).map((command) => ({ name: t(command.name), detail: keys(command), run: command.run })),
    { name: otherLanguage(), detail: "", run: switchLanguage },
  ]);
}
$("show-commands").onclick = openPalette;

function menuItems(...names: string[]): MenuItem[] {
  return names.map((name) => {
    const command = commands.find((each) => each.name === name)!;
    return { name: t(name), detail: keys(command), disabled: command.when && !command.when(), run: command.run };
  });
}
const zoomKey = mac ? "Cmd+" : "Ctrl+";
if (!mobile) menuBar([
  ["Terminal", () => [
    menuItems("New local terminal", "Split right", "Split down", "Close pane"),
    menuItems("Find in terminal", "Copy selection", "Type in all terminals at once"),
  ]],
  ["Sessions", () => [menuItems("New session", "Connect to an SSH address", "Import from MobaXterm"), savedSessions()]],
  ["View", () => [
    menuItems("Home", "Show or hide sessions", "Show or hide files", "Move files to the other side", "Show or hide the server monitor"),
    [
      { name: t("Next tab"), detail: "Ctrl+Tab", disabled: !openTabs().length, run: () => cycle(1) },
      { name: t("Larger text"), detail: `${zoomKey}=`, run: () => zoom(1) },
      { name: t("Smaller text"), detail: `${zoomKey}-`, run: () => zoom(-1) },
      { name: t("Usual text size"), detail: `${zoomKey}0`, run: () => zoom(0) },
    ],
  ]],
  ["Tools", () => [menuItems("Port forwards", "Type in all terminals at once")]],
  ["Macros", () => [menuItems("Record a macro, or stop recording"), macroChoices()]],
  ["Settings", () => [[...menuItems("Appearance"), { name: otherLanguage(), run: switchLanguage }]]],
  ["Help", () => [[{ name: t("All commands"), detail: `${chord}P`, run: openPalette }]]],
]);

const withShift: Record<string, () => void> = {
  KeyP: openPalette,
  ArrowLeft: () => activeTab()?.move(-1, 0),
  ArrowRight: () => activeTab()?.move(1, 0),
  ArrowUp: () => activeTab()?.move(0, -1),
  ArrowDown: () => activeTab()?.move(0, 1),
};
for (const { code, run } of commands) if (code) withShift[code] = run;

const starts: [string, () => void][] = [["New session", newSession]];
if (!mobile) {
  starts.unshift(["Local terminal", openLocal]);
  starts.push(["SSH address", () => address.focus()]);
}
starts.push(["Import from MobaXterm", importSessions]);
onLanguage(() => $("empty-actions").replaceChildren(...starts.map(([name, run]) => button(t(name), run))));
const shortcuts = commands.filter(({ code }) => code).map((command) => [command.name, keys(command)]);
shortcuts.push(["All commands", `${chord}P`], ["Next tab", "Ctrl+Tab"], ["Move between panes", `${chord}Arrow`],
  ["Larger or smaller text", mac ? "Cmd+= / Cmd+-" : "Ctrl+= / Ctrl+-"], ["Usual text size", mac ? "Cmd+0" : "Ctrl+0"]);
for (const [name, combo] of shortcuts) {
  const row = document.createElement("div");
  const term = document.createElement("dt");
  const detail = document.createElement("dd");
  onLanguage(() => (term.textContent = t(name)));
  detail.textContent = combo;
  row.append(term, detail);
  $("shortcuts").append(row);
}

window.addEventListener("keydown", (e) => {
  const held = e.ctrlKey || (mac && e.metaKey);
  if (!held || e.altKey || document.querySelector("dialog[open]")) return;
  // A remote desktop has its own use for these.
  const step = e.target instanceof HTMLCanvasElement ? undefined : { "=": 1, "+": 1, "-": -1, "0": 0 }[e.key];
  const run = e.key === "Tab" ? () => cycle(e.shiftKey ? -1 : 1) : step !== undefined ? () => zoom(step) : e.shiftKey ? withShift[e.code] : undefined;
  // Text fields keep their own word selection keys.
  const typing = e.target instanceof HTMLInputElement && e.code.startsWith("Arrow");
  if (!run || typing) return;
  e.preventDefault();
  e.stopPropagation();
  run();
}, true);

void refresh();
if (mobile) {
  for (const id of ["new-local", "connect", "shortcuts", "pane-tools", "open-look"]) $(id).hidden = true;
  // One bar has to do on a phone.
  $("toggle-sidebar").after($("tabs"));
  $("tab-bar").hidden = true;
  $("filter").after($("new-profile"));
  home();
} else openLocal();
