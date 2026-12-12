<script lang="ts">
  // Whose state the sections show: this device, or any node the user may open. A menu button
  // with a radio choice per scope.
  import { tick } from "svelte";
  import { t } from "../i18n/index.ts";

  interface Scope {
    id: string;
    label: string;
  }

  interface Props {
    scopes: Scope[];
    current: string;
    onchange?: (id: string) => void;
  }

  let { scopes, current, onchange }: Props = $props();
  const id = $props.id();
  let open = $state(false);
  let button = $state<HTMLButtonElement>();
  let menu = $state<HTMLElement>();
  const currentLabel = $derived(scopes.find((s) => s.id === current)?.label ?? current);

  const items = () => [...(menu?.querySelectorAll<HTMLElement>("[role='menuitemradio']") ?? [])];

  async function show() {
    open = true;
    await tick();
    (items().find((el) => el.getAttribute("aria-checked") === "true") ?? items()[0])?.focus();
  }

  function hide(refocus = true) {
    open = false;
    if (refocus) button?.focus();
  }

  function choose(scope: string) {
    onchange?.(scope);
    hide();
  }

  function onmenukey(event: KeyboardEvent) {
    const list = items();
    const at = list.indexOf(document.activeElement as HTMLElement);
    const move = (to: number) => list[(to + list.length) % list.length]?.focus();
    if (event.key === "Escape") hide();
    else if (event.key === "ArrowDown") move(at + 1);
    else if (event.key === "ArrowUp") move(at - 1);
    else if (event.key === "Home") move(0);
    else if (event.key === "End") move(list.length - 1);
    else if (event.key === "Tab") hide(false);
    else return;
    event.preventDefault();
  }

  function onwindowpointer(event: PointerEvent) {
    if (open && !menu?.contains(event.target as Node) && !button?.contains(event.target as Node)) hide(false);
  }
</script>

<svelte:window onpointerdown={onwindowpointer} />

<div class="scope">
  <button
    bind:this={button}
    type="button"
    class="trigger"
    aria-haspopup="menu"
    aria-expanded={open ? "true" : "false"}
    aria-controls="{id}-menu"
    aria-label={t("shell.scope", { scope: currentLabel })}
    onclick={() => (open ? hide() : show())}
  >
    <span class="current">{currentLabel}</span>
    <span class="caret" aria-hidden="true">▾</span>
  </button>
  {#if open}
    <div bind:this={menu} id="{id}-menu" class="menu" role="menu" tabindex="-1" aria-label={t("shell.scopes")} onkeydown={onmenukey}>
      {#each scopes as scope (scope.id)}
        <button type="button" role="menuitemradio" aria-checked={scope.id === current ? "true" : "false"} tabindex="-1" onclick={() => choose(scope.id)}>
          <span class="check" aria-hidden="true">{scope.id === current ? "●" : ""}</span>{scope.label}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .scope {
    position: relative;
  }
  .trigger {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    min-block-size: max(var(--size-control), var(--size-target));
    padding: 0 var(--space-control-x);
    border: var(--line-hairline) solid var(--color-border);
    border-radius: var(--radius-control);
    background: var(--color-surface);
    color: var(--color-text);
    font: inherit;
    font-weight: var(--weight-medium);
    cursor: pointer;
  }
  .trigger:hover {
    background: var(--color-surface-raised);
  }
  .caret {
    color: var(--color-text-muted);
  }
  .menu {
    position: absolute;
    inset-block-start: calc(100% + var(--space-1));
    inset-inline-start: 0;
    z-index: var(--layer-overlay);
    display: grid;
    min-inline-size: 100%;
    padding: var(--space-1);
    border: var(--line-hairline) solid var(--color-border);
    border-radius: var(--radius-card);
    background: var(--color-surface-raised);
    box-shadow: var(--shadow-overlay);
    animation: drop var(--duration-feedback) var(--easing-enter);
  }
  [role="menuitemradio"] {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-block-size: var(--size-row);
    padding: 0 var(--space-3) 0 var(--space-2);
    border: 0;
    border-radius: var(--radius-control);
    background: none;
    color: var(--color-text);
    font: inherit;
    text-align: start;
    white-space: nowrap;
    cursor: pointer;
  }
  [role="menuitemradio"]:hover {
    background: var(--color-surface-sunken);
  }
  .check {
    inline-size: var(--space-3);
    color: var(--color-accent);
  }
  @keyframes drop {
    from {
      opacity: 0;
      translate: 0 calc(-1 * var(--space-1));
    }
  }
</style>
