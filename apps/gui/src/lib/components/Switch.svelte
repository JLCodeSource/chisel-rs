<script lang="ts">
  // On and off, shown by position and by word. A change that needs a reconnect says so in its
  // help text before it happens.
  import { t } from "../i18n/index.ts";

  interface Props {
    label: string;
    checked?: boolean;
    disabled?: boolean;
    onchange?: (checked: boolean) => void;
  }

  let { label, checked = $bindable(false), disabled = false, onchange }: Props = $props();
  const id = $props.id();

  function toggle() {
    checked = !checked;
    onchange?.(checked);
  }
</script>

<button
  type="button"
  role="switch"
  class="switch"
  aria-checked={checked ? "true" : "false"}
  aria-labelledby="{id}-label"
  {disabled}
  onclick={toggle}
>
  <span class="track" aria-hidden="true"><span class="thumb"></span></span>
  <span id="{id}-label" class="label">{label}</span>
  <span class="state">{checked ? t("switch.on") : t("switch.off")}</span>
</button>

<style>
  .switch {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    min-block-size: var(--size-target);
    padding: 0;
    border: 0;
    background: none;
    color: var(--color-text);
    font: inherit;
    cursor: pointer;
  }
  .track {
    position: relative;
    inline-size: var(--space-6);
    block-size: var(--space-4);
    border: var(--line-hairline) solid var(--color-border-strong);
    border-radius: var(--space-4);
    background: var(--color-surface);
    transition: background-color var(--duration-feedback) var(--easing-enter);
  }
  .thumb {
    position: absolute;
    inset-block-start: 50%;
    inset-inline-start: var(--line-focus);
    inline-size: var(--space-3);
    block-size: var(--space-3);
    border-radius: 50%;
    background: var(--color-border-strong);
    translate: 0 -50%;
    transition:
      translate var(--duration-feedback) var(--easing-move),
      background-color var(--duration-feedback) var(--easing-enter);
  }
  [aria-checked="true"] .track {
    border-color: var(--color-accent);
    background: var(--color-accent);
  }
  [aria-checked="true"] .thumb {
    background: var(--color-on-accent);
    translate: calc(var(--space-6) - var(--space-3) - var(--line-focus) * 3) -50%;
  }
  .state {
    color: var(--color-text-muted);
    font-size: var(--font-size-caption);
    min-inline-size: var(--space-5);
  }
  .switch:disabled {
    cursor: not-allowed;
    opacity: 0.5;
  }
  :global([dir="rtl"]) [aria-checked="true"] .thumb {
    translate: calc(-1 * (var(--space-6) - var(--space-3) - var(--line-focus) * 3)) -50%;
  }
</style>
