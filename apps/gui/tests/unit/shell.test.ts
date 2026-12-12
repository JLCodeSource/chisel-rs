// The shell of decision 0010 section 6.1: top bar with the scope switcher and the command
// palette, navigation, inspector, status bar, and the phone's structured-form inspector.
import { render, screen, within } from "@testing-library/svelte";
import userEvent from "@testing-library/user-event";
import CommandPalette from "../../src/lib/shell/CommandPalette.svelte";
import Nav from "../../src/lib/shell/Nav.svelte";
import ScopeSwitcher from "../../src/lib/shell/ScopeSwitcher.svelte";
import Shell from "../../src/lib/shell/Shell.svelte";
import StatusBar from "../../src/lib/shell/StatusBar.svelte";
import StepForm from "../../src/lib/shell/StepForm.svelte";
import { filterCommands } from "../../src/lib/shell/commands.ts";

const commands = [
  { id: "add-mapping", label: "Add mapping", group: "Links" },
  { id: "rollback", label: "Roll back gw-a", group: "Fleet" },
  { id: "vpn", label: "Turn VPN on", group: "VPN" },
  { id: "routes", label: "Show routes", group: "VPN" },
];

describe("filterCommands", () => {
  it("keeps every command for an empty query", () => {
    expect(filterCommands(commands, "").map((c) => c.id)).toEqual(["add-mapping", "rollback", "vpn", "routes"]);
  });

  it("matches every word, case ignored, a label that starts with the query first", () => {
    expect(filterCommands(commands, "gw").map((c) => c.id)).toEqual(["rollback"]);
    expect(filterCommands(commands, "ad map").map((c) => c.id)).toEqual(["add-mapping"]);
    expect(filterCommands(commands, "RO").map((c) => c.id)).toEqual(["rollback", "routes"]);
    expect(filterCommands(commands, "ro show").map((c) => c.id)).toEqual(["routes"]);
  });
});

describe("CommandPalette", () => {
  it("is a labelled dialog with a combobox over a list of commands", () => {
    render(CommandPalette, { open: true, commands });
    const dialog = screen.getByRole("dialog", { name: "Search or run a command" });
    const box = within(dialog).getByRole("combobox");
    expect(box).toHaveFocus();
    expect(within(dialog).getAllByRole("option")).toHaveLength(4);
  });

  it("filters as you type, moves with the arrows and runs with Enter", async () => {
    const onrun = vi.fn();
    render(CommandPalette, { open: true, commands, onrun });
    await userEvent.keyboard("o");
    const box = screen.getByRole("combobox");
    await userEvent.keyboard("{ArrowDown}");
    const active = box.getAttribute("aria-activedescendant");
    expect(active).toBeTruthy();
    expect(document.getElementById(active!)).toHaveAttribute("aria-selected", "true");
    await userEvent.keyboard("{Enter}");
    expect(onrun).toHaveBeenCalledOnce();
    expect(onrun.mock.calls[0]![0].id).toBe(document.getElementById(active!)!.dataset.id);
  });

  it("says when nothing matches", async () => {
    render(CommandPalette, { open: true, commands });
    await userEvent.keyboard("zzz");
    expect(screen.getByText("No command or object matches “zzz”")).toBeInTheDocument();
  });

  it("closes on Escape", async () => {
    const onclose = vi.fn();
    render(CommandPalette, { open: true, commands, onclose });
    await userEvent.keyboard("{Escape}");
    expect(onclose).toHaveBeenCalledOnce();
  });
});

