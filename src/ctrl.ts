/** The on-screen Ctrl key applies to the next key only, as touch keyboards have none. */
let armed = false;
let listener: (armed: boolean) => void = () => {};

export const ctrlArmed = () => armed;

export function onCtrl(next: (armed: boolean) => void): void {
  listener = next;
}

export function setCtrl(on: boolean): void {
  if (on === armed) return;
  armed = on;
  listener(on);
}

export function withCtrl(text: string): string {
  // Longer text is a paste or a reply from the terminal itself.
  if (!armed || text.length !== 1) return text;
  setCtrl(false);
  if (text === " ") return "\0";
  if (text === "?") return "\x7f";
  const code = text.toUpperCase().charCodeAt(0);
  return code >= 64 && code < 96 ? String.fromCharCode(code & 31) : text;
}
