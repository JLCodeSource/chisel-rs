<script lang="ts">
  // A modal dialog: labelled by its title, focus moved in when it opens, kept inside while it
  // is open, closed by Escape or its button, and given back to what opened it.
  import type { Snippet } from "svelte";
  import Button from "./Button.svelte";
  import { focusFirst, rememberFocus, trapTab } from "./focus.ts";
  import { t } from "../i18n/index.ts";

  interface Props {
    open?: boolean;
    title: string;
    /** Centred, or a sheet from the bottom or the inline end. */
    placement?: "center" | "bottom" | "end";
    onclose?: () => void;
    children?: Snippet;
    actions?: Snippet;
  }

  let { open = false, title, placement = "center", onclose, children, actions }: Props = $props();
  const id = $props.id();
  let panel = $state<HTMLElement>();

  $effect(() => {
    if (!open || !panel) return;
    const restore = rememberFocus();
    focusFirst(panel, panel.querySelector<HTMLElement>("[data-autofocus]"));
    return restore;
  });

  function onkeydown(event: KeyboardEvent) {
    if (!open || !panel) return;
    if (event.key === "Escape") {
      event.preventDefault();
      onclose?.();
    } else trapTab(event, panel);
  }
</script>

<svelte:window {onkeydown} />

{#if open}
  <div class="backdrop {placement}">
    <div bind:this={panel} class="dialog {placement}" role="dialog" aria-modal="true" aria-labelledby={id} tabindex="-1">
      <header>
        <h2 {id}>{title}</h2>
        <Button label={t("dialog.close")} icon="×" iconOnly variant="quiet" onclick={onclose} />
      </header>
      <div class="body">
        {#if children}{@render children()}{/if}
      </div>
      {#if actions}
        <footer>{@render actions()}</footer>
      {/if}
    </div>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: var(--layer-overlay);
    display: grid;
    place-items: center;
    padding: var(--space-4);
    background: color-mix(in srgb, var(--color-surface-sunken) 70%, transparent);
    animation: fade var(--duration-state) var(--easing-enter);
  }
  .backdrop.bottom {
    place-items: end stretch;
    padding: 0;
  }
  .backdrop.end {
    place-items: stretch end;
    padding: 0;
  }
  .dialog {
    display: grid;
    gap: var(--space-4);
    inline-size: min(100%, calc(var(--space-8) * 8));
    max-block-size: calc(100dvh - var(--space-6));
    overflow: auto;
    padding: var(--space-5);
    border: var(--line-hairline) solid var(--color-border);
    border-radius: var(--radius-card);
    background: var(--color-surface-raised);
    box-shadow: var(--shadow-overlay);
    animation: rise var(--duration-state) var(--easing-enter);
  }
  .dialog.bottom {
    inline-size: 100%;
    border-end-start-radius: 0;
    border-end-end-radius: 0;
    animation-name: from-bottom;
  }
  .dialog.end {
    block-size: 100dvh;
    max-block-size: none;
    border-start-end-radius: 0;
    border-end-end-radius: 0;
    animation-name: from-end;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }
  h2 {
    margin: 0;
    font-size: var(--font-size-section);
    font-weight: var(--weight-medium);
    line-height: var(--leading-tight);
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-2);
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
  @keyframes rise {
    from {
      opacity: 0;
      scale: 0.98;
    }
  }
  @keyframes from-bottom {
    from {
      translate: 0 100%;
    }
  }
  @keyframes from-end {
    from {
      translate: 100% 0;
    }
  }
</style>
