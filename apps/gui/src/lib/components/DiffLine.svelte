<script lang="ts">
  // One line of a draft or a plan: +, ~ or − as well as a tint, and a word for screen readers.
  import { t } from "../i18n/index.ts";

  interface Props {
    kind: "add" | "change" | "remove";
    text: string;
  }

  let { kind, text }: Props = $props();
  const GLYPHS = { add: "+", change: "~", remove: "−" } as const;
</script>

<div class="diff-line {kind}">
  <span class="glyph" aria-hidden="true">{GLYPHS[kind]}</span>
  <span class="visually-hidden">{t(`diff.${kind}`)}</span>
  <span class="text mono">{text}</span>
</div>

<style>
  .diff-line {
    display: flex;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    border-inline-start: var(--line-focus) solid var(--edge);
    background: var(--tint);
    color: var(--color-text);
    font-size: var(--font-size-caption);
  }
  .glyph {
    inline-size: var(--space-3);
    font-family: var(--font-mono);
    font-weight: var(--weight-semibold);
  }
  .add {
    --tint: var(--color-diff-add);
    --edge: var(--color-ok);
  }
  .change {
    --tint: var(--color-diff-change);
    --edge: var(--color-info);
  }
  .remove {
    --tint: var(--color-diff-remove);
    --edge: var(--color-danger);
  }
  .remove .text {
    text-decoration: line-through;
  }
</style>
