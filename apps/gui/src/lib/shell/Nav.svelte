<script lang="ts">
  // The sections, as links. Only sections with something to show are listed. A rail on wide
  // screens and a bottom bar on a phone.
  import type { Section } from "./sections.ts";
  import { t } from "../i18n/index.ts";

  interface Props {
    sections: Section[];
    current?: string;
    onnavigate?: (id: string) => void;
  }

  let { sections, current, onnavigate }: Props = $props();
  const visible = $derived(sections.filter((s) => !s.hidden));
</script>

<nav class="nav" aria-label={t("shell.sections")}>
  <ul>
    {#each visible as section, i (section.id)}
      <li class:nested={section.nested} class:divider={section.divider && i > 0}>
        <a
          href="#{section.id}"
          aria-current={section.id === current ? "page" : undefined}
          onclick={(event) => {
            if (!onnavigate) return;
            event.preventDefault();
            onnavigate(section.id);
          }}>{section.label}</a
        >
      </li>
    {/each}
  </ul>
</nav>

<style>
  ul {
    display: grid;
    gap: var(--space-1);
    margin: 0;
    padding: var(--space-3) var(--space-2);
    list-style: none;
  }
  .divider {
    margin-block-start: var(--space-2);
    padding-block-start: var(--space-2);
    border-block-start: var(--line-hairline) solid var(--color-border);
  }
  a {
    display: flex;
    align-items: center;
    min-block-size: max(var(--size-control), var(--size-target));
    padding: 0 var(--space-3);
    border-radius: var(--radius-control);
    color: var(--color-text);
    text-decoration: none;
    transition: background-color var(--duration-feedback) var(--easing-enter);
  }
  .nested a {
    padding-inline-start: var(--space-5);
    color: var(--color-text-muted);
  }
  a:hover {
    background: var(--color-surface-sunken);
    color: var(--color-text);
  }
  a[aria-current="page"] {
    background: var(--color-accent-tint);
    color: var(--color-text);
    font-weight: var(--weight-medium);
    box-shadow: inset var(--line-focus) 0 0 var(--color-accent);
  }
  @media (max-width: 48rem) {
    ul {
      display: flex;
      gap: var(--space-1);
      padding: var(--space-1);
      overflow-x: auto;
    }
    .divider {
      margin: 0;
      padding: 0;
      border: 0;
    }
    li {
      flex: 1 0 auto;
    }
    a,
    .nested a {
      justify-content: center;
      min-block-size: var(--size-target-touch);
      padding: 0 var(--space-3);
    }
    a[aria-current="page"] {
      box-shadow: inset 0 calc(-1 * var(--line-focus)) 0 var(--color-accent);
    }
  }
</style>
