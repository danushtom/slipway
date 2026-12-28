import { expect, test } from "vitest";
import { fromSaid } from "./queries";
import type { Said } from "./queries";

const project = { fields: [{ id: "f1", name: "Browser", kind: "text" as const, options: [], types: [], on_card: false }] };
const said = (conditions: Said["conditions"], sort_by = ""): Said => ({ match: "all", conditions, sort_by, descending: true, missing: "" });

test("what the AI says becomes a query that can run", () => {
  const found = fromSaid(said([
    { field: "category", test: "is_not", values: ["done"] },
    { field: "priority", test: "is", values: ["1", "2"] },
    { field: "assignee", test: "is", values: [""] },
    { field: "updated", test: "within", values: ["7"] },
    { field: "field:f1", test: "not_empty", values: ["left over"] },
  ], "priority"), project);
  expect(found.conditions.map((one) => one.values)).toEqual([["done"], [1, 2], [null], [7], []]);
  expect(found.sort).toEqual({ field: "priority", descending: true });
});

test("what does not exist or can't be asked is left out", () => {
  const found = fromSaid(said([
    { field: "field:gone", test: "is", values: ["x"] },
    { field: "type", test: "contains", values: ["bug"] },
    { field: "points", test: "min", values: ["many"] },
    { field: "title", test: "contains", values: ["login"] },
  ], "colour"), project);
  expect(found).toEqual({ match: "all", conditions: [{ field: "title", test: "contains", values: ["login"] }], sort: null });
});
