// Dialog, sheet and inspector: labelled, keyboard-first, no traps that cannot be left
// (decision 0010 section 11), focus moved in on open and given back on close.
import { render, screen } from "@testing-library/svelte";
import userEvent from "@testing-library/user-event";
import { createRawSnippet } from "svelte";
import Dialog from "../../src/lib/components/Dialog.svelte";
import Inspector from "../../src/lib/components/Inspector.svelte";
import Sheet from "../../src/lib/components/Sheet.svelte";

const body = createRawSnippet(() => ({
  render: () => '<div><button type="button">First</button><button type="button">Second</button></div>',
}));

describe("Dialog", () => {
  it("is a labelled modal dialog that takes focus when it opens", () => {
    render(Dialog, { open: true, title: "Disconnect gw-a?", children: body });
    const dialog = screen.getByRole("dialog", { name: "Disconnect gw-a?" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toContainElement(document.activeElement as HTMLElement);
  });

  it("renders nothing while closed", () => {
    render(Dialog, { open: false, title: "Hidden", children: body });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("closes on Escape", async () => {
    const onclose = vi.fn();
    render(Dialog, { open: true, title: "Close me", children: body, onclose });
    await userEvent.keyboard("{Escape}");
    expect(onclose).toHaveBeenCalledOnce();
  });

  it("keeps Tab inside while open, in both directions", async () => {
    render(Dialog, { open: true, title: "Trap", children: body });
    const dialog = screen.getByRole("dialog");
    for (let i = 0; i < 6; i++) {
      await userEvent.tab();
      expect(dialog).toContainElement(document.activeElement as HTMLElement);
    }
    for (let i = 0; i < 6; i++) {
      await userEvent.tab({ shift: true });
      expect(dialog).toContainElement(document.activeElement as HTMLElement);
    }
  });

  it("gives focus back to what opened it", async () => {
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();
    const view = render(Dialog, { open: true, title: "Back", children: body });
    await view.rerender({ open: false, title: "Back", children: body });
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });
});

describe("Sheet", () => {
  it("is a dialog that slides from an edge, closed by its button", async () => {
    const onclose = vi.fn();
    render(Sheet, { open: true, title: "Filters", side: "bottom", children: body, onclose });
    const sheet = screen.getByRole("dialog", { name: "Filters" });
    expect(sheet).toHaveClass("bottom");
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onclose).toHaveBeenCalledOnce();
  });
});

describe("Inspector", () => {
  it("is a labelled complementary panel for the selected object", async () => {
    const onclose = vi.fn();
    render(Inspector, { title: "gw-a", subtitle: "Node", children: body, onclose });
    const panel = screen.getByRole("complementary", { name: "gw-a" });
    expect(panel).toHaveTextContent("Node");
    await userEvent.click(screen.getByRole("button", { name: "Close the inspector" }));
    expect(onclose).toHaveBeenCalledOnce();
  });
});
