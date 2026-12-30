// What the prompter window and its Settings page share with `prompter.rs`.

export type PrompterMode = "follow" | "voice" | "steady" | "checklist";
export type PrompterPlacement = "notch" | "floating" | "fullscreen";

export type PrompterSettings = {
  mode: PrompterMode;
  placement: PrompterPlacement;
  words_per_minute: number;
  font_size: number;
  only_my_voice: boolean;
  use_model: boolean;
};

export type PrompterToken = {
  text: string;
  cue: boolean;
  heading: boolean;
  break: "none" | "line" | "paragraph";
  page: number;
};

export type PrompterProgress = {
  /** Index of the next token to read. */
  position: number;
  paused: boolean;
  speaking: boolean;
  error: string | null;
  /** Checklist items ticked, in the order they were. */
  ticked: number[];
  /** What is judging the checklist. */
  checking: string;
};

export type PrompterData = PrompterProgress & {
  tokens: PrompterToken[];
  /** A checklist's items; empty for a script. */
  items: string[];
  settings: PrompterSettings;
  inset: number;
  voice_enrolled: boolean;
};

export type PrompterAction =
  | "start"
  | "pause"
  | "toggle"
  | "back"
  | "forward"
  | "restart"
  | "next_page"
  | "previous_page"
  | "close";
