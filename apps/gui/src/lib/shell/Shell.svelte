<script lang="ts">
  // The shell of decision 0010 section 6.1: the top bar (scope switcher, search and command
  // palette, settings), the sections, the content, the inspector and the status bar. On a
  // phone the sections become a bottom bar and the inspector a full-height sheet.
  import type { Snippet } from "svelte";
  import Button from "../components/Button.svelte";
  import type { Status } from "../components/status.ts";
  import CommandPalette from "./CommandPalette.svelte";
  import type { Command } from "./commands.ts";
  import Nav from "./Nav.svelte";
  import ScopeSwitcher from "./ScopeSwitcher.svelte";
  import { sections as defaultSections, type Section } from "./sections.ts";
  import StatusBar from "./StatusBar.svelte";
  import { t } from "../i18n/index.ts";

  interface Props {
    sections?: Section[];
    current?: string;
    scopes?: { id: string; label: string }[];
    scope?: string;
    commands?: Command[];
    status?: { id: string; status: Status; label: string }[];
    traffic?: string;
    draftEdits?: number;
    onnavigate?: (id: string) => void;
    onscope?: (id: string) => void;
    onrun?: (command: Command) => void;
    onsettings?: () => void;
    children?: Snippet;
    inspector?: Snippet;
  }

  let {
    sections = defaultSections(),
    current = "home",
    scopes = [{ id: "local", label: t("shell.thisDevice") }],
    scope = "local",
    commands = [],
    status = [],
    traffic,
    draftEdits,
    onnavigate,
    onscope,
    onrun,
    onsettings,
    children,
    inspector,
  }: Props = $props();

  let paletteOpen = $state(false);

  function onkeydown(event: KeyboardEvent) {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
      event.preventDefault();
      paletteOpen = true;
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="shell" class:has-inspector={inspector}>
  <a class="skip" href="#content">{t("app.skip")}</a>
  <header class="topbar">
    <span class="brand"><span class="logo" aria-hidden="true">◧</span>{t("app.name")}</span>
    <ScopeSwitcher {scopes} current={scope} onchange={onscope} />
    <button type="button" class="search" onclick={() => (paletteOpen = true)}>
      <span aria-hidden="true">⌕</span>
      <span class="search-label">{t("shell.search")}</span>
      <kbd class="hint">{t("shell.searchHint")}</kbd>
    </button>
    <Button label={t("shell.settings")} icon="⚙" iconOnly variant="quiet" onclick={onsettings} />
  </header>
  <div class="rail"><Nav {sections} {current} {onnavigate} /></div>
  <main id="content" class="content" tabindex="-1">
    {#if children}{@render children()}{/if}
  </main>
  {#if inspector}
    <div class="inspector">{@render inspector()}</div>
  {/if}
  <div class="status"><StatusBar items={status} {traffic} {draftEdits} /></div>
</div>

<CommandPalette open={paletteOpen} {commands} {onrun} onclose={() => (paletteOpen = false)} />

<style>
  .shell {
    display: grid;
    grid-template-areas: "top" "content" "status" "rail";
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: auto 1fr auto auto;
    min-block-size: 100dvh;
    background: var(--color-surface);
  }
  .skip {
    position: absolute;
    inset-block-start: calc(-1 * var(--space-8));
    inset-inline-start: var(--space-2);
    z-index: var(--layer-toast);
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-control);
    background: var(--color-accent);
    color: var(--color-on-accent);
  }
  .skip:focus {
    inset-block-start: var(--space-2);
  }
  .topbar {
    grid-area: top;
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-block-size: var(--space-7);
    padding: 0 var(--space-3);
    border-block-end: var(--line-hairline) solid var(--color-border);
    background: var(--color-surface);
  }
  .brand {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    font-weight: var(--weight-semibold);
  }
  .logo {
    color: var(--color-accent);
  }
  .search {
    display: inline-flex;
    flex: 1;
    align-items: center;
    gap: var(--space-2);
    min-inline-size: 0;
    min-block-size: max(var(--size-control), var(--size-target));
    max-inline-size: calc(var(--space-8) * 7);
    margin-inline-start: auto;
    padding: 0 var(--space-3);
    border: var(--line-hairline) solid var(--color-border);
    border-radius: var(--radius-control);
    background: var(--color-surface-sunken);
    color: var(--color-text-muted);
    font: inherit;
    cursor: pointer;
  }
  .search:hover {
    border-color: var(--color-border-strong);
  }
  .search-label {
    flex: 1;
    overflow: hidden;
    text-align: start;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .hint {
    padding: 0 var(--space-1);
    border: var(--line-hairline) solid var(--color-border);
    border-radius: var(--radius-control);
    font-family: var(--font-mono);
    font-size: var(--font-size-caption);
  }
  .rail {
    grid-area: rail;
    border-block-start: var(--line-hairline) solid var(--color-border);
    background: var(--color-surface);
    min-inline-size: 0;
  }
  .content {
    grid-area: content;
    min-inline-size: 0;
    padding: var(--space-5) var(--space-4);
  }
  .content:focus {
    outline: none;
  }
  .status {
    grid-area: status;
    min-inline-size: 0;
  }
  .inspector {
    position: fixed;
    inset: 0;
    z-index: var(--layer-overlay);
    display: grid;
  }
  .search .hint,
  .brand {
    display: none;
  }
  @media (min-width: 48rem) {
    .shell {
      grid-template-areas: "top top" "rail content" "status status";
      grid-template-columns: calc(var(--space-8) * 3.5) minmax(0, 1fr);
      grid-template-rows: auto 1fr auto;
    }
    .rail {
      border-block-start: 0;
      border-inline-end: var(--line-hairline) solid var(--color-border);
    }
    .content {
      padding: var(--space-6);
    }
    .search .hint,
    .brand {
      display: inline-flex;
    }
    .inspector {
      inset-inline-start: auto;
      inline-size: min(100%, calc(var(--space-8) * 5.5));
      box-shadow: var(--shadow-overlay);
    }
  }
  @media (min-width: 75rem) {
    .shell.has-inspector {
      grid-template-areas: "top top top" "rail content inspector" "status status status";
      grid-template-columns: calc(var(--space-8) * 3.5) minmax(0, 1fr) calc(var(--space-8) * 5.5);
    }
    .inspector {
      position: static;
      grid-area: inspector;
      inline-size: auto;
      box-shadow: none;
    }
  }
</style>
