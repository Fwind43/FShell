import { Channel, invoke } from "@tauri-apps/api/core";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import { handleClipboard } from "./clipboard";
import { terminalLook } from "./look";
import { withCtrl } from "./ctrl";
import { FolderWatch } from "./cwd";
import { DesktopView } from "./desktop";
import { changed } from "./dom";
import { mobile } from "./platform";

/** A server the connection passes through. An empty user means the one of the session. */
export interface Jump {
  host: string;
  port: number;
  user: string;
  keyPath: string | null;
  hasPassword: boolean;
  hasPassphrase: boolean;
}

export interface SshOptions {
  host: string;
  port: number;
  user: string;
  password?: string;
  keyPath?: string;
  x11?: boolean;
  jumps?: Jump[];
}

export interface SerialOptions {
  path: string;
  baud: number;
  dataBits: number;
  stopBits: number;
  parity: string;
  flow: string;
}

export interface TelnetOptions {
  host: string;
  port: number;
}

export interface DesktopOptions {
  /** VNC instead of RDP. */
  vnc: boolean;
  host: string;
  port: number;
  /** May be written as DOMAIN\user. */
  user: string;
  password?: string;
  jumps?: Jump[];
}

export type Target =
  | { kind: "desktop"; options: DesktopOptions; profile?: string }
  | { kind: "serial"; options: SerialOptions }
  | { kind: "telnet"; options: TelnetOptions }
  | { kind: "local"; shell?: string }
  | { kind: "ssh"; options: SshOptions; profile?: string };

export type SessionEvent =
  | { type: "connected" }
  | { type: "forwards" }
  | { type: "hostKey"; host: string; port: number; algorithm: string; fingerprint: string }
  | { type: "prompt"; title: string; instructions: string; prompts: { label: string; echo: boolean }[]; remember: string | null }
  | { type: "remembered"; profile: string }
  | { type: "notRemembered"; message: string }
  | { type: "exit"; message: string; code: number | null };

// A random start keeps ids unique if the page reloads while sessions run.
let nextId = crypto.getRandomValues(new Uint32Array(1))[0] >>> 1;
const encoder = new TextEncoder();

