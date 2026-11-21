// One look for errors everywhere: a warning icon, a short headline, and the
// rest as quieter detail. Backend messages are written as sentences ("No
// speech detected. Check that the right microphone is selected."), so the
// first sentence is the headline.

/// Tidies a raw error for people: drops "(os error 13)"-style codes,
/// capitalizes the first letter, ends with a full stop.
export function tidyError(raw: string): string {
  let text = raw
    .replace(/^Error:\s*/i, "")
    .replace(/\s*\((?:os )?error \d+\)/gi, "")
    .replace(/\s+/g, " ")
    .trim();
  if (!text) return "Something went wrong.";
  text = text[0].toUpperCase() + text.slice(1);
  if (!/[.!?…)]$/.test(text)) text += ".";
  return text;
}

/// "No speech detected. Check the mic." → headline "No speech detected",
/// detail "Check the mic." A message that's one sentence is all headline.
export function splitError(raw: string): { headline: string; detail: string | null } {
  const text = tidyError(raw);
  const match = /^(.{6,90}?[.!?])\s+(\S.*)$/s.exec(text);
  if (!match) return { headline: text.replace(/\.$/, ""), detail: null };
  return { headline: match[1].replace(/\.$/, ""), detail: match[2] };
}

export function ErrorIcon({ className = "" }: { className?: string }) {
  return (
    <svg
      className={`dw-error-icon ${className}`}
      viewBox="0 0 16 16"
      width="14"
      height="14"
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
    >
      <circle cx="8" cy="8" r="6.6" />
      <path d="M8 4.6v4.1" />
      <circle cx="8" cy="11.2" r="0.35" fill="currentColor" />
    </svg>
  );
}

/// An error in the widget: icon, headline, then the detail. `lines` caps
/// how many lines the detail may take.
export function ErrorNote({ text, lines = 4, className = "" }: { text: string; lines?: number; className?: string }) {
  const { headline, detail } = splitError(text);
  return (
    <span className={`dw-error-note ${className}`} role="alert" data-testid="error-note">
      <ErrorIcon />
      <span className="dw-error-copy">
        <span className="dw-error-headline">{headline}</span>
        {detail && (
          <span className="dw-error-detail" style={{ WebkitLineClamp: lines }}>
            {detail}
          </span>
        )}
      </span>
    </span>
  );
}
