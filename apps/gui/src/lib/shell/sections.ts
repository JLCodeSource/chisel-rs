// The sections of the shell (decision 0010 section 6.1). Sections appear when they have
// something to show: a new install shows Home, Links and VPN.
import { t } from "../i18n/index.ts";

export interface Section {
  id: string;
  label: string;
  /** Drawn under the section before it, as part of its group. */
  nested?: boolean;
  /** Starts a new group, after a divider. */
  divider?: boolean;
  hidden?: boolean;
}

export interface SectionState {
  /** The node runs extended mode: Networks and Access appear. */
  extended?: boolean;
  /** Extensions are loaded. */
  extensions?: boolean;
  /** A fleet workspace exists on this device. */
  fleet?: boolean;
}

export function sections(state: SectionState = {}): Section[] {
  const fleet = !state.fleet;
  return [
    { id: "home", label: t("section.home") },
    { id: "links", label: t("section.links") },
    { id: "vpn", label: t("section.vpn") },
    { id: "networks", label: t("section.networks"), hidden: !state.extended },
    { id: "access", label: t("section.access"), hidden: !state.extended },
    { id: "extensions", label: t("section.extensions"), hidden: !state.extensions },
    { id: "fleet", label: t("section.fleet"), divider: true, hidden: fleet },
    { id: "topology", label: t("section.topology"), nested: true, hidden: fleet },
    { id: "nodes", label: t("section.nodes"), nested: true, hidden: fleet },
    { id: "changes", label: t("section.changes"), nested: true, hidden: fleet },
    { id: "fleet-access", label: t("section.access"), nested: true, hidden: fleet },
    { id: "audit", label: t("section.audit"), nested: true, hidden: fleet },
    { id: "activity", label: t("section.activity"), divider: true },
  ];
}
