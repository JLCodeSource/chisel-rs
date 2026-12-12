<script lang="ts">
  // A status: a shape, a word and a colour, never the colour alone.
  import { type Status, statusLook } from "./status.ts";

  interface Props {
    status: Status;
    /** Words of its own ("3 links up"); the status word is still read out first. */
    label?: string;
  }

  let { status, label }: Props = $props();
  const look = $derived(statusLook(status));
</script>

<span class="status-mark role-{look.role}">
  <span class="glyph" aria-hidden="true">{look.glyph}</span>
  {#if label}
    <span class="visually-hidden">{look.word}:</span>
    <span class="word">{label}</span>
  {:else}
    <span class="word">{look.word}</span>
  {/if}
</span>

<style>
  .status-mark {
    display: inline-flex;
    align-items: baseline;
    gap: var(--space-1);
    white-space: nowrap;
  }
  .glyph {
    color: var(--mark);
    line-height: 1;
  }
  .role-ok {
    --mark: var(--color-ok);
  }
  .role-warn {
    --mark: var(--color-warn);
  }
  .role-danger {
    --mark: var(--color-danger);
  }
  .role-info {
    --mark: var(--color-info);
  }
  .role-unknown {
    --mark: var(--color-unknown);
  }
</style>
