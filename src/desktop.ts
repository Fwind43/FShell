/** Set 1 scan codes by KeyboardEvent.code. Codes from 0x100 on are the extended ones. */
const scanCodes: Record<string, number> = {
  Escape: 0x01, Minus: 0x0c, Equal: 0x0d, Backspace: 0x0e, Tab: 0x0f, BracketLeft: 0x1a, BracketRight: 0x1b,
  Enter: 0x1c, ControlLeft: 0x1d, Semicolon: 0x27, Quote: 0x28, Backquote: 0x29, ShiftLeft: 0x2a, Backslash: 0x2b,
  Comma: 0x33, Period: 0x34, Slash: 0x35, ShiftRight: 0x36, NumpadMultiply: 0x37, AltLeft: 0x38, Space: 0x39,
  Numpad7: 0x47, Numpad8: 0x48, Numpad9: 0x49, NumpadSubtract: 0x4a, Numpad4: 0x4b, Numpad5: 0x4c, Numpad6: 0x4d,
  NumpadAdd: 0x4e, Numpad1: 0x4f, Numpad2: 0x50, Numpad3: 0x51, Numpad0: 0x52, NumpadDecimal: 0x53,
  IntlBackslash: 0x56, F11: 0x57, F12: 0x58, KanaMode: 0x70, IntlRo: 0x73, Convert: 0x79, NonConvert: 0x7b,
  IntlYen: 0x7d, NumpadEnter: 0x11c, ControlRight: 0x11d, NumpadDivide: 0x135, PrintScreen: 0x137, AltRight: 0x138,
  Home: 0x147, ArrowUp: 0x148, PageUp: 0x149, ArrowLeft: 0x14b, ArrowRight: 0x14d, End: 0x14f, ArrowDown: 0x150,
  PageDown: 0x151, Insert: 0x152, Delete: 0x153, MetaLeft: 0x15b, MetaRight: 0x15c, ContextMenu: 0x15d,
};
[..."1234567890"].forEach((c, i) => (scanCodes[`Digit${c}`] = 0x02 + i));
[..."QWERTYUIOP"].forEach((c, i) => (scanCodes[`Key${c}`] = 0x10 + i));
[..."ASDFGHJKL"].forEach((c, i) => (scanCodes[`Key${c}`] = 0x1e + i));
[..."ZXCVBNM"].forEach((c, i) => (scanCodes[`Key${c}`] = 0x2c + i));
for (let i = 1; i <= 10; i++) scanCodes[`F${i}`] = 0x3a + i;

const lockKeys = ["ScrollLock", "NumLock", "CapsLock"];

/** X11 key symbols by KeyboardEvent.key, for keys that are not a character. */
const symbols: Record<string, number> = {
  Backspace: 0xff08, Tab: 0xff09, Enter: 0xff0d, Pause: 0xff13, Escape: 0xff1b, Delete: 0xffff,
  Home: 0xff50, ArrowLeft: 0xff51, ArrowUp: 0xff52, ArrowRight: 0xff53, ArrowDown: 0xff54,
  PageUp: 0xff55, PageDown: 0xff56, End: 0xff57, PrintScreen: 0xff61, Insert: 0xff63, ContextMenu: 0xff67,
  Shift: 0xffe1, Control: 0xffe3, Alt: 0xffe9, Meta: 0xffeb, AltGraph: 0xfe03,
};

function symbol({ key, location }: KeyboardEvent): number {
  if ([...key].length === 1) {
    const c = key.codePointAt(0)!;
    return c < 0x100 ? c : 0x1000000 + c;
  }
  const f = /^F(\d+)$/.exec(key);
  if (f) return 0xffbd + Number(f[1]);
  if (key === "Enter" && location === KeyboardEvent.DOM_KEY_LOCATION_NUMPAD) return 0xff8d;
  // The right one of a pair follows the left one.
  const right = location === KeyboardEvent.DOM_KEY_LOCATION_RIGHT && key !== "AltGraph";
  return symbols[key] ? symbols[key] + (right ? 1 : 0) : 0;
}

/** Shows the picture of a remote desktop and turns keys and the mouse into messages for the backend. */
export class DesktopView {
  readonly canvas = document.createElement("canvas");
  private readonly context = this.canvas.getContext("2d", { alpha: false })!;
  /** Send X11 key symbols, as VNC wants, instead of scan codes. */
  keysyms = false;
  /** The symbol each key went down with: Shift may be up before the letter is. */
  private readonly held = new Map<string, number>();
  private locks?: number;
  private wheel = { x: 0, y: 0 };

  constructor(private readonly box: HTMLElement, private readonly send: (bytes: Uint8Array) => void) {
    const { canvas } = this;
    // Nothing to show until the server tells its size.
    canvas.width = canvas.height = 0;
    canvas.tabIndex = 0;
    box.append(canvas);
    canvas.onkeydown = (e) => this.key(e, true);
    canvas.onkeyup = (e) => this.key(e, false);
    canvas.onblur = () => {
      this.locks = undefined;
      this.held.clear();
      this.message(6);
    };
    // Dragging goes on outside the picture.
    canvas.onpointerdown = (e) => canvas.setPointerCapture(e.pointerId);
    canvas.onpointermove = (e) => this.move(e);
    canvas.onmousedown = (e) => this.press(e, true);
    canvas.onmouseup = (e) => this.press(e, false);
    canvas.oncontextmenu = (e) => e.preventDefault();
    canvas.addEventListener("wheel", (e) => this.scroll(e), { passive: false });
  }

