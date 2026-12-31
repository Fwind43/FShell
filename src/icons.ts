/** Line icons on a 16 pixel grid, drawn in the current text colour unless they have a tint. */
const paths = {
  menu: "M2.5 4h11M2.5 8h11M2.5 12h11",
  plus: "M8 3v10M3 8h10",
  home: "M2 8l6-5.5L14 8M4 6.5v7h8v-7M6.5 13.5v-4h3v4",
  import: "M8 2.5v7M5 6.5l3 3 3-3M2.5 10.5v3h11v-3",
  close: "M4 4l8 8M12 4l-8 8",
  more: "M3.5 8h.01M8 8h.01M12.5 8h.01",
  terminal: "M2 3h12v10H2zM4.5 6l2 2-2 2M8.5 10h3",
  server: "M2.5 2.5h11v4.5h-11zM2.5 9h11v4.5h-11zM5 4.75h.01M5 11.25h.01",
  macro: "M2 2.5h12v11H2zM8 5a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
  desktop: "M2 3h12v8.5h-12zM8 11.5v2.5M5 14h6",
  serial: "M5 2v3M11 2v3M3.5 5h9v3a4.5 4.5 0 0 1-9 0zM8 12.5V15",
  folder: "M2 4h4l1.5 2H14v7H2z",
  file: "M4 2h5l3 3v9H4zM9 2v3h3",
  upload: "M8 10V2.5M5 5.5l3-3 3 3M2.5 10.5v3h11v-3",
  "upload-folder": "M2 4h4l1.5 2H14v7H2zM8 11.5v-3.5M6.5 9.5L8 8l1.5 1.5",
  "new-folder": "M2 4h4l1.5 2H14v7H2zM8 7.8v3.6M6.2 9.6h3.6",
  forward: "M2 5.5h11M10 2.5l3 3-3 3M14 11H3M6 8.5L3 11l3 2.5",
  "type-in-all": "M1.5 2.5h5v4h-5zM9.5 2.5h5v4h-5zM1.5 9.5h5v4h-5zM9.5 9.5h5v4h-5zM3 4.5h2M11 4.5h2M3 11.5h2M11 11.5h2",
  look: "M1.5 13L5.5 3l4 10M3 9.5h5M14.5 8v5M14.5 10.5a2 2.5 0 1 0-4 0 2 2.5 0 1 0 4 0",
  search: "M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9zM10.5 10.5L14 14",
  key: "M5 7.5a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM7.2 8.3L13.5 2M11 4.5l2 2",
  up: "M8 13V3M4 7l4-4 4 4",
  down: "M8 3v10M4 9l4 4 4-4",
  side: "M2.5 3h11v10h-11zM6.5 3v10",
  chevron: "M6 4l4 4-4 4",
  "split-right": "M2 3h12v10H2zM8 3v10",
  "split-down": "M2 3h12v10H2zM2 8h12",
  refresh: "M13 8a5 5 0 1 1-1.5-3.5L13 6M13 2.5V6H9.5",
} as const;

export type IconName = keyof typeof paths;

/** Icons that stand for a thing rather than an action get a colour of their own. See style.css. */
const tints: Partial<Record<IconName, "blue" | "amber" | "red" | "violet" | "green">> = {
  terminal: "green",
  server: "blue",
  desktop: "violet",
  serial: "amber",
  folder: "amber",
  "upload-folder": "amber",
  "new-folder": "amber",
  file: "blue",
  "split-right": "blue",
  "split-down": "blue",
  "type-in-all": "violet",
  macro: "red",
  key: "amber",
};

export function icon(name: IconName): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  const path = document.createElementNS(ns, "path");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  const tint = tints[name];
  if (tint) svg.dataset.tint = tint;
  path.setAttribute("d", paths[name]);
  svg.append(path);
  return svg;
}

/** Puts icons into static markup: `<button data-icon="folder">`. */
export function drawIcons(root: ParentNode = document): void {
  for (const el of root.querySelectorAll<HTMLElement>("[data-icon]")) {
    el.prepend(icon(el.dataset.icon as IconName));
    el.removeAttribute("data-icon");
  }
}
