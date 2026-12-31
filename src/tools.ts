/** The tools panel. Each entry stands for a button elsewhere and is enabled along with it. */
import { $ } from "./dom";

for (const entry of document.querySelectorAll<HTMLButtonElement>("#tools-panel [data-for]")) {
  const target = $<HTMLButtonElement>(entry.dataset.for!);
  const follow = () => (entry.disabled = target.disabled);
  new MutationObserver(follow).observe(target, { attributeFilter: ["disabled"] });
  follow();
  entry.onclick = () => target.click();
}
