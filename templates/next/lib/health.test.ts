import { describe, expect, it } from "vitest";
import { buildHealth } from "./health";
import { describeUptime } from "./uptime";

describe("buildHealth", () => {
  it("reports ok with a rounded uptime and an ISO timestamp", () => {
    const health = buildHealth(new Date("2025-01-02T03:04:05.000Z"), 12.6);
    expect(health).toEqual({ status: "ok", uptimeSeconds: 13, timestamp: "2025-01-02T03:04:05.000Z" });
  });
});

describe("describeUptime", () => {
  it("formats seconds, minutes and hours", () => {
    expect(describeUptime(5)).toBe("5s");
    expect(describeUptime(65)).toBe("1m 5s");
    expect(describeUptime(3725)).toBe("1h 2m 5s");
  });

  it("never goes negative", () => {
    expect(describeUptime(-3)).toBe("0s");
  });
});
