/// Moving the widget by dragging it.
///
/// Every part of the widget that isn't a control drags it, padding and gaps
/// included, so there's no hunting for a grab spot. A control (the record
/// button, the gear, a clickable progress bar) drags too once the pointer
/// moves past a small threshold while pressed; a press that stays put is
/// still an ordinary click. Fields you type or pick in never drag. Keyboard
/// use and button sizes are untouched.

/// Pixels the pointer must travel while pressed on a control before the
/// press becomes a drag. Small enough to feel immediate, big enough that a
/// slightly shaky click is still a click.
export const DRAG_THRESHOLD_PX = 4;

/// Clickable things: pressing one waits to see if it's a click or a drag.
const CONTROL = 'button, a[href], summary, label, [role="button"], [role="menuitem"], [role="option"], [data-drag="control"]';

/// Things you type in, pick in or select text in: never a drag.
const NO_DRAG = 'input, textarea, select, [contenteditable=""], [contenteditable="true"], [data-drag="none"]';

export type DragKind = "drag" | "control" | "none";

export function dragKind(target: EventTarget | null): DragKind {
  if (!(target instanceof Element)) return "drag";
  if (target.closest(NO_DRAG)) return "none";
  if (target.closest(CONTROL)) return "control";
  return "drag";
}

export function pastThreshold(dx: number, dy: number, threshold = DRAG_THRESHOLD_PX): boolean {
  return dx * dx + dy * dy > threshold * threshold;
}

/// For the widget's outermost element, in the capture phase, so it sees
/// presses even on buttons that stop propagation. `begin` starts the
/// native window drag; it must run while the button is still down.
export function handleWidgetMouseDown(e: MouseEvent, begin: () => void) {
  if (e.button !== 0 || e.buttons !== 1) return;
  const kind = dragKind(e.target);
  if (kind === "none") return;
  if (kind === "drag") {
    begin();
    return;
  }

  // A control: a click unless the pointer moves first.
  const x0 = e.screenX;
  const y0 = e.screenY;
  const cleanup = () => {
    window.removeEventListener("mousemove", onMove, true);
    window.removeEventListener("mouseup", cleanup, true);
  };
  const onMove = (move: MouseEvent) => {
    if ((move.buttons & 1) === 0) {
      cleanup();
      return;
    }
    if (!pastThreshold(move.screenX - x0, move.screenY - y0)) return;
    cleanup();
    swallowNextClick();
    begin();
  };
  window.addEventListener("mousemove", onMove, true);
  window.addEventListener("mouseup", cleanup, true);
}

/// The press turned into a drag, so the click that may follow the release
/// mustn't also press the button. macOS usually keeps the release itself
/// once a window drag starts; this covers the times it doesn't.
function swallowNextClick() {
  const swallow = (click: MouseEvent) => {
    click.preventDefault();
    click.stopPropagation();
    done();
  };
  const done = () => {
    window.removeEventListener("click", swallow, true);
    window.removeEventListener("mousedown", done, true);
    clearTimeout(timer);
  };
  const timer = setTimeout(done, 1000);
  window.addEventListener("click", swallow, true);
  // The next press is a fresh gesture; let its click through.
  window.addEventListener("mousedown", done, true);
}
