import "@xterm/xterm/css/xterm.css";
import "./style.css";
import { $ } from "./dom";
import { toggleFiles } from "./files";
import { activeTab, cycle, Tab } from "./panes";
import { refresh, toggleSidebar } from "./sidebar";

function parseAddress(text: string): { user: string; host: string; port: number } | undefined {
  const m = /^([^@\s]+)@(?:\[([^\]\s]+)\]|([^:\s]+))(?::(\d{1,5}))?$/.exec(text.trim());
  const port = Number(m?.[4] ?? 22);
  return m && port > 0 && port < 65536 ? { user: m[1], host: m[2] ?? m[3], port } : undefined;
}

const openLocal = () => void new Tab({ kind: "local" }, "Local");
$("new-local").onclick = openLocal;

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
  const keyPath = $<HTMLInputElement>("key-path").value.trim() || undefined;
  new Tab({ kind: "ssh", options: { ...parsed, keyPath } }, `${parsed.user}@${parsed.host}`);
};

function copySelection(): void {
  const term = activeTab()?.current.session?.term;
  if (term?.hasSelection()) void navigator.clipboard.writeText(term.getSelection());
}

const withShift: Record<string, () => void> = {
  KeyT: openLocal,
  KeyW: () => {
    const tab = activeTab();
    tab?.closePane(tab.current);
  },
  KeyC: copySelection,
  KeyD: () => activeTab()?.split("row"),
  KeyE: () => activeTab()?.split("column"),
  KeyB: toggleSidebar,
  KeyO: toggleFiles,
  ArrowLeft: () => activeTab()?.move(-1, 0),
  ArrowRight: () => activeTab()?.move(1, 0),
  ArrowUp: () => activeTab()?.move(0, -1),
  ArrowDown: () => activeTab()?.move(0, 1),
};

window.addEventListener("keydown", (e) => {
  if (!e.ctrlKey || e.altKey || document.querySelector("dialog[open]")) return;
  const run = e.key === "Tab" ? () => cycle(e.shiftKey ? -1 : 1) : e.shiftKey ? withShift[e.code] : undefined;
  // Text fields keep their own word selection keys.
  const typing = e.target instanceof HTMLInputElement && e.code.startsWith("Arrow");
  if (!run || typing) return;
  e.preventDefault();
  e.stopPropagation();
  run();
}, true);

void refresh();
openLocal();