const pasted = /^\x1b\[200~([^]*)\x1b\[201~$/;
const cursorKey = /^\x1b[[O]([A-DFH])$/;
const mouseReport = /^\x1b\[(?:<|M)/;

/** What a pane needs from a session, whether it shows a terminal or a remote desktop. */
export abstract class Session {
  /** Called with what the user typed or pasted, but not with replies of the terminal itself. */
  onTyped?: (text: string) => void;
  /** Whether everything that gets text pasted here supports bracketed paste. */
  bracketed = () => false;
  readonly id = nextId++;
  readonly element = document.createElement("div");
  readonly term?: Terminal;
  readonly search?: SearchAddon;
  private queue: Uint8Array[] = [];
  private sending = false;

  /** Columns and rows, or pixels. */
  abstract readonly size: { cols: number; rows: number };
  /** Whether it can be shown already. */
  abstract readonly opened: boolean;
  /** The element must already be in the document and visible. */
  abstract start(target: Target, onEvent: (event: SessionEvent) => void): Promise<void>;
  abstract show(): void;
  abstract hide(): void;
  abstract focus(): void;
  restyle(): void {}
  /** Takes what was typed in another terminal. */
  receive(_text: string): void {}

  respond(answer: string[] | null, remember: boolean): void {
    void invoke("respond", { id: this.id, answer, remember });
  }

  dispose(): void {
    void invoke("close", { id: this.id });
    this.element.remove();
  }

  protected send(bytes: Uint8Array): void {
    this.queue.push(bytes);
    if (!this.sending) void this.flush();
  }

  /** One request at a time: concurrent ones could arrive out of order. */
  private async flush(): Promise<void> {
    this.sending = true;
    try {
      while (this.queue.length > 0) {
        const parts = this.queue.splice(0);
        const body = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
        let at = 0;
        for (const part of parts) {
          body.set(part, at);
          at += part.length;
        }
        await invoke("write", body, { headers: { id: String(this.id) } });
      }
    } catch (error) {
      console.error("Input was not delivered", error);
    } finally {
      this.sending = false;
    }
  }
}

export const newSession = (target: Target): Session =>
  target.kind === "desktop" ? new DesktopSession() : new TerminalSession();

class TerminalSession extends Session {
  override bracketed = () => this.term.modes.bracketedPasteMode;
  override readonly term: Terminal;
  override readonly search = new SearchAddon();
  private readonly fit = new FitAddon();
  private readonly observer = new ResizeObserver(() => this.refit());
  private webgl?: WebglAddon;
  private folder?: FolderWatch;

  constructor() {
    super();
    this.element.className = "terminal";
    this.term = new Terminal({ ...terminalLook(), scrollback: 10_000 });
    this.term.loadAddon(this.fit);
    this.term.loadAddon(this.search);
    // The public API does not tell typing from replies such as cursor position reports.
    let typed = false;
    const { coreService } = (this.term as unknown as { _core: { coreService: { onUserInput(run: () => void): void } } })._core;
    coreService.onUserInput(() => (typed = true));
    this.term.onData((data) => {
      const byUser = typed;
      typed = false;
      const text = withCtrl(data);
      this.input(text);
      if (byUser && !mouseReport.test(text)) this.onTyped?.(text);
    });
    this.term.onBinary((text) => this.send(Uint8Array.from(text, (c) => c.charCodeAt(0))));
    this.term.onResize(({ cols, rows }) => {
      void invoke("resize", { id: this.id, cols, rows });
      changed();
    });
  }

  get size() {
    return { cols: this.term.cols, rows: this.term.rows };
  }

  get opened(): boolean {
    return !!this.term.element;
  }

  focus(): void {
    this.term.focus();
  }

  async start(target: Target, onEvent: (event: SessionEvent) => void): Promise<void> {
    this.term.open(this.element);
    if (!mobile) handleClipboard(this.term, this.element, () => this.bracketed());
    this.show();
    if (target.kind === "ssh") this.folder = new FolderWatch(this.id, this.term);
    const data = new Channel<ArrayBuffer>();
    data.onmessage = (chunk) => {
      const bytes = new Uint8Array(chunk);
      // Acknowledge only after parsing, so the backend can hold back floods.
      this.term.write(bytes, () => void invoke("ack", { id: this.id, bytes: bytes.length }));
      this.folder?.output();
    };
    const events = new Channel<SessionEvent>();
    events.onmessage = onEvent;
    const common = { id: this.id, cols: this.term.cols, rows: this.term.rows, data, events };
    if (target.kind === "local") {
      await invoke("open_local", { ...common, shell: target.shell ?? null });
    } else if (target.kind === "serial") {
      await invoke("open_serial", { ...common, options: target.options });
    } else if (target.kind === "telnet") {
      await invoke("open_telnet", { ...common, options: target.options });
    } else {
      await invoke("open_ssh", { ...common, options: target.options, profile: target.profile ?? null });
    }
  }

  show(): void {
    this.element.hidden = false;
    // Browsers cap live WebGL contexts, so only visible terminals hold one.
    if (!this.webgl) {
      try {
        const webgl = new WebglAddon();
        webgl.onContextLoss(() => this.dropWebgl());
        this.term.loadAddon(webgl);
        this.webgl = webgl;
      } catch (error) {
        console.warn("WebGL unavailable, using the DOM renderer", error);
      }
    }
    this.observer.observe(this.element);
    this.refit();
  }

  hide(): void {
    this.observer.disconnect();
    this.dropWebgl();
    this.element.hidden = true;
  }

  override dispose(): void {
    this.folder?.dispose();
    this.observer.disconnect();
    this.dropWebgl();
    this.term.dispose();
    super.dispose();
  }

  override restyle(): void {
    Object.assign(this.term.options, terminalLook());
    this.refit();
  }

  private refit(): void {
    if (this.element.clientWidth > 0) this.fit.fit();
  }

  private dropWebgl(): void {
    this.webgl?.dispose();
    this.webgl = undefined;
  }

  /** Takes what was typed in another terminal, in the form the program running in this one asked for. */
  override receive(text: string): void {
    const { applicationCursorKeysMode, bracketedPasteMode } = this.term.modes;
    const paste = pasted.exec(text);
    const key = cursorKey.exec(text);
    if (paste && !bracketedPasteMode) text = paste[1];
    else if (key) text = `\x1b${applicationCursorKeysMode ? "O" : "["}${key[1]}`;
    this.input(text);
    this.term.scrollToBottom();
  }

  private input(text: string): void {
    if (text.includes("\r")) this.folder?.entered();
    this.send(encoder.encode(text));
  }
}

class DesktopSession extends Session {
  readonly opened = true;
  private readonly view = new DesktopView(this.element, (bytes) => this.send(bytes));
  private readonly observer = new ResizeObserver(() => this.refit());
  private timer?: number;
  private asked = "";

  constructor() {
    super();
    this.element.className = "terminal desktop";
  }

  get size() {
    const { width, height } = this.view.canvas;
    return { cols: width, rows: height };
  }

  async start(target: Target, onEvent: (event: SessionEvent) => void): Promise<void> {
    if (target.kind !== "desktop") return;
    const size = this.view.wanted;
    this.asked = `${size.cols} ${size.rows}`;
    this.show();
    const data = new Channel<ArrayBuffer>();
    data.onmessage = (chunk) => {
      const { width, height } = this.view.canvas;
      this.view.receive(chunk);
      if (width !== this.view.canvas.width || height !== this.view.canvas.height) changed();
    };
    const events = new Channel<SessionEvent>();
    events.onmessage = onEvent;
    const { options, profile = null } = target;
    this.view.keysyms = options.vnc;
    await invoke("open_desktop", { id: this.id, ...size, data, events, options, profile });
  }

  show(): void {
    this.element.hidden = false;
    this.observer.observe(this.element);
  }

  hide(): void {
    this.observer.disconnect();
    this.element.hidden = true;
  }

  focus(): void {
    this.view.canvas.focus();
  }

  override dispose(): void {
    clearTimeout(this.timer);
    this.observer.disconnect();
    super.dispose();
  }

  /** The picture follows at once. The server is asked for a new size only when dragging pauses. */
  private refit(): void {
    this.view.layout();
    clearTimeout(this.timer);
    this.timer = window.setTimeout(() => {
      const size = this.view.wanted;
      const asked = `${size.cols} ${size.rows}`;
      if (!size.cols || !size.rows || asked === this.asked) return;
      this.asked = asked;
      void invoke("resize", { id: this.id, ...size });
    }, 200);
  }
}
