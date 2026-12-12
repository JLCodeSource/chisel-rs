<script lang="ts">
  // Always present: links, VPN, traffic, and the open draft with its edit count. Changes are
  // announced politely.
  import StatusMark from "../components/StatusMark.svelte";
  import type { Status } from "../components/status.ts";
  import { t } from "../i18n/index.ts";

  interface Item {
    id: string;
    status: Status;
    label: string;
  }

  interface Props {
    items: Item[];
    traffic?: string;
    draftEdits?: number;
    ondraft?: () => void;
  }

  let { items, traffic, draftEdits, ondraft }: Props = $props();
</script>

<div class="statusbar" role="status" aria-live="polite" aria-label={t("shell.status")}>
  <ul>
    {#each items as item (item.id)}
      <li><StatusMark status={item.status} label={item.label} /></li>
    {/each}
    {#if traffic}<li class="traffic mono">{traffic}</li>{/if}
  </ul>
  {#if draftEdits !== undefined}
    <button type="button" class="draft" onclick={ondraft}>
      {t("shell.draft", { count: draftEdits })}<span aria-hidden="true">▸</span>
    </button>
  {/if}
</div>

<style>
  .statusbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    min-block-size: var(--size-row);
    padding: 0 var(--space-3);
    border-block-start: var(--line-hairline) solid var(--color-border);
    background: var(--color-surface-raised);
    font-size: var(--font-size-caption);
  }
  ul {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1) var(--space-4);
    margin: 0;
    padding: 0;
    list-style: none;
    min-inline-size: 0;
  }
  .traffic {
    color: var(--color-text-muted);
  }
  .draft {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    min-block-size: var(--size-target);
    padding: 0 var(--space-2);
    border: 0;
    border-radius: var(--radius-control);
    background: none;
    color: var(--color-accent);
    font: inherit;
    font-weight: var(--weight-medium);
    white-space: nowrap;
    cursor: pointer;
  }
  .draft:hover {
    background: var(--color-accent-tint);
  }
</style>
