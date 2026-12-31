import { invoke } from "@tauri-apps/api/core";
import { $, button, changed, menu } from "./dom";
import { errorText, t } from "./i18n";
import { follow } from "./files";
import { followForwards, forwardsChanged } from "./forwards";
import { icon } from "./icons";
import { onLook } from "./look";
import { mobile } from "./platform";
import { type SessionEvent, type Target, newSession, type Session } from "./session";

export type Direction = "row" | "column";

const tabs: Tab[] = [];
let active: Tab | undefined;
/** While on, all tabs are tiled and typing in one terminal goes to every included one. */
let multi = false;

export const activeTab = () => active;

let typing: ((text: string) => void) | undefined;
/** Calls `run` with everything typed or pasted in any terminal, until the next call. */
export const watchTyping = (run: typeof typing) => (typing = run);
export const openTabs = (): readonly Tab[] => tabs;
export const openPanes = () => tabs.flatMap((tab) => tab.panes);
onLook(() => {
  for (const { session } of openPanes()) session?.restyle();
});
export const stateNames = { connecting: "Connecting", waiting: "Waiting for your answer", connected: "Connected", ended: "Disconnected" };

document.addEventListener("language", () => tabs.forEach((tab) => tab.sync()));

class Pane {
  readonly element = document.createElement("section");
  session?: Session;
  ended = false;
  waiting = false;
  connected = false;
  private notice?: HTMLElement;
  private readonly bar = document.createElement("label");
  private readonly included = document.createElement("input");
  private readonly caption = document.createElement("span");

  constructor(readonly tab: Tab, readonly target: Target, readonly title: string) {
    this.element.className = "pane";
    this.element.addEventListener("focusin", () => {
      tab.select(this);
      if (multi && active !== tab) activate(tab, false);
    });
    this.included.type = "checkbox";
    this.included.checked = true;
    this.included.onchange = () => {
      this.sync();
      this.focus();
    };
    this.bar.className = "cast";
    this.bar.append(this.included, this.caption);
    this.element.append(this.bar);
  }

  get receives(): boolean {
    return multi && this.target.kind !== "desktop" && this.included.checked && this.state === "connected";
  }

  sync(): void {
    this.bar.hidden = !multi || this.target.kind === "desktop";
    this.bar.title = t("Receives what you type in the other terminals");
    this.caption.textContent = this.tab.title;
    this.element.classList.toggle("excluded", multi && !this.included.checked);
    this.element.classList.toggle("current", this === this.tab.current && (!multi || active === this.tab));
  }

  private others(): Pane[] {
    return this.receives ? openPanes().filter((pane) => pane !== this && pane.receives) : [];
  }

  /** Types as if by hand, so the text also goes to the terminals that receive typing. */
  type(text: string): void {
    if (this.state !== "connected") return;
    for (const pane of [this, ...this.others()]) pane.session?.receive(text);
  }

  /** The pane must already be in the document. */
  connect(): void {
    this.session?.dispose();
    this.clearNotice();
    this.ended = false;
    this.connected = false;
    const session = newSession(this.target);
    this.session = session;
    session.onTyped = (text) => {
      typing?.(text);
      this.others().forEach((pane) => pane.session?.receive(text));
    };
    session.bracketed = () => [this, ...this.others()].every((pane) => pane.session?.term?.modes.bracketedPasteMode);
    this.element.prepend(session.element);
    activate(this.tab);
    session
      .start(this.target, (event) => {
        if (this.session === session) this.onEvent(event);
      })
      .catch((error) => this.onEvent({ type: "exit", message: String(error), code: null }));
    session.focus();
  }

  focus(): void {
    const control = this.notice?.querySelector<HTMLElement>("input, button");
    if (control) control.focus();
    else this.session?.focus();
  }

  get state(): "waiting" | "ended" | "connected" | "connecting" {
    if (this.waiting) return "waiting";
    if (this.ended) return "ended";
    return this.connected || this.target.kind === "local" ? "connected" : "connecting";
  }

  private onEvent(event: SessionEvent): void {
    switch (event.type) {
      case "connected":
        this.clearNotice();
        this.connected = true;
        this.tab.sync();
        break;
      case "forwards":
        forwardsChanged(this.session?.id);
        break;
      case "hostKey":
        this.ask(
          `${t("First connection to {}. Check this fingerprint with the server owner.", `${event.host}:${event.port}`)}\n${event.algorithm} ${event.fingerprint}`,
          [], t("Trust and connect"),
        );
        break;
      case "prompt":
        this.ask([event.title, event.instructions].filter(Boolean).join("\n"), event.prompts, t("Continue"), event.remember);
        break;
      case "remembered":
        if (this.target.kind === "ssh") this.target.profile = event.profile;
        document.dispatchEvent(new Event("profiles"));
        break;
      case "notRemembered":
        this.show("div", errorText(event.message)).append(button(t("Dismiss"), () => {
          this.clearNotice();
          this.focus();
        }));
        break;
      case "exit":
        this.onExit(event.message, event.code);
    }
  }

