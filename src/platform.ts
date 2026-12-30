/** Phones have no local shell, serial ports or X server, and no room for split panes. */
export const mobile = /Android|iPhone|iPad/.test(navigator.userAgent);

document.documentElement.classList.toggle("mobile", mobile);
