// Focus handling shared by the modal components: what can take focus inside an element, and
// Tab kept inside a modal while it is open (decision 0010 section 11: no traps that cannot be
// left, so every modal also closes on Escape).

const FOCUSABLE = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type='hidden'])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "[tabindex]:not([tabindex='-1'])",
].join(", ");

/** The elements inside `root` that Tab reaches, in document order. */
export function focusables(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => !el.hasAttribute("inert"));
}

/** Focus the first focusable element inside `root`, or `root` itself. */
export function focusFirst(root: HTMLElement, preferred?: HTMLElement | null) {
  (preferred ?? focusables(root)[0] ?? root).focus();
}

/** On Tab, wrap focus from the last element to the first, and back on Shift Tab. */
export function trapTab(event: KeyboardEvent, root: HTMLElement) {
  if (event.key !== "Tab") return;
  const items = focusables(root);
  if (items.length === 0) {
    event.preventDefault();
    root.focus();
    return;
  }
  const first = items[0]!;
  const last = items[items.length - 1]!;
  const active = document.activeElement;
  if (event.shiftKey && (active === first || !root.contains(active))) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && (active === last || !root.contains(active))) {
    event.preventDefault();
    first.focus();
  }
}

/** Remember what had focus, and give it back later. */
export function rememberFocus(): () => void {
  const opener = document.activeElement as HTMLElement | null;
  return () => {
    if (opener && opener.isConnected) opener.focus();
  };
}

/** A modal's keys: Escape closes it, Tab stays inside it. */
export function modalKeydown(event: KeyboardEvent, root: HTMLElement, onclose?: () => void) {
  if (event.key === "Escape") {
    event.preventDefault();
    onclose?.();
  } else trapTab(event, root);
}
