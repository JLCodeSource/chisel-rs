<script lang="ts">
  // A notice that something happened. News is polite; danger is an alert. An error offers its
  // next step as a control.
  import Button from "./Button.svelte";
  import { t } from "../i18n/index.ts";

  interface Props {
    kind: "ok" | "warn" | "danger" | "info";
    message: string;
    actionLabel?: string;
    onaction?: () => void;
    ondismiss?: () => void;
  }

  let { kind, message, actionLabel, onaction, ondismiss }: Props = $props();
  const GLYPHS = { ok: "●", warn: "◐", danger: "○", info: "◔" } as const;
</script>

<div class="toast {kind}" role={kind === "danger" ? "alert" : "status"}>
  <span class="glyph" aria-hidden="true">{GLYPHS[kind]}</span>
  <p class="message">{message}</p>
  {#if actionLabel}
    <Button label={actionLabel} variant="quiet" onclick={onaction} />
  {/if}
  {#if ondismiss}
    <Button label={t("toast.dismiss")} icon="×" iconOnly variant="quiet" onclick={ondismiss} />
  {/if}
</div>

<style>
  .toast {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    max-inline-size: var(--measure);
    padding: var(--space-2) var(--space-2) var(--space-2) var(--space-3);
    border: var(--line-hairline) solid var(--color-border);
    border-inline-start: var(--space-1) solid var(--mark);
    border-radius: var(--radius-card);
    background: var(--color-surface-raised);
    box-shadow: var(--shadow-overlay);
    animation: arrive var(--duration-state) var(--easing-enter);
  }
  .message {
    flex: 1;
    margin: 0;
  }
  .glyph {
    color: var(--mark);
  }
  .ok {
    --mark: var(--color-ok);
  }
  .warn {
    --mark: var(--color-warn);
  }
  .danger {
    --mark: var(--color-danger);
  }
  .info {
    --mark: var(--color-info);
  }
  @keyframes arrive {
    from {
      opacity: 0;
      translate: 0 var(--space-2);
    }
  }
</style>
