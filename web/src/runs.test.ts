import { describe, expect, it } from "vitest";
import { duration, plainText, stagesOf } from "./runs";

const job = (key: string, ...needs: string[]) => ({ key, needs });

describe("stages", () => {
  it("puts each job after all it needs", () => {
    const stages = stagesOf([job("deploy", "test", "build"), job("test", "build"), job("build"), job("lint")]);
    expect(stages.map((s) => s.map((j) => j.key))).toEqual([["build", "lint"], ["test"], ["deploy"]]);
  });

  it("does not hang on jobs that need each other", () => {
    expect(stagesOf([job("a", "b"), job("b", "a")]).flat()).toHaveLength(2);
    expect(stagesOf([])).toEqual([]);
  });
});

it("writes durations the way people read them", () => {
  const from = "2027-01-01T00:00:00Z";
  expect(["2027-01-01T00:00:42Z", "2027-01-01T00:03:05Z", "2027-01-01T01:12:30Z"].map((to) => duration(from, to))).toEqual(["42s", "3m 5s", "1h 12m"]);
  expect(duration(from, null, Date.parse(from) - 500)).toBe("0s");
});

it("shows logs without terminal codes", () => {
  expect(plainText("\u001b[32mok\u001b[0m\r\n10%\r50%\r100%\ndone")).toBe("ok\n100%\ndone");
});
