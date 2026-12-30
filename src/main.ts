import "@xterm/xterm/css/xterm.css";
import "./style.css";
import { invoke } from "@tauri-apps/api/core";
import type { ITheme } from "@xterm/xterm";
import { type SessionEvent, type Target, TerminalSession } from "./session";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const FONT = '"Cascadia Mono", "SF Mono", "DejaVu Sans Mono", Consolas, monospace';
const dark = matchMedia("(prefers-color-scheme: dark)");

function theme(): ITheme {
  return dark.matches
    ? { background: "#0f1518", foreground: "#dbe4e2", cursor: "#5ed6a0", selectionBackground: "#2f5a4c" }
    : {
        background: "#fafbf9", foreground: "#1b2528", cursor: "#0b6b4b", selectionBackground: "#b5dccb",
        yellow: "#8a6100", brightYellow: "#7a5600", green: "#1b7a3d", brightGreen: "#176b35",
        cyan: "#0b7285", brightCyan: "#0a6374", white: "#5c6b68", brightWhite: "#3d4a47",
      };
}

function button(text: string, onClick?: () => void): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = onClick ? "button" : "submit";
  el.textContent = text;
  if (onClick) el.onclick = onClick;
  else el.className = "primary";
  return el;
}

const tabs: Tab[] = [];
let active: Tab | undefined;

class Tab {
  readonly head = document.createElement("div");
  readonly pane = document.createElement("section");
  session!: TerminalSession;
  private notice?: HTMLElement;

  constructor(readonly target: Target, title: string) {
    this.head.className = "tab";
    const label = button(title, () => activate(this));
    label.className = "title";
    label.title = title;
    label.setAttribute("role", "tab");
    const close = button("×", () => this.close());
    close.className = "close";
    close.setAttribute("aria-label", `Close ${title}`);
    this.head.append(label, close);
    this.pane.className = "pane";
    $("tabs").append(this.head);
    $("panes").append(this.pane);
    tabs.push(this);
    this.connect();
  }

  connect(): void {
    this.session?.dispose();
    this.clearNotice();
    this.head.classList.remove("ended");
    const session = new TerminalSession(theme(), FONT);
    this.session = session;
    this.pane.prepend(session.element);
    activate(this);
    session
      .start(this.target, (event) => {
        if (this.session === session) this.onEvent(event);
      })
      .catch((error) => this.onEvent({ type: "exit", message: String(error), code: null }));
  }

  close(): void {
    const index = tabs.indexOf(this);
    if (index < 0) return;
    tabs.splice(index, 1);
    this.session.dispose();
    this.head.remove();
    this.pane.remove();
    if (active !== this) return;
    active = undefined;
    const next = tabs[Math.min(index, tabs.length - 1)];
    if (next) activate(next);
    else $("empty").hidden = false;
  }

  private onEvent(event: SessionEvent): void {
    switch (event.type) {
      case "connected":
        this.clearNotice();
        break;
      case "hostKey":
        this.ask(
          `First connection to ${event.host}:${event.port}. Check this fingerprint with the server owner.\n${event.algorithm} ${event.fingerprint}`,
          [], "Trust and connect",
        );
        break;
      case "prompt":
        this.ask([event.title, event.instructions].filter(Boolean).join("\n"), event.prompts, "Continue");
        break;
      case "exit":
        this.onExit(event.message, event.code);
    }
  }

  private onExit(message: string, code: number | null): void {
    if (this.target.kind === "local" && !message && code === 0) return this.close();
    this.head.classList.add("ended");
    const bar = this.show("div", message || `Session ended${code === null ? "" : ` with code ${code}`}.`);
    bar.classList.toggle("error", message !== "");
    if (this.target.kind === "ssh" && message.startsWith("The host key of")) {
      const { host, port } = this.target.options;
      bar.append(button("Forget old key", () => {
        invoke("forget_host", { host, port }).then(() => this.connect(), (e) => this.onExit(String(e), null));
      }));
    }
    bar.append(button("Reconnect", () => this.connect()), button("Close", () => this.close()));
  }

  private ask(text: string, prompts: { label: string; echo: boolean }[], submit: string): void {
    const session = this.session;
    const form = this.show("form", text) as HTMLFormElement;
    const inputs = prompts.map((prompt) => {
      const label = document.createElement("label");
      const input = document.createElement("input");
      input.type = prompt.echo ? "text" : "password";
      input.autocomplete = "off";
      label.append(prompt.label, input);
      form.append(label);
      return input;
    });
    const finish = (answer: string[] | null) => {
      this.clearNotice();
      session.respond(answer);
      if (active === this) session.term.focus();
    };
    form.onsubmit = (e) => {
      e.preventDefault();
      finish(inputs.map((input) => input.value));
    };
    const cancel = button("Cancel", () => finish(null));
    form.append(button(submit), cancel);
    if (active === this) (inputs[0] ?? cancel).focus();
    else this.head.classList.add("attention");
  }

  private show(tag: "div" | "form", text: string): HTMLElement {
    this.clearNotice();
    const el = document.createElement(tag);
    el.className = "notice";
    const p = document.createElement("p");
    p.textContent = text;
    el.append(p);
    this.pane.append(el);
    this.notice = el;
    return el;
  }

  private clearNotice(): void {
    this.notice?.remove();
    this.notice = undefined;
    this.head.classList.remove("attention");
  }

  focus(): void {
    this.head.classList.remove("attention");
    this.notice?.querySelector<HTMLElement>("input, button")?.focus();
  }
}

function activate(tab: Tab): void {
  $("empty").hidden = true;
  for (const other of tabs) {
    const on = other === tab;
    other.pane.hidden = !on;
    other.head.classList.toggle("active", on);
    other.head.firstElementChild!.setAttribute("aria-selected", String(on));
    if (!on && other === active) other.session.hide();
  }
  active = tab;
  if (tab.session.term.element) tab.session.show();
  tab.focus();
  tab.head.scrollIntoView({ block: "nearest", inline: "nearest" });
}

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

dark.onchange = () => {
  for (const tab of tabs) tab.session.term.options.theme = theme();
};

window.addEventListener("keydown", (e) => {
  if (!e.ctrlKey) return;
  const step = e.key === "Tab" ? (e.shiftKey ? -1 : 1) : 0;
  if (step && active) {
    activate(tabs[(tabs.indexOf(active) + step + tabs.length) % tabs.length]);
  } else if (e.shiftKey && e.code === "KeyT") {
    openLocal();
  } else if (e.shiftKey && e.code === "KeyW") {
    active?.close();
  } else if (e.shiftKey && e.code === "KeyC" && active?.session.term.hasSelection()) {
    void navigator.clipboard.writeText(active.session.term.getSelection());
  } else {
    return;
  }
  e.preventDefault();
  e.stopPropagation();
}, true);

openLocal();
