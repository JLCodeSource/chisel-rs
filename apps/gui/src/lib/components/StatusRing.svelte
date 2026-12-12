<script lang="ts">
  // Progress as a ring: how far a rollout or a wait has come. Without a value it turns, the one
  // deliberate loop in the system, and stops under reduced motion.
  interface Props {
    label: string;
    /** From 0 to 1; leave out while the end is unknown. */
    value?: number;
  }

  let { label, value }: Props = $props();
  const percent = $derived(value === undefined ? undefined : Math.round(Math.min(1, Math.max(0, value)) * 100));
</script>

<span
  class="ring"
  class:indeterminate={percent === undefined}
  role="progressbar"
  aria-label={label}
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={percent}
>
  <svg viewBox="0 0 20 20" aria-hidden="true">
    <circle class="track" cx="10" cy="10" r="8" />
    <circle class="arc" cx="10" cy="10" r="8" pathLength="100" stroke-dasharray="{percent ?? 25} 100" />
  </svg>
  <span class="label">{label}</span>
</span>

<style>
  .ring {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
  }
  svg {
    inline-size: var(--space-5);
    block-size: var(--space-5);
    rotate: -90deg;
  }
  circle {
    fill: none;
    stroke-width: 2.5;
  }
  .track {
    stroke: var(--color-border);
  }
  .arc {
    stroke: var(--color-info);
    stroke-linecap: round;
    transition: stroke-dasharray var(--duration-state) var(--easing-move);
  }
  .indeterminate svg {
    animation: turn calc(var(--duration-view) * 3) linear infinite;
  }
  @keyframes turn {
    to {
      rotate: 270deg;
    }
  }
</style>
