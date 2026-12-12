// The command palette's model: commands and objects, found by words typed in any order.

export interface Command {
  id: string;
  label: string;
  /** Where it belongs ("Links", "Fleet"), shown beside it. */
  group?: string;
}

/**
 * The commands whose label contains every word of `query`, case ignored. A label that starts
 * with the first word comes first, then one with a word that starts with it, then the rest;
 * ties keep their order.
 */
export function filterCommands<T extends Command>(commands: readonly T[], query: string): T[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const [first] = words;
  if (!first) return [...commands];
  return commands
    .map((command, index) => ({ command, index, label: command.label.toLowerCase() }))
    .filter(({ label }) => words.every((w) => label.includes(w)))
    .map((entry) => ({
      ...entry,
      rank: entry.label.startsWith(first) ? 0 : entry.label.split(/[\s\-_/.]+/).some((w) => w.startsWith(first)) ? 1 : 2,
    }))
    .sort((a, b) => a.rank - b.rank || a.index - b.index)
    .map(({ command }) => command);
}
