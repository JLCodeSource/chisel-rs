<script lang="ts">
  // The side panel for the selected object: the one place a link or a node is edited, opened
  // the same way from a row, a card or the map.
  import type { Snippet } from "svelte";
  import Button from "./Button.svelte";
  import { t } from "../i18n/index.ts";

  interface Props {
    title: string;
    subtitle?: string;
    onclose?: () => void;
    children?: Snippet;
  }

  let { title, subtitle, onclose, children }: Props = $props();
  const id = $props.id();
</script>

<aside class="inspector" aria-labelledby={id}>
  <header>
    <div>
      {#if subtitle}<p class="subtitle">{subtitle}</p>{/if}
      <h2 {id}>{title}</h2>
    </div>
    {#if onclose}
      <Button label={t("inspector.close")} icon="×" iconOnly variant="quiet" onclick={onclose} />
    {/if}
  </header>
  <div class="body">
    {#if children}{@render children()}{/if}
  </div>
</aside>

<style>
  .inspector {
    display: grid;
    grid-template-rows: auto 1fr;
    gap: var(--space-4);
    padding: var(--space-4);
    border-inline-start: var(--line-hairline) solid var(--color-border);
    background: var(--color-surface-raised);
    overflow: auto;
  }
  header {
    display: flex;
    align-items: start;
    justify-content: space-between;
    gap: var(--space-2);
  }
  h2 {
    margin: 0;
    font-size: var(--font-size-section);
    font-weight: var(--weight-semibold);
    line-height: var(--leading-tight);
  }
  .subtitle {
    margin: 0;
    color: var(--color-text-muted);
    font-size: var(--font-size-caption);
  }
  .body {
    display: grid;
    align-content: start;
    gap: var(--space-4);
  }
</style>
