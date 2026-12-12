<script lang="ts">
  // Loading shows the shape of what is coming and, past a second, what is being waited for.
  import { t } from "../i18n/index.ts";

  interface Props {
    rows?: number;
    /** What the wait is for ("asking gw-a…"). */
    waitingFor?: string;
  }

  let { rows = 3, waitingFor }: Props = $props();
</script>

<div class="skeleton">
  <div class="bones" aria-hidden="true">
    {#each { length: rows }, i (i)}
      <div class="bone"></div>
    {/each}
  </div>
  <p class="waiting" role="status">{waitingFor ?? t("skeleton.loading")}</p>
</div>

<style>
  .skeleton {
    display: grid;
    gap: var(--space-2);
  }
  .bones {
    display: grid;
    gap: var(--space-2);
  }
  .bone {
    block-size: var(--size-row);
    border-radius: var(--radius-control);
    background: var(--color-surface-sunken);
    animation: breathe calc(var(--duration-view) * 4) var(--easing-move) infinite alternate;
  }
  .bone:nth-child(3n + 2) {
    inline-size: 80%;
  }
  .bone:nth-child(3n) {
    inline-size: 60%;
  }
  .waiting {
    margin: 0;
    color: var(--color-text-muted);
    font-size: var(--font-size-caption);
  }
  @keyframes breathe {
    to {
      opacity: 0.55;
    }
  }
</style>
