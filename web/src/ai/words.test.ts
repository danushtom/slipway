import { expect, test } from "vitest";
import { readable } from "./words";

test("words, choices and days are plain", () => {
  expect(readable("Library")).toBe("Library");
  expect(readable("purchase_order")).toBe("purchase order");
  expect(readable("true")).toBe("Yes");
  expect(readable("2026-12-24")).toContain("24");
  expect(readable("[not a list")).toBe("[not a list");
});

test("lists of things can be read, and nothing that is sent is hidden", () => {
  const questions = [
    { asks: "one", text: "What moves the tides?", points: 1, choices: [{ text: "The moon", right: true }, { text: "The wind", right: false }], words: [], number: "" },
    { asks: "words", text: "And who says so?", points: 2, choices: [], words: ["Newton", "Laplace"] },
  ];
  expect(readable(JSON.stringify(questions))).toBe([
    "1. What moves the tides? (asks: one, points: 1)",
    "   choices: ",
    "      – The moon (right)",
    "      – The wind (not right)",
    "2. And who says so? (asks: words, points: 2)",
    "   words: Newton, Laplace",
  ].join("\n"));
  expect(readable('["a","b"]')).toBe("a, b");
  expect(readable('[{"account":"4000","debit":5}]')).toBe("1. account: 4000, debit: 5");
});
