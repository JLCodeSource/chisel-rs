<script lang="ts">
  // A raised surface for one object: its name, its state, and what it holds.
  import type { Snippet } from "svelte";
  import StatusMark from "./StatusMark.svelte";
  import type { Status } from "./status.ts";

  interface Props {
    title: string;
    subtitle?: string;
    status?: Status;
    level?: 2 | 3 | 4;
    children?: Snippet;
  }

  let { title, subtitle, status, level = 3, children }: Props = $props();
  const id = $props.id();
</script>

<section class="card" aria-labelledby={id}>
  <header>
    <svelte:element this={`h${level}`} {id} class="title">{title}</svelte:element>
    {#if status}<StatusMark {status} />{/if}
  </header>
  {#if subtitle}<p class="subtitle">{subtitle}</p>{/if}
  {#if children}{@render children()}{/if}
</section>

<style>
  .card {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-4);
    border: var(--line-hairline) solid var(--color-border);
    border-radius: var(--radius-card);
    background: var(--color-surface-raised);
    box-shadow: var(--shadow-raised);
  }
  header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-3);
  }
  .title {
    margin: 0;
    font-size: var(--font-size-emphasis);
    font-weight: var(--weight-medium);
    line-height: var(--leading-tight);
  }
  .subtitle {
    margin: 0;
    color: var(--color-text-muted);
    font-size: var(--font-size-caption);
  }
</style>
