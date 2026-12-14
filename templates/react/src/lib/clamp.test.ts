import { describe, expect, it } from "vitest";
import { clamp } from "./clamp";

describe("clamp", () => {
  it("keeps values inside the range", () => {
    expect(clamp(5, 1, 10)).toBe(5);
  });

  it("limits values outside the range", () => {
    expect(clamp(-4, 1, 10)).toBe(1);
    expect(clamp(40, 1, 10)).toBe(10);
  });

  it("rejects an inverted range", () => {
    expect(() => clamp(1, 5, 2)).toThrow(RangeError);
  });
});
