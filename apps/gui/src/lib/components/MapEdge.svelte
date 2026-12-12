<svelte:options namespace="svg" />

<script lang="ts">
  // A link on the map. Its status is in its accessible name and its dash, not only its colour:
  // solid when up, dashed when degraded, short dashes when down, dotted when unknown.
  import { type Status, statusLook } from "./status.ts";

  interface Props {
    from: [number, number];
    to: [number, number];
    label: string;
    status: Status;
  }

  let { from, to, label, status }: Props = $props();
  const look = $derived(statusLook(status));
</script>

<g role="img" aria-label="{label}, {look.word}">
  <line
    class="edge {status} role-{look.role}"
    class:dashed={status !== "up"}
    x1={from[0]}
    y1={from[1]}
    x2={to[0]}
    y2={to[1]}
  />
</g>

<style>
  .edge {
    stroke: var(--mark);
    stroke-width: 2;
    stroke-linecap: round;
  }
  .degraded {
    stroke-dasharray: 8 4;
  }
  .down,
  .off {
    stroke-dasharray: 3 5;
  }
  .pending {
    stroke-dasharray: 8 4 2 4;
  }
  .unknown {
    stroke-dasharray: 1 5;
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
