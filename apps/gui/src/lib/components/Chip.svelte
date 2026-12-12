<script lang="ts">
  // A chip names a thing (a label, a group); a query chip is one term of a search, key and
  // value, and can be removed.
  import { t } from "../i18n/index.ts";

  interface Props {
    label: string;
    /** For a query chip: the field the value is matched against. */
    key?: string;
    onremove?: () => void;
  }

  let { label, key, onremove }: Props = $props();
  const name = $derived(key ? `${key}: ${label}` : label);
</script>

<span class="chip" class:query={key}>
  {#if key}<span class="key">{key}:</span>{/if}
  <span class="value">{label}</span>
  {#if onremove}
    <button type="button" class="remove" aria-label={t("chip.remove", { label: name })} onclick={onremove}>
      <span aria-hidden="true">×</span>
    </button>
  {/if}
</span>

<style>
  .chip {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    min-block-size: var(--size-target);
    padding: 0 var(--space-2);
    border: var(--line-hairline) solid var(--color-border);
    border-radius: var(--size-target);
    background: var(--color-surface-raised);
    color: var(--color-text);
    font-size: var(--font-size-caption);
    line-height: var(--leading-tight);
  }
  .key {
    color: var(--color-text-muted);
  }
  .query .value {
    font-family: var(--font-mono);
  }
  .remove {
    display: inline-grid;
    place-items: center;
    inline-size: var(--size-target);
    block-size: var(--size-target);
    margin-inline-end: calc(-1 * var(--space-2));
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: none;
    color: var(--color-text-muted);
    font: inherit;
    font-size: var(--font-size-body);
    cursor: pointer;
  }
  .remove:hover {
    background: var(--color-surface-sunken);
    color: var(--color-text);
  }
</style>
