// Never colour alone (decision 0010 section 10): every status has a shape and a word as well as
// a colour, and diffs carry +, ~ and −. Loading shows a shape and says what it waits for.
import { render, screen } from "@testing-library/svelte";
import userEvent from "@testing-library/user-event";
import DiffLine from "../../src/lib/components/DiffLine.svelte";
import EmptyState from "../../src/lib/components/EmptyState.svelte";
import Skeleton from "../../src/lib/components/Skeleton.svelte";
import StatusMark from "../../src/lib/components/StatusMark.svelte";
import StatusRing from "../../src/lib/components/StatusRing.svelte";
import Toast from "../../src/lib/components/Toast.svelte";
import { STATUSES, statusLook } from "../../src/lib/components/status.ts";

describe("statuses", () => {
  it("are the six the GUI reports", () => {
    expect([...STATUSES]).toEqual(["up", "degraded", "down", "off", "pending", "unknown"]);
  });

  it("each have a shape, a word and a colour role, and no two share a shape and a role", () => {
    const seen = new Set<string>();
    for (const status of STATUSES) {
      const look = statusLook(status);
      expect(look.glyph.length).toBeGreaterThan(0);
      expect(look.word.length).toBeGreaterThan(0);
      expect(look.role).toMatch(/^(ok|warn|danger|info|unknown)$/);
      const key = `${look.glyph}/${look.role}`;
      expect(seen.has(key), key).toBe(false);
      seen.add(key);
    }
  });
});

describe("StatusMark", () => {
  it.each(STATUSES)("shows %s with a hidden glyph and a visible word", (status) => {
    const { container } = render(StatusMark, { status });
    const look = statusLook(status);
    const glyph = container.querySelector("[aria-hidden='true']");
    expect(glyph).toHaveTextContent(look.glyph);
    expect(screen.getByText(look.word)).toBeVisible();
    expect(container.firstElementChild).toHaveClass(`role-${look.role}`);
  });

  it("can carry its own word, with the status kept for screen readers", () => {
    render(StatusMark, { status: "up", label: "3 links up" });
    expect(screen.getByText("3 links up")).toBeInTheDocument();
  });
});

describe("StatusRing", () => {
  it("is a progress bar with its value and its label", () => {
    render(StatusRing, { value: 0.4, label: "Wave 2 of 5" });
    const bar = screen.getByRole("progressbar", { name: "Wave 2 of 5" });
    expect(bar).toHaveAttribute("aria-valuenow", "40");
    expect(bar).toHaveAttribute("aria-valuemin", "0");
    expect(bar).toHaveAttribute("aria-valuemax", "100");
  });

  it("is indeterminate without a value", () => {
    render(StatusRing, { label: "Asking gw-a…" });
    expect(screen.getByRole("progressbar")).not.toHaveAttribute("aria-valuenow");
  });
});

describe("DiffLine", () => {
  it.each([
    ["add", "+", "Added"],
    ["change", "~", "Changed"],
    ["remove", "−", "Removed"],
  ] as const)("marks %s with %s and says %s to screen readers", (kind, glyph, word) => {
    const { container } = render(DiffLine, { kind, text: "remote 8080:db:5432" });
    expect(container.querySelector("[aria-hidden='true']")).toHaveTextContent(glyph);
    expect(screen.getByText(word)).toHaveClass("visually-hidden");
    expect(screen.getByText("remote 8080:db:5432")).toHaveClass("mono");
  });
});

describe("Toast", () => {
  it("is a polite status for news and an alert for danger", () => {
    const { unmount } = render(Toast, { kind: "ok", message: "Deployed to 37 nodes" });
    expect(screen.getByRole("status")).toHaveTextContent("Deployed to 37 nodes");
    unmount();
    render(Toast, { kind: "danger", message: "gw-a refused the change" });
    expect(screen.getByRole("alert")).toHaveTextContent("gw-a refused the change");
  });

  it("offers its next step as a control, and can be dismissed", async () => {
    const onaction = vi.fn();
    const ondismiss = vi.fn();
    render(Toast, { kind: "danger", message: "Lost gw-a", actionLabel: "Retry", onaction, ondismiss });
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(onaction).toHaveBeenCalledOnce();
    expect(ondismiss).toHaveBeenCalledOnce();
  });
});

describe("Skeleton", () => {
  it("shows the shape of what is coming and says what it waits for", () => {
    const { container } = render(Skeleton, { rows: 3, waitingFor: "asking gw-a…" });
    expect(container.querySelectorAll(".bone")).toHaveLength(3);
    expect(screen.getByRole("status")).toHaveTextContent("asking gw-a…");
  });
});

describe("EmptyState", () => {
  it("says what the screen is for and offers its first action", async () => {
    const onaction = vi.fn();
    render(EmptyState, {
      title: "No links yet",
      body: "A link connects this device to a chisel server.",
      actionLabel: "New link",
      onaction,
    });
    expect(screen.getByRole("heading", { name: "No links yet" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "New link" }));
    expect(onaction).toHaveBeenCalledOnce();
  });
});
