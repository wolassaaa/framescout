import { describe, expect, it } from "vitest";
import { formatAperture, formatBytes, formatCaptured, formatFocal, formatShutter, rawExtension } from "./format";

describe("format", () => {
  it("formats shutter speeds the way cameras show them", () => {
    expect(formatShutter(1 / 1000)).toBe("1/1000 s");
    expect(formatShutter(1 / 4)).toBe("1/4 s");
    expect(formatShutter(0.3)).toBe("0.3 s");
    expect(formatShutter(2)).toBe("2 s");
    expect(formatShutter(null)).toBeNull();
  });

  it("formats aperture, focal length, size and time", () => {
    expect(formatAperture(2.8)).toBe("f/2.8");
    expect(formatAperture(8)).toBe("f/8");
    expect(formatFocal(399.6)).toBe("400 mm");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(8.4 * 1024 * 1024)).toBe("8.4 MB");
    expect(formatCaptured("2026-11-16T14:03:22.45")).toBe("2026-11-16 14:03:22");
    expect(rawExtension("D:/a/IMG_0001.cr2")).toBe("CR2");
    expect(rawExtension(null)).toBeNull();
  });
});

describe("contact-sheet labels", () => {
  it("formats clock times, spans and frame numbers", async () => {
    const { formatClock, formatSpan, frameNumber } = await import("./format");
    expect(formatClock("2026-03-13T11:54:46.96")).toBe("11:54:46");
    expect(formatClock(null)).toBeNull();
    expect(formatSpan("2026-03-13T11:02:00", "2026-03-13T17:45:10")).toBe("2026-03-13 · 11:02–17:45");
    expect(formatSpan("2026-03-13T11:02:00", "2026-03-15T09:00:00")).toBe("2026-03-13 → 03-15");
    expect(formatSpan("2026-03-13T11:02:00", null)).toBe("2026-03-13 · 11:02");
    expect(formatSpan(null, null)).toBeNull();
    expect(frameNumber(6)).toBe("0007");
  });
});