  private onExit(message: string, code: number | null): void {
    if (this.target.kind === "local" && !message && code === 0) return this.tab.closePane(this);
    this.ended = true;
    this.connected = false;
    const bar = this.show("div", message ? errorText(message) : code === null ? t("Session ended.") : t("Session ended with code {}.", code));
    bar.classList.toggle("error", message !== "");
    if (this.target.kind === "ssh" && message.startsWith("The host key of")) {
      const { host, port } = this.target.options;
      bar.append(button(t("Forget old key"), () => {
        invoke("forget_host", { host, port }).then(() => this.connect(), (e) => this.onExit(String(e), null));
      }));
    }
    bar.append(button(t("Reconnect"), () => this.connect()), button(t("Close"), () => this.tab.closePane(this)));
    this.tab.sync();
  }

  private ask(text: string, prompts: { label: string; echo: boolean }[], submit: string, remember: string | null = null): void {
    const session = this.session!;
    const form = this.show("form", text) as HTMLFormElement;
    const inputs = prompts.map((prompt) => {
      const label = document.createElement("label");
      const input = document.createElement("input");
      input.type = prompt.echo ? "text" : "password";
      input.autocomplete = "off";
      label.append(errorText(prompt.label), input);
      form.append(label);
      return input;
    });
    const keep = document.createElement("input");
    keep.type = "checkbox";
    if (remember) {
      const saved = (this.target.kind === "ssh" || this.target.kind === "desktop") && this.target.profile;
      const label = document.createElement("label");
      label.className = "check";
      label.append(keep, saved ? errorText(remember) : t("{} and save this session", errorText(remember)));
      form.append(label);
    }
    const finish = (answer: string[] | null) => {
      this.clearNotice();
      session.respond(answer, keep.checked);
      session.focus();
    };
    form.onsubmit = (e) => {
      e.preventDefault();
      finish(inputs.map((input) => input.value));
    };
    const answers = document.createElement("span");
    answers.className = "answers";
    const cancel = button(t("Cancel"), () => finish(null));
    answers.append(button(submit), cancel);
    form.append(answers);
    // Answering must be deliberate, so a host key question focuses Cancel.
    this.waiting = true;
    this.tab.sync();
    if (active === this.tab && this.tab.current === this) {
      (inputs[0] ?? cancel).focus();
    }
  }

  private show(tag: "div" | "form", text: string): HTMLElement {
    this.clearNotice();
    const el = document.createElement(tag);
    el.className = "notice";
    const p = document.createElement("p");
    p.textContent = text;
    el.append(p);
    this.element.append(el);
    this.notice = el;
    return el;
  }

  private clearNotice(): void {
    this.notice?.remove();
    this.notice = undefined;
    this.waiting = false;
    this.tab.sync();
  }
}

/** A tab holds a tree: `.split` boxes with two children each, panes as leaves. */
export class Tab {
  readonly head = document.createElement("div");
  readonly view = document.createElement("div");
  readonly panes: Pane[] = [];
  current: Pane;
  private name?: string;
  private readonly label = button("", () => activate(this));
  private readonly closer = button("×", () => this.close());

  constructor(target: Target, title: string) {
    this.current = new Pane(this, target, title);
    this.panes.push(this.current);
    this.head.className = "tab";
    this.label.className = "title";
    this.label.setAttribute("role", "tab");
    this.label.ondblclick = () => this.rename();
    this.closer.className = "close";
    const kind = document.createElement("span");
    kind.className = "kind";
    kind.append(icon(target.kind === "local" ? "terminal" : target.kind === "serial" ? "serial" : target.kind === "desktop" ? "desktop" : "server"));
    this.head.append(kind, this.label, this.closer);
    this.head.onauxclick = (e) => {
      if (e.button === 1) this.close();
    };
    // On a touch screen the same gesture scrolls the tabs.
    if (!mobile) this.head.onpointerdown = (e) => this.drag(e);
    this.head.oncontextmenu = (e) => {
      e.preventDefault();
      activate(this);
      menu(e.clientX, e.clientY, [
        [t("Duplicate"), () => void new Tab(this.current.target, this.current.title)],
        ...(mobile ? [] : [
          [t("Split right"), () => this.split("row")],
          [t("Split down"), () => this.split("column")],
        ] as [string, () => void][]),
        [t("Rename"), () => this.rename()],
        [t("Close"), () => this.close()],
        [t("Close others"), () => [...tabs].forEach((tab) => tab !== this && tab.close())],
      ]);
    };
    this.view.className = "view";
    this.view.append(this.current.element);
    $("tabs").append(this.head);
    $("panes").append(this.view);
    tabs.push(this);
    this.current.connect();
  }

