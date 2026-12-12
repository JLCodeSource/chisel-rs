<script lang="ts">
  // An empty screen says what it is for and offers its first action.
  import Button from "./Button.svelte";

  interface Props {
    title: string;
    body: string;
    actionLabel?: string;
    onaction?: () => void;
    /** The heading level that fits where the state sits. */
    level?: 2 | 3 | 4;
  }

  let { title, body, actionLabel, onaction, level = 2 }: Props = $props();
</script>

<div class="empty">
  <svelte:element this={`h${level}`} class="title">{title}</svelte:element>
  <p class="body">{body}</p>
  {#if actionLabel}
    <Button label={actionLabel} variant="primary" onclick={onaction} />
  {/if}
</div>

<style>
  .empty {
    display: grid;
    justify-items: center;
    gap: var(--space-3);
    padding: var(--space-7) var(--space-5);
    text-align: center;
  }
  .title {
    margin: 0;
    font-size: var(--font-size-section);
    font-weight: var(--weight-medium);
    line-height: var(--leading-tight);
  }
  .body {
    max-inline-size: var(--measure);
    margin: 0;
    color: var(--color-text-muted);
  }
</style>
