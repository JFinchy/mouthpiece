// What the prompter window and its Settings page share with `prompter.rs`.

export type PrompterMode = "follow" | "voice" | "steady";
export type PrompterPlacement = "notch" | "floating" | "fullscreen";

export type PrompterSettings = {
  mode: PrompterMode;
  placement: PrompterPlacement;
  words_per_minute: number;
  font_size: number;
  only_my_voice: boolean;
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
};

export type PrompterData = PrompterProgress & {
  tokens: PrompterToken[];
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