  get title(): string {
    return this.name ?? (this.current.target.kind === "local" ? t("Local") : this.current.title);
  }

  split(direction: Direction): void {
    const from = this.current;
    const pane = new Pane(this, from.target, from.title);
    const box = document.createElement("div");
    box.className = `split ${direction}`;
    box.style.flexGrow = from.element.style.flexGrow;
    from.element.style.flexGrow = "";
    from.element.replaceWith(box);
    box.append(from.element, divider(direction), pane.element);
    this.panes.splice(this.panes.indexOf(from) + 1, 0, pane);
    pane.connect();
  }

  closePane(pane: Pane): void {
    const index = this.panes.indexOf(pane);
    if (index < 0) return;
    if (this.panes.length === 1) return this.close();
    this.panes.splice(index, 1);
    pane.session?.dispose();
    const box = pane.element.parentElement!;
    const sibling = (box.firstElementChild === pane.element ? box.lastElementChild : box.firstElementChild) as HTMLElement;
    sibling.style.flexGrow = box.style.flexGrow;
    box.replaceWith(sibling);
    if (this.current === pane) this.select(this.panes[Math.min(index, this.panes.length - 1)]);
    if (active === this) this.current.focus();
    this.sync();
  }

  close(): void {
    const index = tabs.indexOf(this);
    if (index < 0) return;
    tabs.splice(index, 1);
    for (const pane of this.panes) pane.session?.dispose();
    this.head.remove();
    this.view.remove();
    tile();
    changed();
    if (active !== this) return;
    active = undefined;
    const next = tabs[Math.min(index, tabs.length - 1)];
    if (next) activate(next);
    else home();
  }

  select(pane: Pane): void {
    if (this.current === pane || !this.panes.includes(pane)) return;
    this.current = pane;
    this.sync();
  }

  /** Moves focus to the nearest pane in a direction given as a unit vector. */
  move(dx: number, dy: number): void {
    const center = (pane: Pane) => {
      const r = pane.element.getBoundingClientRect();
      return [r.left + r.width / 2, r.top + r.height / 2];
    };
    const [x, y] = center(this.current);
    let best: Pane | undefined;
    let least = Infinity;
    for (const pane of multi ? openPanes() : this.panes) {
      const [px, py] = center(pane);
      const along = (px - x) * dx + (py - y) * dy;
      const across = Math.abs((px - x) * dy) + Math.abs((py - y) * dx);
      if (along > 1 && along + 2 * across < least) {
        least = along + 2 * across;
        best = pane;
      }
    }
    best?.focus();
  }

  reveal(): void {
    this.view.hidden = false;
    for (const { session } of this.panes) if (session?.opened) session.show();
  }

