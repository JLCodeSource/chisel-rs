<svelte:options namespace="svg" />

<script lang="ts">
  // A node on the map: a status shape inside a disc, its name beside it, and an accessible
  // name that carries both. Drawn inside an <svg>.
  import { type Status, statusLook } from "./status.ts";

  interface Props {
    x: number;
    y: number;
    label: string;
    status: Status;
    /** A categorical colour, 1 to 8, for its group; the label is always there too. */
    group?: number;
  }

  let { x, y, label, status, group }: Props = $props();
  const look = $derived(statusLook(status));
</script>

<g class="mark role-{look.role}" role="img" aria-label="{label}, {look.word}" transform="translate({x} {y})">
  <circle class="disc" r="10" style:stroke={group ? `var(--cat-${group})` : undefined} />
  <text class="glyph" text-anchor="middle" dominant-baseline="central">{look.glyph}</text>
  <text class="name" x="16" dominant-baseline="central">{label}</text>
</g>

<style>
  .disc {
    fill: var(--color-surface);
    stroke: var(--color-border-strong);
    stroke-width: 2;
  }
  .glyph {
    fill: var(--mark);
    font-size: var(--font-size-body);
  }
  .name {
    fill: var(--color-text);
    font-size: var(--font-size-caption);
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
