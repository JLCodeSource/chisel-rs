<script lang="ts">
  // A labelled native select: the platform's own picker, best on touch and for screen readers.
  interface Option {
    value: string;
    label: string;
  }

  interface Props {
    label: string;
    options: Option[];
    value?: string;
    help?: string;
    disabled?: boolean;
    onchange?: (value: string) => void;
  }

  let { label, options, value = $bindable(""), help, disabled = false, onchange }: Props = $props();
  const id = $props.id();
</script>

<div class="select">
  <label for={id}>{label}</label>
  <select
    {id}
    {value}
    {disabled}
    aria-describedby={help ? `${id}-help` : undefined}
    onchange={(event) => {
      value = event.currentTarget.value;
      onchange?.(value);
    }}
  >
    {#each options as option (option.value)}
      <option value={option.value}>{option.label}</option>
    {/each}
  </select>
  {#if help}
    <p id="{id}-help" class="help">{help}</p>
  {/if}
</div>

<style>
  .select {
    display: grid;
    gap: var(--space-1);
    justify-items: start;
  }
  label {
    font-weight: var(--weight-medium);
  }
  select {
    min-block-size: max(var(--size-control), var(--size-target));
    min-inline-size: calc(var(--space-8) * 2);
    padding: 0 var(--space-control-x);
    border: var(--line-hairline) solid var(--color-border-strong);
    border-radius: var(--radius-control);
    background: var(--color-surface);
    color: var(--color-text);
    font: inherit;
  }
  select:disabled {
    cursor: not-allowed;
    opacity: 0.5;
  }
  .help {
    margin: 0;
    color: var(--color-text-muted);
    font-size: var(--font-size-caption);
  }
</style>
