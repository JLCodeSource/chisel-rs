<script lang="ts" generics="Row extends { id: string }">
  // A table of objects: sortable columns that say how they are sorted, selectable rows with
  // labelled checkboxes, numbers in tabular figures and addresses in monospace.
  import { t } from "../i18n/index.ts";

  interface Column {
    key: string;
    label: string;
    sortable?: boolean;
    numeric?: boolean;
    mono?: boolean;
  }

  interface Props {
    caption: string;
    captionHidden?: boolean;
    columns: Column[];
    rows: Row[];
    selectable?: boolean;
    /** The column that names a row, for its checkbox's label; the first column by default. */
    nameKey?: string;
    emptyLabel?: string;
    onselect?: (ids: string[]) => void;
  }

  let {
    caption,
    captionHidden = false,
    columns,
    rows,
    selectable = false,
    nameKey,
    emptyLabel,
    onselect,
  }: Props = $props();

  let sortKey = $state<string | null>(null);
  let descending = $state(false);
  let selected = $state<string[]>([]);

  const cell = (row: Row, key: string) => (row as Record<string, unknown>)[key];

  const sorted = $derived.by(() => {
    if (!sortKey) return rows;
    const key = sortKey;
    const sign = descending ? -1 : 1;
    return [...rows].sort((a, b) => {
      const x = cell(a, key);
      const y = cell(b, key);
      const order = typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y));
      return order * sign;
    });
  });

  const allSelected = $derived(rows.length > 0 && selected.length === rows.length);
  const someSelected = $derived(selected.length > 0 && !allSelected);

  function sortBy(key: string) {
    if (sortKey === key) descending = !descending;
    else {
      sortKey = key;
      descending = false;
    }
  }

  function ariaSort(key: string) {
    if (sortKey !== key) return "none";
    return descending ? "descending" : "ascending";
  }

  function report(next: string[]) {
    // Keep the order of the rows, not of the clicks.
    selected = rows.map((r) => r.id).filter((id) => next.includes(id));
    onselect?.(selected);
  }

  const toggle = (id: string) => report(selected.includes(id) ? selected.filter((s) => s !== id) : [...selected, id]);
  const toggleAll = () => report(allSelected ? [] : rows.map((r) => r.id));
  const rowName = (row: Row) => String(cell(row, nameKey ?? columns[0]?.key ?? "id"));
</script>

<div class="table-wrap">
  <table class="table">
    <caption class:visually-hidden={captionHidden}>{caption}</caption>
    <thead>
      <tr>
        {#if selectable}
          <th scope="col" class="select">
            <input
              type="checkbox"
              aria-label={t("table.selectAll")}
              checked={allSelected}
              indeterminate={someSelected}
              onchange={toggleAll}
            />
          </th>
        {/if}
        {#each columns as column (column.key)}
          <th scope="col" class:numeric={column.numeric} aria-sort={column.sortable ? ariaSort(column.key) : undefined}>
            {#if column.sortable}
              <button
                type="button"
                class="sort"
                class:active={sortKey === column.key}
                class:descending={sortKey === column.key && descending}
                title={t("table.sortBy", { column: column.label })}
                onclick={() => sortBy(column.key)}>{column.label}</button
              >
            {:else}
              {column.label}
            {/if}
          </th>
        {/each}
      </tr>
    </thead>
    <tbody>
      {#each sorted as row (row.id)}
        <tr class:selected={selected.includes(row.id)}>
          {#if selectable}
            <td class="select">
              <input
                type="checkbox"
                aria-label={t("table.selectRow", { name: rowName(row) })}
                checked={selected.includes(row.id)}
                onchange={() => toggle(row.id)}
              />
            </td>
          {/if}
          {#each columns as column (column.key)}
            <td class:numeric={column.numeric} class:mono={column.mono}>{cell(row, column.key)}</td>
          {/each}
        </tr>
      {:else}
        <tr>
          <td class="empty" colspan={columns.length + (selectable ? 1 : 0)}>{emptyLabel ?? t("table.empty")}</td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>

<style>
  .table-wrap {
    overflow-x: auto;
  }
  .table {
    inline-size: 100%;
    border-collapse: collapse;
    font-variant-numeric: tabular-nums;
  }
  caption {
    padding-block-end: var(--space-2);
    font-weight: var(--weight-medium);
    text-align: start;
  }
  th,
  td {
    block-size: var(--size-row);
    padding: var(--space-cell-y) var(--space-cell-x);
    border-block-end: var(--line-hairline) solid var(--color-border);
    text-align: start;
    line-height: var(--leading-tight);
  }
  th {
    color: var(--color-text-muted);
    font-size: var(--font-size-caption);
    font-weight: var(--weight-medium);
    white-space: nowrap;
  }
  .numeric {
    text-align: end;
  }
  .select {
    inline-size: var(--space-6);
  }
  input[type="checkbox"] {
    inline-size: var(--space-4);
    block-size: var(--space-4);
    margin: 0;
    accent-color: var(--color-accent);
  }
  .sort {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    min-block-size: var(--size-target);
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .sort::after {
    content: "↕";
    opacity: 0.6;
  }
  .sort.active {
    color: var(--color-text);
  }
  .sort.active::after {
    content: "↑";
    opacity: 1;
  }
  .sort.active.descending::after {
    content: "↓";
  }
  tbody tr:hover {
    background: var(--color-surface-raised);
  }
  tr.selected,
  tr.selected:hover {
    background: var(--color-accent-tint);
  }
  .empty {
    color: var(--color-text-muted);
    text-align: center;
  }
</style>