describe("ScopeSwitcher", () => {
  it("says whose state is shown and changes it from a menu", async () => {
    const onchange = vi.fn();
    render(ScopeSwitcher, {
      scopes: [
        { id: "local", label: "This device" },
        { id: "gw-a", label: "gw-a" },
      ],
      current: "local",
      onchange,
    });
    const button = screen.getByRole("button", { name: /Scope: This device/ });
    expect(button).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(button);
    expect(button).toHaveAttribute("aria-expanded", "true");
    await userEvent.click(screen.getByRole("menuitemradio", { name: "gw-a" }));
    expect(onchange).toHaveBeenCalledWith("gw-a");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("closes its menu on Escape and gives focus back to the button", async () => {
    render(ScopeSwitcher, { scopes: [{ id: "local", label: "This device" }], current: "local" });
    const button = screen.getByRole("button", { name: /Scope/ });
    await userEvent.click(button);
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button).toHaveFocus();
  });
});

describe("Nav", () => {
  it("lists only the sections that have something to show and marks the current one", () => {
    render(Nav, {
      sections: [
        { id: "home", label: "Home" },
        { id: "links", label: "Links" },
        { id: "fleet", label: "Fleet", hidden: true },
      ],
      current: "links",
    });
    const nav = screen.getByRole("navigation", { name: "Sections" });
    expect(within(nav).getAllByRole("link").map((l) => l.textContent?.trim())).toEqual(["Home", "Links"]);
    expect(within(nav).getByRole("link", { name: "Links" })).toHaveAttribute("aria-current", "page");
  });
});

describe("StatusBar", () => {
  it("is always present and announces changes politely", () => {
    render(StatusBar, {
      items: [
        { id: "links", status: "up", label: "3 links up" },
        { id: "vpn", status: "degraded", label: "VPN on (L3, relayed)" },
      ],
      draftEdits: 4,
    });
    const bar = screen.getByRole("status");
    expect(bar).toHaveAttribute("aria-live", "polite");
    expect(bar).toHaveTextContent("3 links up");
    expect(screen.getByRole("button", { name: "Draft: 4 edits" })).toBeInTheDocument();
  });
});

describe("StepForm", () => {
  const steps = [
    { id: "identity", title: "Identity and labels", fields: [{ id: "name", label: "Name", value: "gw-a" }] },
    { id: "links", title: "Links", fields: [{ id: "server", label: "Server", value: "https://hub" }] },
  ];

  it("shows one section per screen, with Next and Back", async () => {
    render(StepForm, { steps });
    expect(screen.getByRole("heading", { name: "Identity and labels" })).toBeInTheDocument();
    expect(screen.getByText("Step 1 of 2")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Back" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("heading", { name: "Links" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(screen.getByRole("heading", { name: "Identity and labels" })).toBeInTheDocument();
  });

  it("ends with a summary of every field changed, before it joins the draft", async () => {
    const onsubmit = vi.fn();
    render(StepForm, { steps, onsubmit });
    const name = screen.getByLabelText("Name");
    await userEvent.clear(name);
    await userEvent.type(name, "gw-b");
    await userEvent.click(screen.getByRole("button", { name: "Next" }));
    await userEvent.click(screen.getByRole("button", { name: "Next" }));
    const summary = screen.getByRole("region", { name: "Changes" });
    expect(summary).toHaveTextContent("Name");
    expect(summary).toHaveTextContent("gw-a");
    expect(summary).toHaveTextContent("gw-b");
    expect(summary).not.toHaveTextContent("Server");
    await userEvent.click(screen.getByRole("button", { name: "Add 1 change to the draft" }));
    expect(onsubmit).toHaveBeenCalledWith({ name: "gw-b" });
  });
});

describe("Shell", () => {
  it("has the banner, navigation, main and status landmarks, and a skip link", () => {
    render(Shell, {});
    expect(screen.getByRole("banner")).toBeInTheDocument();
    expect(screen.getByRole("navigation", { name: "Sections" })).toBeInTheDocument();
    expect(screen.getByRole("main")).toBeInTheDocument();
    expect(screen.getByRole("status")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Skip to content" })).toHaveAttribute("href", "#content");
  });

  it("opens the command palette with Ctrl K", async () => {
    render(Shell, {});
    expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.keyboard("{Control>}k{/Control}");
    expect(screen.getByRole("dialog", { name: "Search or run a command" })).toBeInTheDocument();
  });
});
