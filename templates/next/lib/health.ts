export type Health = {
  status: "ok";
  uptimeSeconds: number;
  timestamp: string;
};

export function buildHealth(now: Date = new Date(), uptime: number = process.uptime()): Health {
  return {
    status: "ok",
    uptimeSeconds: Math.round(uptime),
    timestamp: now.toISOString(),
  };
}
