// The status vocabulary (decision 0010 section 10, "Never colour alone"): every status has a
// shape and a word as well as a colour role.
import { t } from "../i18n/index.ts";

export const STATUSES = ["up", "degraded", "down", "off", "pending", "unknown"] as const;

export type Status = (typeof STATUSES)[number];

export type StatusRole = "ok" | "warn" | "danger" | "info" | "unknown";

const LOOKS: Record<Status, { glyph: string; role: StatusRole }> = {
  up: { glyph: "●", role: "ok" },
  degraded: { glyph: "◐", role: "warn" },
  down: { glyph: "○", role: "danger" },
  off: { glyph: "○", role: "unknown" },
  pending: { glyph: "◔", role: "info" },
  unknown: { glyph: "◌", role: "unknown" },
};

export interface StatusLook {
  glyph: string;
  role: StatusRole;
  word: string;
}

/** The glyph, colour role and word that show `status`. */
export function statusLook(status: Status): StatusLook {
  return { ...LOOKS[status], word: t(`status.${status}`) };
}
