<script lang="ts">
  // A rule read as a sentence ("ops may reach db on port 5432"), its parts editable in place.
  type Part =
    | { kind: "text"; text: string }
    | { kind: "choice"; id: string; label: string; value: string; options: (string | { value: string; label: string })[] };

  interface Props {
    label: string;
    parts: Part[];
    onchange?: (id: string, value: string) => void;
  }

  let { label, parts, onchange }: Props = $props();
  const option = (o: string | { value: string; label: string }) => (typeof o === "string" ? { value: o, label: o } : o);
</script>

<div class="sentence" role="group" aria-label={label}>
  {#each parts as part, i (i)}
    {#if part.kind === "text"}
      <span class="words">{part.text}</span>
    {:else}
      <select aria-label={part.label} value={part.value} onchange={(e) => onchange?.(part.id, e.currentTarget.value)}>
        {#each part.options.map(option) as o (o.value)}
          <option value={o.value}>{o.label}</option>
        {/each}
      </select>
    {/if}
  {/each}
</div>

<style>
  .sentence {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--space-1) var(--space-2);
    font-size: var(--font-size-emphasis);
  }
  select {
    min-block-size: var(--size-target);
    padding: 0 var(--space-1);
    border: 0;
    border-block-end: var(--line-focus) solid var(--color-accent);
    border-radius: 0;
    background: var(--color-surface-sunken);
    color: var(--color-text);
    font: inherit;
    font-weight: var(--weight-medium);
    cursor: pointer;
  }
</style>
