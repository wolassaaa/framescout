/** 1/1000 s, 1/4 s, 0.5 s, 2 s, 30 s. */
export function formatShutter(seconds: number | null): string | null {
  if (seconds === null || !(seconds > 0)) return null;
  if (seconds >= 1) return `${Number.isInteger(seconds) ? seconds : seconds.toFixed(1)} s`;
  const denominator = Math.round(1 / seconds);
  // 0.3 s and 0.5 s read better as decimals than as 1/3 and 1/2.
  if (denominator <= 3 && Math.abs(1 / denominator - seconds) > 0.01) return `${seconds.toFixed(1)} s`;
  return `1/${denominator} s`;
}

export function formatAperture(value: number | null): string | null {
  if (value === null || !(value > 0)) return null;
  return `f/${Number.isInteger(value) ? value : value.toFixed(1)}`;
}

export function formatFocal(value: number | null): string | null {
  if (value === null || !(value > 0)) return null;
  return `${Math.round(value)} mm`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

/** "2026-11-16T14:03:22.45" → "2026-11-16 14:03:22". */
export function formatCaptured(value: string | null): string | null {
  if (!value) return null;
  return value.slice(0, 19).replace("T", " ");
}

/** Lower-case RAW extension for the badge, e.g. "CR2". */
export function rawExtension(path: string | null): string | null {
  if (!path) return null;
  const dot = path.lastIndexOf(".");
  return dot < 0 ? null : path.slice(dot + 1).toUpperCase();
}

/** "2026-11-16T14:03:22.45" → "14:03:22". */
export function formatClock(value: string | null): string | null {
  return value && value.length >= 19 ? value.slice(11, 19) : null;
}

/** A shoot's span: "2026-03-13 · 11:02–17:45", or "2026-03-13 → 03-15" across days. */
export function formatSpan(first: string | null, last: string | null): string | null {
  if (!first) return null;
  const day = first.slice(0, 10);
  const start = first.slice(11, 16);
  if (!last || last === first) return `${day} · ${start}`;
  if (last.slice(0, 10) === day) return `${day} · ${start}–${last.slice(11, 16)}`;
  return `${day} → ${last.slice(5, 10)}`;
}

/** Frame number for the contact sheet: 7 → "0007". */
export function frameNumber(index: number): string {
  return String(index + 1).padStart(4, "0");
}