  /** The size to ask the server for, in device pixels. */
  get wanted(): { cols: number; rows: number } {
    const { clientWidth, clientHeight } = this.box;
    return { cols: Math.round(clientWidth * devicePixelRatio), rows: Math.round(clientHeight * devicePixelRatio) };
  }

  /** One device pixel for each remote one, or smaller when the picture does not fit. */
  layout(): void {
    const { width, height, style } = this.canvas;
    const { clientWidth, clientHeight } = this.box;
    if (!clientWidth || !clientHeight) return;
    const scale = Math.min(1 / devicePixelRatio, clientWidth / width, clientHeight / height);
    style.width = `${width * scale}px`;
    style.height = `${height * scale}px`;
  }

  receive(chunk: ArrayBuffer): void {
    const data = new DataView(chunk);
    const u16 = (at: number) => data.getUint16(at, true);
    const kind = data.getUint8(0);
    if (kind === 1) {
      this.canvas.width = u16(1);
      this.canvas.height = u16(3);
      this.layout();
    } else if (kind === 2) {
      for (let at = 1; at < chunk.byteLength; ) {
        const [x, y, w, h] = [u16(at), u16(at + 2), u16(at + 4), u16(at + 6)];
        this.context.putImageData(new ImageData(new Uint8ClampedArray(chunk, at + 8, w * h * 4), w, h), x, y);
        at += 8 + w * h * 4;
      }
      // The backend holds back further pictures until this one is drawn.
      this.message(8);
    } else if (kind === 3) {
      this.canvas.style.cursor = data.getUint8(1) ? "default" : "none";
    } else if (kind === 4) {
      this.pointer(u16(1), u16(3), new ImageData(new Uint8ClampedArray(chunk, 9), u16(5), u16(7)));
    }
  }

  private pointer(x: number, y: number, image: ImageData): void {
    const picture = document.createElement("canvas");
    picture.width = image.width;
    picture.height = image.height;
    picture.getContext("2d")!.putImageData(image, 0, 0);
    const ratio = devicePixelRatio;
    const at = `${Math.floor(x / ratio)} ${Math.floor(y / ratio)}`;
    this.canvas.style.cursor = `image-set(url("${picture.toDataURL()}") ${ratio}x) ${at}, default`;
  }

  private message(...bytes: number[]): void {
    this.send(Uint8Array.from(bytes));
  }

  /** Lock keys change on this side too, so their state is sent instead of the key. */
  private syncLocks(e: KeyboardEvent | MouseEvent): void {
    const locks = lockKeys.reduce((all, name, i) => all | (e.getModifierState(name) ? 1 << i : 0), 0);
    if (locks !== this.locks) this.message(7, (this.locks = locks));
  }

  private key(e: KeyboardEvent, down: boolean): void {
    if (e.defaultPrevented) return;
    e.preventDefault();
    if (this.keysyms) return this.keysym(e, down);
    this.syncLocks(e);
    if (lockKeys.includes(e.code)) return;
    const code = scanCodes[e.code];
    if (code) return this.message(1, (down ? 1 : 0) | (code > 0xff ? 2 : 0), code & 0xff);
    // On-screen keyboards may name only the character.
    const c = [...e.key].length === 1 ? e.key.codePointAt(0)! : 0;
    if (c) this.message(5, down ? 1 : 0, c & 0xff, (c >> 8) & 0xff, (c >> 16) & 0xff, 0);
  }

  private move(e: MouseEvent): void {
    const { left, top, width, height } = this.canvas.getBoundingClientRect();
    if (!width || !height) return;
    const place = (at: number, size: number, pixels: number) =>
      Math.max(0, Math.min(pixels - 1, Math.floor((at / size) * pixels)));
    const x = place(e.clientX - left, width, this.canvas.width);
    const y = place(e.clientY - top, height, this.canvas.height);
    this.message(2, x & 0xff, x >> 8, y & 0xff, y >> 8);
  }

  private keysym(e: KeyboardEvent, down: boolean): void {
    // Windows presses Ctrl along with AltGr, which would turn the character into a shortcut.
    if (down && e.key === "AltGraph") this.tell("ControlLeft", 0, false);
    this.tell(e.code || e.key, symbol(e), down);
  }

  private tell(key: string, symbol: number, down: boolean): void {
    const sym = this.held.get(key) ?? (down ? symbol : 0);
    if (!sym) return;
    if (down) this.held.set(key, sym);
    else this.held.delete(key);
    this.message(5, down ? 1 : 0, sym & 0xff, (sym >> 8) & 0xff, (sym >> 16) & 0xff, sym >>> 24);
  }

  private press(e: MouseEvent, down: boolean): void {
    e.preventDefault();
    if (down) this.canvas.focus();
    this.syncLocks(e);
    this.move(e);
    this.message(3, e.button, down ? 1 : 0);
  }

  /** A notch is 120 units there and 100 pixels or 3 lines here. */
  private scroll(e: WheelEvent): void {
    e.preventDefault();
    const unit = e.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? 1.2 : 40;
    this.wheel.x += e.deltaX * unit;
    this.wheel.y -= e.deltaY * unit;
    for (const axis of ["x", "y"] as const) {
      const units = Math.max(-240, Math.min(240, Math.trunc(this.wheel[axis])));
      this.wheel[axis] = Math.abs(this.wheel[axis]) > 240 ? 0 : this.wheel[axis] - units;
      if (units) this.message(4, axis === "y" ? 1 : 0, units & 0xff, (units >> 8) & 0xff);
    }
  }
}
