<script lang="ts">
  // A dialog that slides from an edge: from the bottom on a phone, from the side elsewhere.
  import type { Snippet } from "svelte";
  import Dialog from "./Dialog.svelte";

  interface Props {
    open?: boolean;
    title: string;
    side?: "bottom" | "end";
    onclose?: () => void;
    children?: Snippet;
    actions?: Snippet;
  }

  let { open = false, title, side = "end", onclose, children, actions }: Props = $props();
</script>

<Dialog {open} {title} placement={side} {onclose} {children} {actions} />