  show(focus: boolean): void {
    this.reveal();
    if (focus) this.current.focus();
    this.head.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  hide(): void {
    this.view.hidden = true;
    for (const { session } of this.panes) session?.hide();
  }


  sync(): void {
    const { title } = this;
    this.label.textContent = title;
    this.label.title = `${title} (${t(stateNames[this.current.state])})`;
    this.head.dataset.state = this.current.state;
    this.closer.setAttribute("aria-label", t("Close {}", title));
    this.label.setAttribute("aria-selected", String(active === this));
    this.head.classList.toggle("active", active === this);
    this.head.classList.toggle("ended", this.panes.every((pane) => pane.ended));
    this.head.classList.toggle("attention", active !== this && this.panes.some((pane) => pane.waiting));
    for (const pane of this.panes) pane.sync();
    changed();
    const { target, connected, session } = this.current;
    if (active !== this) return;
    const ssh = target.kind === "ssh" && connected ? session?.id : undefined;
    follow(ssh);
    followForwards(ssh, target.kind === "ssh" ? target.profile : undefined);
  }

  private rename(): void {
    const input = document.createElement("input");
    input.value = this.label.textContent ?? "";
    input.setAttribute("aria-label", t("Tab name"));
    const finish = (keep: boolean) => {
      input.onblur = null;
      if (keep) this.name = input.value.trim() || undefined;
      input.replaceWith(this.label);
      this.sync();
      if (active === this) this.current.focus();
    };
    input.onblur = () => finish(true);
    input.onkeydown = (e) => {
      if (e.key === "Enter" || e.key === "Escape") finish(e.key === "Enter");
    };
    this.label.replaceWith(input);
    input.select();
  }

  /** Pointer events, because the webview reserves native drag and drop for files. */
  private drag(down: PointerEvent): void {
    if (down.button !== 0 || down.target instanceof HTMLInputElement) return;
    const stop = new AbortController();
    const { signal } = stop;
    let moving = false;
    window.addEventListener("pointermove", (e) => {
      moving ||= Math.abs(e.clientX - down.clientX) > 6;
      if (!moving) return;
      for (const other of tabs) {
        const r = other.head.getBoundingClientRect();
        if (other === this || e.clientX < r.left || e.clientX > r.right) continue;
        const before = e.clientX < r.left + r.width / 2;
        if (other.head[before ? "previousElementSibling" : "nextElementSibling"] === this.head) return;
        other.head[before ? "before" : "after"](this.head);
        tabs.splice(tabs.indexOf(this), 1);
        tabs.splice(tabs.indexOf(other) + (before ? 0 : 1), 0, this);
        tile();
        return;
      }
    }, { signal });
    for (const end of ["pointerup", "pointercancel"]) window.addEventListener(end, () => stop.abort(), { signal });
  }
}

function divider(direction: Direction): HTMLElement {
  const el = document.createElement("div");
  el.className = "divider";
  el.setAttribute("role", "separator");
  el.onpointerdown = (down) => {
    down.preventDefault();
    el.setPointerCapture(down.pointerId);
    el.onpointermove = (e) => {
      const r = el.parentElement!.getBoundingClientRect();
      const at = direction === "row" ? (e.clientX - r.left) / r.width : (e.clientY - r.top) / r.height;
      const share = Math.min(Math.max(at, 0.1), 0.9);
      (el.previousElementSibling as HTMLElement).style.flexGrow = String(share);
      (el.nextElementSibling as HTMLElement).style.flexGrow = String(1 - share);
    };
    el.onlostpointercapture = () => {
      el.onpointermove = null;
    };
  };
  return el;
}

/** Lays the tabs out in a grid as square as possible, with the last one filling the leftover cells. */
function tile(): void {
  if (!multi) return;
  const columns = Math.ceil(Math.sqrt(tabs.length));
  $("panes").style.setProperty("--columns", String(columns));
  tabs.forEach(({ view }, index) => {
    view.style.order = String(index);
    const left = index === tabs.length - 1 ? columns - 1 - (index % columns) : 0;
    view.style.gridColumn = `span ${left + 1}`;
  });
}

export const typingInAll = () => multi;

export function setMulti(on: boolean): void {
  if (multi === on) return;
  multi = on;
  $("panes").classList.toggle("multi", on);
  if (!on) for (const tab of tabs) if (tab !== active) tab.hide();
  const tab = active ?? (on ? tabs[0] : undefined);
  if (tab) activate(tab);
  else changed();
}

function atHome(on: boolean): void {
  $("empty").hidden = !on;
  $("home").setAttribute("aria-pressed", String(on));
  if (mobile) $("sidebar").hidden = !on;
}

/** Shows the start page. The open tabs keep running behind it. */
export function home(): void {
  setMulti(false);
  active?.hide();
  active = undefined;
  atHome(true);
  for (const tab of tabs) tab.sync();
  changed();
  follow(undefined);
  followForwards(undefined);
}

export function activate(tab: Tab, focus = true): void {
  atHome(false);
  if (active !== tab && !multi) active?.hide();
  active = tab;
  tile();
  if (multi) for (const each of tabs) if (each.view.hidden) each.reveal();
  tab.show(focus);
  for (const each of tabs) each.sync();
}

// Opening a side panel narrows the tab strip, which could push the active tab out of view.
new ResizeObserver(() => {
  $("tabs").querySelector(".active")?.scrollIntoView({ block: "nearest", inline: "nearest" });
}).observe($("tabs"));

export function cycle(step: number): void {
  if (!tabs.length) return;
  // From the start page, going back leads to the last tab.
  const from = active ? tabs.indexOf(active) : step > 0 ? -1 : 0;
  activate(tabs[(from + step + tabs.length) % tabs.length]);
}

