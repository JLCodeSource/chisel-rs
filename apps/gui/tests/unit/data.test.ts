// Data views: table (sortable, selectable), card, the sentence editor, and the map's mark and
// edge, each with a word for its state (decision 0010 sections 8 and 10).
import { render, screen, within } from "@testing-library/svelte";
import userEvent from "@testing-library/user-event";
import Card from "../../src/lib/components/Card.svelte";
import MapEdge from "../../src/lib/components/MapEdge.svelte";
import MapMark from "../../src/lib/components/MapMark.svelte";
import SentenceEditor from "../../src/lib/components/SentenceEditor.svelte";
import Table from "../../src/lib/components/Table.svelte";

const columns = [
  { key: "name", label: "Name", sortable: true },
  { key: "address", label: "Address", mono: true },
  { key: "rtt", label: "RTT (ms)", sortable: true, numeric: true },
];
const rows = [
  { id: "a", name: "gw-b", address: "10.0.0.2", rtt: 30 },
  { id: "b", name: "gw-a", address: "10.0.0.1", rtt: 4 },
  { id: "c", name: "gw-c", address: "10.0.0.3", rtt: 12 },
];
const names = () =>
  screen
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("cell")[0]?.textContent?.trim());

describe("Table", () => {
  it("is a captioned table with column headers", () => {
    render(Table, { caption: "Nodes", columns, rows });
    expect(screen.getByRole("table", { name: "Nodes" })).toBeInTheDocument();
    expect(screen.getAllByRole("columnheader").map((h) => h.textContent?.trim())).toEqual([
      "Name",
      "Address",
      "RTT (ms)",
    ]);
  });

  it("sorts by a column, ascending then descending, and says so", async () => {
    render(Table, { caption: "Nodes", columns, rows });
    const header = screen.getByRole("columnheader", { name: /RTT/ });
    expect(header).toHaveAttribute("aria-sort", "none");
    await userEvent.click(within(header).getByRole("button"));
    expect(header).toHaveAttribute("aria-sort", "ascending");
    expect(names()).toEqual(["gw-a", "gw-c", "gw-b"]);
    await userEvent.click(within(header).getByRole("button"));
    expect(header).toHaveAttribute("aria-sort", "descending");
    expect(names()).toEqual(["gw-b", "gw-c", "gw-a"]);
  });

  it("does not offer sorting on a column that is not sortable", () => {
    render(Table, { caption: "Nodes", columns, rows });
    const header = screen.getByRole("columnheader", { name: "Address" });
    expect(within(header).queryByRole("button")).toBeNull();
    expect(header).not.toHaveAttribute("aria-sort");
  });

  it("selects rows with labelled checkboxes and reports the selection", async () => {
    const onselect = vi.fn();
    render(Table, { caption: "Nodes", columns, rows, selectable: true, onselect });
    await userEvent.click(screen.getByRole("checkbox", { name: "Select gw-a" }));
    expect(onselect).toHaveBeenLastCalledWith(["b"]);
    await userEvent.click(screen.getByRole("checkbox", { name: "Select all" }));
    expect(onselect).toHaveBeenLastCalledWith(["a", "b", "c"]);
  });

  it("aligns numbers with tabular figures and addresses in monospace", () => {
    render(Table, { caption: "Nodes", columns, rows });
    expect(screen.getByText("30")).toHaveClass("numeric");
    expect(screen.getByText("10.0.0.2")).toHaveClass("mono");
  });

  it("says what is missing when there are no rows", () => {
    render(Table, { caption: "Nodes", columns, rows: [], emptyLabel: "No nodes match" });
    expect(screen.getByText("No nodes match")).toBeInTheDocument();
  });
});

describe("Card", () => {
  it("is a titled region", () => {
    render(Card, { title: "gw-a" });
    expect(screen.getByRole("region", { name: "gw-a" })).toBeInTheDocument();
  });
});

describe("SentenceEditor", () => {
  it("shows a grant as a sentence whose parts are labelled choices", async () => {
    const onchange = vi.fn();
    render(SentenceEditor, {
      label: "Grant",
      parts: [
        { kind: "choice", id: "who", label: "Who", value: "ops", options: ["ops", "dev"] },
        { kind: "text", text: "may reach" },
        { kind: "choice", id: "what", label: "What", value: "db", options: ["db", "web"] },
      ],
      onchange,
    });
    expect(screen.getByRole("group", { name: "Grant" })).toHaveTextContent("may reach");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Who" }), "dev");
    expect(onchange).toHaveBeenCalledWith("who", "dev");
  });
});

describe("MapMark and MapEdge", () => {
  it("names a mark with its label and its status", () => {
    render(MapMark, { x: 10, y: 20, label: "gw-a", status: "degraded" });
    expect(screen.getByRole("img", { name: "gw-a, Degraded" })).toBeInTheDocument();
  });

  it("draws an edge whose status is in its name and its dash, not only its colour", () => {
    const { container } = render(MapEdge, { from: [0, 0], to: [10, 10], status: "down", label: "gw-a to gw-b" });
    expect(screen.getByRole("img", { name: "gw-a to gw-b, Down" })).toBeInTheDocument();
    expect(container.querySelector("line")).toHaveClass("dashed");
  });
});
