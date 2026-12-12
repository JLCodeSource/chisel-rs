// Controls with all their states (decision 0010 section 10): button, switch, field, select, chip.
import { fireEvent, render, screen } from "@testing-library/svelte";
import userEvent from "@testing-library/user-event";
import Button from "../../src/lib/components/Button.svelte";
import Chip from "../../src/lib/components/Chip.svelte";
import Field from "../../src/lib/components/Field.svelte";
import Select from "../../src/lib/components/Select.svelte";
import Switch from "../../src/lib/components/Switch.svelte";

describe("Button", () => {
  it.each(["primary", "secondary", "quiet", "destructive"] as const)("renders the %s variant", (variant) => {
    render(Button, { label: "Disconnect", variant });
    const button = screen.getByRole("button", { name: "Disconnect" });
    expect(button).toHaveClass(variant);
    expect(button).toHaveAttribute("type", "button");
  });

  it("runs its action on click and from the keyboard", async () => {
    const onclick = vi.fn();
    render(Button, { label: "Deploy to 37 nodes", onclick });
    const button = screen.getByRole("button", { name: "Deploy to 37 nodes" });
    await userEvent.click(button);
    button.focus();
    await userEvent.keyboard("{Enter}");
    expect(onclick).toHaveBeenCalledTimes(2);
  });

  it("is still focusable but inert while busy, and says so", async () => {
    const onclick = vi.fn();
    render(Button, { label: "Connect", busy: true, onclick });
    const button = screen.getByRole("button", { name: /Connect/ });
    expect(button).toHaveAttribute("aria-busy", "true");
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button).not.toBeDisabled();
    await userEvent.click(button);
    expect(onclick).not.toHaveBeenCalled();
  });

  it("does nothing when disabled", async () => {
    const onclick = vi.fn();
    render(Button, { label: "Connect", disabled: true, onclick });
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect(onclick).not.toHaveBeenCalled();
  });

  it("keeps an icon-only button named", () => {
    render(Button, { label: "Settings", icon: "⚙", iconOnly: true });
    const button = screen.getByRole("button", { name: "Settings" });
    expect(button).toHaveAttribute("title", "Settings");
  });
});

describe("Switch", () => {
  it("is a switch that toggles by click and by Space", async () => {
    const onchange = vi.fn();
    render(Switch, { label: "Auto-connect", checked: false, onchange });
    const control = screen.getByRole("switch", { name: "Auto-connect" });
    expect(control).toHaveAttribute("aria-checked", "false");
    await userEvent.click(control);
    expect(control).toHaveAttribute("aria-checked", "true");
    control.focus();
    await userEvent.keyboard(" ");
    expect(control).toHaveAttribute("aria-checked", "false");
    expect(onchange.mock.calls).toEqual([[true], [false]]);
  });

  it("shows on and off as words, not only as a position", () => {
    render(Switch, { label: "VPN", checked: true });
    expect(screen.getByRole("switch")).toHaveTextContent("On");
  });

  it("cannot be changed when disabled", async () => {
    render(Switch, { label: "VPN", checked: false, disabled: true });
    const control = screen.getByRole("switch");
    await userEvent.click(control);
    expect(control).toHaveAttribute("aria-checked", "false");
  });
});

describe("Field", () => {
  it("keeps its label visible and tied to the input", () => {
    render(Field, { label: "Server URL", value: "" });
    expect(screen.getByLabelText("Server URL")).toBeInstanceOf(HTMLInputElement);
  });

  it("describes the input with its help and its error, and marks it invalid", () => {
    render(Field, {
      label: "Port",
      value: "70000",
      help: "1 to 65535",
      error: "Ports go up to 65535. Pick a lower one.",
    });
    const input = screen.getByLabelText("Port");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAccessibleDescription(/1 to 65535.*Ports go up to 65535/);
  });

  it("reports each edit", async () => {
    const oninput = vi.fn();
    render(Field, { label: "Name", value: "", oninput });
    await userEvent.type(screen.getByLabelText("Name"), "gw");
    expect(oninput).toHaveBeenLastCalledWith("gw");
  });

  it("can be monospace, for addresses and keys", () => {
    render(Field, { label: "CIDR", value: "10.0.0.0/8", mono: true });
    expect(screen.getByLabelText("CIDR")).toHaveClass("mono");
  });
});

describe("Select", () => {
  it("is a labelled native select that reports the choice", async () => {
    const onchange = vi.fn();
    render(Select, {
      label: "Mode",
      value: "l3",
      options: [
        { value: "stream", label: "Stream" },
        { value: "l3", label: "Layer 3" },
      ],
      onchange,
    });
    const select = screen.getByLabelText("Mode") as HTMLSelectElement;
    expect(select.value).toBe("l3");
    await fireEvent.change(select, { target: { value: "stream" } });
    expect(onchange).toHaveBeenCalledWith("stream");
  });
});

describe("Chip", () => {
  it("shows a plain label", () => {
    render(Chip, { label: "eu-west" });
    expect(screen.getByText("eu-west")).toBeInTheDocument();
  });

  it("shows a query chip as key and value, with a named remove button", async () => {
    const onremove = vi.fn();
    render(Chip, { label: "eu", key: "region", onremove });
    expect(screen.getByText("region:")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Remove region: eu" }));
    expect(onremove).toHaveBeenCalledOnce();
  });
});
