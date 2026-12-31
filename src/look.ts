import type { ITerminalOptions, ITheme } from "@xterm/xterm";

/** The first scheme is the default. It is dark even in light mode: most programs pick their colours for a dark terminal. */
export const schemes: Record<string, ITheme> = {
  FShell: { background: "#0f1518", foreground: "#dbe4e2", cursor: "#5ed6a0", selectionBackground: "#2f5a4c" },
  Black: { background: "#000000", foreground: "#e6e6e6", cursor: "#e6e6e6", selectionBackground: "#4d4d4d" },
  "Solarized Dark": {
    background: "#002b36", foreground: "#93a1a1", cursor: "#93a1a1", selectionBackground: "#0f4b5a",
    black: "#073642", red: "#dc322f", green: "#859900", yellow: "#b58900", blue: "#268bd2", magenta: "#d33682", cyan: "#2aa198", white: "#eee8d5",
    brightBlack: "#586e75", brightRed: "#cb4b16", brightGreen: "#859900", brightYellow: "#b58900", brightBlue: "#268bd2", brightMagenta: "#6c71c4", brightCyan: "#2aa198", brightWhite: "#fdf6e3",
  },
  "Solarized Light": {
    background: "#fdf6e3", foreground: "#586e75", cursor: "#586e75", selectionBackground: "#d9d2bd",
    black: "#073642", red: "#dc322f", green: "#859900", yellow: "#b58900", blue: "#268bd2", magenta: "#d33682", cyan: "#2aa198", white: "#eee8d5",
    brightBlack: "#657b83", brightRed: "#cb4b16", brightGreen: "#859900", brightYellow: "#b58900", brightBlue: "#268bd2", brightMagenta: "#6c71c4", brightCyan: "#2aa198", brightWhite: "#93a1a1",
  },
  Dracula: {
    background: "#282a36", foreground: "#f8f8f2", cursor: "#f8f8f2", selectionBackground: "#44475a",
    black: "#21222c", red: "#ff5555", green: "#50fa7b", yellow: "#f1fa8c", blue: "#bd93f9", magenta: "#ff79c6", cyan: "#8be9fd", white: "#f8f8f2",
    brightBlack: "#6272a4", brightRed: "#ff6e6e", brightGreen: "#69ff94", brightYellow: "#ffffa5", brightBlue: "#d6acff", brightMagenta: "#ff92df", brightCyan: "#a4ffff", brightWhite: "#ffffff",
  },
  "One Half Light": {
    background: "#fafafa", foreground: "#383a42", cursor: "#383a42", selectionBackground: "#bfceff",
    black: "#383a42", red: "#e45649", green: "#50a14f", yellow: "#c18401", blue: "#0184bc", magenta: "#a626a4", cyan: "#0997b3", white: "#fafafa",
    brightBlack: "#4f525d", brightRed: "#df6c75", brightGreen: "#98c379", brightYellow: "#e4c07a", brightBlue: "#61afef", brightMagenta: "#c577dd", brightCyan: "#56b5c1", brightWhite: "#ffffff",
  },
};
const light = new Set(["Solarized Light", "One Half Light"]);

const FALLBACK = '"Cascadia Mono", "SF Mono", "DejaVu Sans Mono", Consolas, monospace';
export const MIN_SIZE = 8;
export const MAX_SIZE = 32;

export interface Look {
  /** Empty for the built-in choice. */
  font: string;
  size: number;
  scheme: string;
}

const DEFAULT: Look = { font: "", size: 14, scheme: "FShell" };
const clamp = (size: number) => Math.min(MAX_SIZE, Math.max(MIN_SIZE, Math.round(size)));

function load(): Look {
  try {
    const { font, size, scheme } = JSON.parse(localStorage.getItem("look") ?? "{}") as Partial<Look>;
    return {
      font: typeof font === "string" ? font : DEFAULT.font,
      size: Number.isFinite(size) ? clamp(size!) : DEFAULT.size,
      scheme: typeof scheme === "string" && Object.hasOwn(schemes, scheme) ? scheme : DEFAULT.scheme,
    };
  } catch {
    return { ...DEFAULT };
  }
}

let look = load();
const listeners: (() => void)[] = [];

export const currentLook = (): Readonly<Look> => look;

export const terminalLook = (): Pick<ITerminalOptions, "theme" | "fontFamily" | "fontSize"> => ({
  theme: schemes[look.scheme],
  fontFamily: look.font ? `${JSON.stringify(look.font)}, ${FALLBACK}` : FALLBACK,
  fontSize: look.size,
});

/** The active tab and the space around a terminal take the colours of the terminal. */
function paint(): void {
  const root = document.documentElement;
  const { background, foreground } = schemes[look.scheme];
  root.style.setProperty("--term", background!);
  root.style.setProperty("--term-text", foreground!);
  root.dataset.term = light.has(look.scheme) ? "light" : "dark";
}
paint();

export function onLook(apply: () => void): void {
  listeners.push(apply);
}

/** On a screen with another scale the cells change size but the terminal does not, so nothing else would fit it again. */
function watchScale(): void {
  matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener("change", () => {
    watchScale();
    // xterm measures its cells in its own listener first.
    requestAnimationFrame(() => listeners.forEach((apply) => apply()));
  }, { once: true });
}
watchScale();

export function setLook(change: Partial<Look>): void {
  const next = { ...look, ...change };
  next.size = clamp(next.size);
  if (next.font === look.font && next.size === look.size && next.scheme === look.scheme) return;
  look = next;
  localStorage.setItem("look", JSON.stringify(look));
  paint();
  for (const apply of listeners) apply();
}

export const resetLook = () => setLook(DEFAULT);
/** Steps the text size, or returns to the usual size for 0. */
export const zoom = (step: number) => setLook({ size: step ? look.size + step : DEFAULT.size });
