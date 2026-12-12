<script lang="ts">
  // A button says what it does ("Disconnect", "Deploy to 37 nodes"), never "OK". One primary
  // button per view; destructive ones state their effect. Busy keeps focus and says so.
  import type { Snippet } from "svelte";
  import { t } from "../i18n/index.ts";

  interface Props {
    label: string;
    variant?: "primary" | "secondary" | "quiet" | "destructive";
    type?: "button" | "submit";
    disabled?: boolean;
    busy?: boolean;
    /** A glyph drawn before the label, hidden from screen readers. */
    icon?: string;
    /** Draw the icon alone: the label becomes the accessible name and the tooltip. */
    iconOnly?: boolean;
    onclick?: (event: MouseEvent) => void;
    children?: Snippet;
  }

  let {
    label,
    variant = "secondary",
    type = "button",
    disabled = false,
    busy = false,
    icon,
    iconOnly = false,
    onclick,
    children,
  }: Props = $props();

  function handle(event: MouseEvent) {
    if (busy || disabled) {
      event.preventDefault();
      return;
    }
    onclick?.(event);
  }
</script>

<button
  {type}
  class="button {variant}"
  class:icon-only={iconOnly}
  {disabled}
  aria-busy={busy ? "true" : undefined}
  aria-disabled={busy ? "true" : undefined}
  aria-label={iconOnly ? label : undefined}
  title={iconOnly ? label : undefined}
  onclick={handle}
>
  {#if busy}
    <span class="spinner" aria-hidden="true"></span>
  {:else if icon}
    <span class="icon" aria-hidden="true">{icon}</span>
  {/if}
  {#if children}
    {@render children()}
  {:else if !iconOnly}
    <span>{label}</span>
  {/if}
  {#if busy}
    <span class="visually-hidden">{t("button.busy")}</span>
  {/if}
</button>

<style>
  .button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    min-block-size: max(var(--size-control), var(--size-target));
    min-inline-size: var(--size-target);
    padding: 0 var(--space-control-x);
    border: var(--line-hairline) solid var(--color-border-strong);
    border-radius: var(--radius-control);
    background: var(--color-surface);
    color: var(--color-text);
    font: inherit;
    font-weight: var(--weight-medium);
    line-height: var(--leading-tight);
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--duration-feedback) var(--easing-enter),
      border-color var(--duration-feedback) var(--easing-enter),
      scale var(--duration-feedback) var(--easing-enter);
  }
  .button:hover {
    background: var(--color-surface-raised);
  }
  .button:active:not(:disabled, [aria-disabled="true"]) {
    scale: 0.98;
  }
  .primary {
    border-color: var(--color-accent);
    background: var(--color-accent);
    color: var(--color-on-accent);
  }
  .primary:hover {
    border-color: var(--color-accent-hover);
    background: var(--color-accent-hover);
  }
  .quiet {
    border-color: transparent;
    background: transparent;
    color: var(--color-accent);
  }
  .quiet:hover {
    background: var(--color-accent-tint);
  }
  .destructive {
    border-color: var(--color-danger);
    background: var(--color-danger);
    color: var(--color-on-danger);
  }
  .destructive:hover {
    border-color: var(--color-danger-hover);
    background: var(--color-danger-hover);
  }
  .button:disabled {
    cursor: not-allowed;
    opacity: 0.5;
  }
  .button[aria-busy="true"] {
    cursor: progress;
  }
  .icon-only {
    padding: 0;
    min-inline-size: max(var(--size-control), var(--size-target));
  }
  .icon {
    font-size: var(--font-size-emphasis);
    line-height: 1;
  }
  .spinner {
    inline-size: var(--space-4);
    block-size: var(--space-4);
    border: var(--line-focus) solid currentColor;
    border-inline-end-color: transparent;
    border-radius: 50%;
    animation: spin calc(var(--duration-view) * 2) linear infinite;
  }
  @keyframes spin {
    to {
      rotate: 1turn;
    }
  }
</style>
