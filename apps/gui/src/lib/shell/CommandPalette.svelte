<script lang="ts">
  // Search and the command palette are one field (decision 0010 section 6.1): it finds any
  // object and runs any command. A combobox over a listbox, driven from the keyboard.
  import { filterCommands, type Command } from "./commands.ts";
  import { focusFirst, rememberFocus, trapTab } from "../components/focus.ts";
  import { t } from "../i18n/index.ts";

  interface Props {
    open?: boolean;
    commands: Command[];
    onrun?: (command: Command) => void;
    onclose?: () => void;
  }

  let { open = false, commands, onrun, onclose }: Props = $props();
  const id = $props.id();
  let panel = $state<HTMLElement>();
  let input = $state<HTMLInputElement>();
  let query = $state("");
  let active = $state(0);

  const results = $derived(filterCommands(commands, query));
  const optionId = (command: Command) => `${id}-option-${command.id}`;
  const activeCommand = $derived(results[active]);
  const activeId = $derived(activeCommand ? optionId(activeCommand) : undefined);

  $effect(() => {
    if (!open || !panel) return;
    const restore = rememberFocus();
    focusFirst(panel, input);
    return () => {
      query = "";
      active = 0;
      restore();
    };
  });

  function run(command: Command | undefined) {
    if (!command) return;
    onrun?.(command);
    onclose?.();
  }

  function onkeydown(event: KeyboardEvent) {
    if (!open || !panel) return;
    if (event.key === "Escape") {
      event.preventDefault();
      onclose?.();
    } else trapTab(event, panel);
  }

  function oninputkey(event: KeyboardEvent) {
    const last = results.length - 1;
    if (event.key === "ArrowDown") active = active >= last ? 0 : active + 1;
    else if (event.key === "ArrowUp") active = active <= 0 ? last : active - 1;
    else if (event.key === "Home") active = 0;
    else if (event.key === "End") active = last;
    else if (event.key === "Enter") run(activeCommand);
    else return;
    event.preventDefault();
    if (activeId) document.getElementById(activeId)?.scrollIntoView?.({ block: "nearest" });
  }

  function onlistclick(event: MouseEvent) {
    const option = (event.target as HTMLElement).closest<HTMLElement>("[role='option']");
    run(results.find((c) => c.id === option?.dataset.id));
  }
</script>

<svelte:window {onkeydown} />

{#if open}
  <div class="backdrop">
    <div bind:this={panel} class="palette" role="dialog" aria-modal="true" aria-label={t("palette.label")}>
      <div class="search">
        <span class="glyph" aria-hidden="true">⌕</span>
        <input
          bind:this={input}
          bind:value={query}
          type="text"
          role="combobox"
          aria-expanded="true"
          aria-controls="{id}-list"
          aria-activedescendant={activeId}
          aria-autocomplete="list"
          aria-label={t("palette.label")}
          placeholder={t("palette.label")}
          autocomplete="off"
          spellcheck="false"
          oninput={() => (active = 0)}
          onkeydown={oninputkey}
        />
      </div>
      {#if results.length > 0}
        <ul id="{id}-list" role="listbox" aria-label={t("palette.results")} tabindex="-1" onclick={onlistclick} onkeydown={oninputkey}>
          {#each results as command, i (command.id)}
            <li id={optionId(command)} role="option" aria-selected={i === active ? "true" : "false"} data-id={command.id}>
              <span class="label">{command.label}</span>
              {#if command.group}<span class="group">{command.group}</span>{/if}
            </li>
          {/each}
        </ul>
      {:else}
        <p id="{id}-list" class="none" role="status">{t("palette.none", { query })}</p>
      {/if}
    </div>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: var(--layer-overlay);
    display: grid;
    justify-items: center;
    align-items: start;
    padding: var(--space-8) var(--space-4) var(--space-4);
    background: color-mix(in srgb, var(--color-surface-sunken) 70%, transparent);
    animation: fade var(--duration-feedback) var(--easing-enter);
  }
  .palette {
    display: grid;
    grid-template-rows: auto 1fr;
    inline-size: min(100%, calc(var(--space-8) * 9));
    max-block-size: 70dvh;
    overflow: hidden;
    border: var(--line-hairline) solid var(--color-border);
    border-radius: var(--radius-card);
    background: var(--color-surface-raised);
    box-shadow: var(--shadow-overlay);
  }
  .search {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: 0 var(--space-4);
    border-block-end: var(--line-hairline) solid var(--color-border);
  }
  .glyph {
    color: var(--color-text-muted);
    font-size: var(--font-size-emphasis);
  }
  input {
    flex: 1;
    min-block-size: var(--space-7);
    border: 0;
    background: none;
    color: var(--color-text);
    font: inherit;
    font-size: var(--font-size-emphasis);
  }
  input:focus-visible {
    outline-offset: calc(-1 * var(--line-focus));
  }
  ul {
    margin: 0;
    padding: var(--space-2);
    overflow: auto;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    min-block-size: var(--size-row);
    padding: 0 var(--space-3);
    border-radius: var(--radius-control);
    cursor: pointer;
  }
  li:hover {
    background: var(--color-surface-sunken);
  }
  li[aria-selected="true"] {
    background: var(--color-accent-tint);
  }
  .group {
    color: var(--color-text-muted);
    font-size: var(--font-size-caption);
  }
  .none {
    margin: 0;
    padding: var(--space-5) var(--space-4);
    color: var(--color-text-muted);
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
</style>
