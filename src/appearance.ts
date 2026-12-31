import { $ } from "./dom";
import { onLanguage, t } from "./i18n";
import { currentLook, MAX_SIZE, MIN_SIZE, onLook, resetLook, schemes, setLook, terminalLook, zoom } from "./look";

const box = $<HTMLDialogElement>("look");
const font = $<HTMLSelectElement>("look-font");
const size = $<HTMLInputElement>("look-size");
const scheme = $<HTMLSelectElement>("look-scheme");
const preview = $("look-preview");

const known = [
  "Cascadia Mono", "Cascadia Code", "Consolas", "Courier New", "Lucida Console", "JetBrains Mono", "Fira Code", "Source Code Pro",
  "Hack", "IBM Plex Mono", "Roboto Mono", "DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono", "Ubuntu Mono", "SF Mono", "Menlo",
  "Monaco", "Maple Mono", "Sarasa Mono SC", "NSimSun",
];
let installed: string[] | undefined;

/** A missing font leaves the width of the generic font it falls back to. */
function findFonts(): string[] {
  const pen = document.createElement("canvas").getContext("2d")!;
  const width = (family: string) => {
    pen.font = `72px ${family}`;
    return pen.measureText("mmmmmmmmlliWQ@").width;
  };
  const generic = ["monospace", "serif"].map((family) => ({ family, plain: width(family) }));
  return known.filter((name) => generic.some(({ family, plain }) => width(`"${name}", ${family}`) !== plain));
}

function fill(): void {
  const look = currentLook();
  const fonts = [...(installed ?? [])];
  if (look.font && !fonts.includes(look.font)) fonts.unshift(look.font);
  font.replaceChildren(new Option(t("Default"), ""), ...fonts.map((name) => new Option(name, name)));
  scheme.replaceChildren(...Object.keys(schemes).map((name) => new Option(t(name), name)));
  show();
}

function show(): void {
  const look = currentLook();
  const { theme, fontFamily, fontSize } = terminalLook();
  font.value = look.font;
  scheme.value = look.scheme;
  // Rewriting the number while it is typed would move the caret.
  if (document.activeElement !== size || size.valueAsNumber !== look.size) size.value = String(look.size);
  preview.style.cssText = `background: ${theme!.background}; color: ${theme!.foreground}; font-size: ${fontSize}px;`;
  preview.style.fontFamily = fontFamily!;
}

size.min = String(MIN_SIZE);
size.max = String(MAX_SIZE);
font.onchange = () => setLook({ font: font.value });
scheme.onchange = () => setLook({ scheme: scheme.value });
// While typing "16" the first digit alone is out of range, so wait for a usable number.
size.oninput = () => {
  if (size.value && size.validity.valid) setLook({ size: size.valueAsNumber });
};
size.onchange = () => {
  if (size.value) setLook({ size: size.valueAsNumber });
  size.value = String(currentLook().size);
};
$("look-reset").onclick = resetLook;
$("look-close").onclick = () => box.close();
onLanguage(fill);
onLook(() => {
  if (box.open) show();
});

export function openLook(): void {
  installed ??= findFonts();
  fill();
  box.showModal();
}
$("open-look").onclick = openLook;

let turned = 0;
$("panes").addEventListener("wheel", (e) => {
  if (!e.ctrlKey) return;
  e.preventDefault();
  e.stopPropagation();
  if (Math.sign(e.deltaY) !== Math.sign(turned)) turned = 0;
  turned += e.deltaY;
  // One notch of a wheel is a step. A touchpad sends many small moves instead.
  if (Math.abs(turned) < 50) return;
  zoom(turned < 0 ? 1 : -1);
  turned = 0;
}, { capture: true, passive: false });
