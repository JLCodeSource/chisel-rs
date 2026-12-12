<script lang="ts">
  // A text field with its label always visible, help below, and an inline error that says
  // what happened and what to do next.
  import type { HTMLInputAttributes } from "svelte/elements";

  interface Props {
    label: string;
    value?: string;
    type?: HTMLInputAttributes["type"];
    help?: string;
    error?: string;
    placeholder?: string;
    required?: boolean;
    disabled?: boolean;
    /** Monospace, for addresses, keys, CIDRs and ports. */
    mono?: boolean;
    autocomplete?: HTMLInputAttributes["autocomplete"];
    oninput?: (value: string) => void;
  }

  let {
    label,
    value = $bindable(""),
    type = "text",
    help,
    error,
    placeholder,
    required = false,
    disabled = false,
    mono = false,
    autocomplete,
    oninput,
  }: Props = $props();

  const id = $props.id();
  const describedby = $derived(
    [help ? `${id}-help` : null, error ? `${id}-error` : null].filter(Boolean).join(" ") || undefined,
  );
</script>

<div class="field" class:invalid={error}>
  <label for={id}>{label}</label>
  <input
    {id}
    {type}
    class:mono
    {value}
    {placeholder}
    {required}
    {disabled}
    {autocomplete}
    aria-invalid={error ? "true" : undefined}
    aria-describedby={describedby}
    oninput={(event) => {
      value = event.currentTarget.value;
      oninput?.(value);
    }}
  />
  {#if help}
    <p id="{id}-help" class="help">{help}</p>
  {/if}
  {#if error}
    <p id="{id}-error" class="error"><span class="mark" aria-hidden="true">!</span>{error}</p>
  {/if}
</div>

<style>
  .field {
    display: grid;
    gap: var(--space-1);
    max-inline-size: var(--measure);
  }
  label {
    font-weight: var(--weight-medium);
  }
  input {
    min-block-size: max(var(--size-control), var(--size-target));
    padding: 0 var(--space-control-x);
    border: var(--line-hairline) solid var(--color-border-strong);
    border-radius: var(--radius-control);
    background: var(--color-surface);
    color: var(--color-text);
    font: inherit;
    transition: border-color var(--duration-feedback) var(--easing-enter);
  }
  input:hover:not(:disabled) {
    border-color: var(--color-text-muted);
  }
  input:focus-visible {
    border-color: var(--color-accent);
  }
  input:disabled {
    cursor: not-allowed;
    opacity: 0.5;
  }
  .invalid input {
    border-color: var(--color-danger);
  }
  .help,
  .error {
    margin: 0;
    font-size: var(--font-size-caption);
    line-height: var(--leading-tight);
  }
  .help {
    color: var(--color-text-muted);
  }
  .error {
    display: flex;
    gap: var(--space-1);
    align-items: baseline;
    color: var(--color-danger);
  }
  .mark {
    font-weight: var(--weight-semibold);
  }
  @media (pointer: coarse) {
    input {
      font-size: var(--font-size-emphasis);
    }
  }
</style>
