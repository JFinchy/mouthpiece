# Drag the widget from anywhere

Branch: `widget-drag`
Files changed: `src/widgetDrag.ts` (new), `src/WidgetView.tsx`, `e2e/widget-drag.spec.ts`

## What to verify

The widget used to drag only from a few inner spots (status text, waveform, caption), so its padding and gaps were dead and Pill and Minimal were nearly all button. Now any non-button spot drags, and a button drags too once you move more than 4 px while pressing. The browser tests fake the window drag, so only the real app can show that macOS actually moves the window and that clicks still land.

## Steps

1. Right-click the widget → Style → Compact. Press on the very edge of the widget (the padding) and drag: it moves.
2. Same with Detailed, Live caption, Two-line and Pill: grab the padding, the gap between buttons, the caption text and the waveform. Each one moves the widget.
3. Minimal: press on the button and drag. The widget moves and recording does **not** start.
4. In every style, plain-click the record button: recording starts. Click it again: it stops and pastes. A click with a tiny wobble still counts as a click.
5. Click the gear: Settings opens. Click ⌄: the menu opens. Press either one and drag: the widget moves and neither opens.
6. While it says Refining, click the violet bar: it pastes as-is. Press the bar and drag: the widget moves and refining carries on.
7. Hover to open the flyout panel. Its buttons (mode pills, mic) still click normally.
8. Notch style: pressing and dragging does nothing. It stays docked under the menu bar.
9. Quit and reopen: the widget comes back where you dragged it.

## Pass criteria

Every style except Notch moves from any spot that isn't a field. Buttons still do their job on a plain click and move the widget, without clicking, on a drag.
