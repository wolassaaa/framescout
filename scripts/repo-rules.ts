// Project rules that a compiler cannot see, checked on every `npm run check`
// and in CI. Each rule replaces a sentence that used to live in AGENTS.md:
// when one fails, fix the code, or change the rule here on purpose.
//
//   node scripts/repo-rules.ts            check the repository, exit 1 on a breach

import { readdirSync, readFileSync, existsSync } from "node:fs";
import { join, relative, resolve, sep } from "node:path";

export interface Breach {
  rule: string;
  file: string;
  line: number;
  text: string;
}

/** A source file as the rules see it: a repository-relative path and its text. */
export interface Source {
  path: string;
  text: string;
}

// ---------------------------------------------------------------- helpers

const CJK = /[㐀-鿿豈-﫿　-〿＀-￯]/;

/**
 * The text with comments blanked out (newlines kept, so line numbers hold).
 * `slash` covers `//` and `/* *\/` (TypeScript and Rust). Strings are kept:
 * a `//` inside quotes is not a comment.
 */
export function withoutComments(text: string): string {
  let out = "";
  let i = 0;
  let quote: string | null = null;
  while (i < text.length) {
    const c = text[i];
    const next = text[i + 1];
    if (quote) {
      out += c;
      if (c === "\\") {
        out += next ?? "";
        i += 2;
        continue;
      }
      if (c === quote) quote = null;
      i += 1;
      continue;
    }
    if (c === "/" && next === "/") {
      while (i < text.length && text[i] !== "\n") i += 1;
      continue;
    }
    if (c === "/" && next === "*") {
      i += 2;
      while (i < text.length && !(text[i] === "*" && text[i + 1] === "/")) {
        if (text[i] === "\n") out += "\n";
        i += 1;
      }
      i += 2;
      continue;
    }
    // A Rust lifetime or char literal ('a, 'x') is not a string: only "" and `` open one.
    if (c === '"' || c === "`") quote = c;
    out += c;
    i += 1;
  }
  return out;
}

/** Rust source with its `#[cfg(test)]` module and everything after it removed (tests sit at the end of each file). */
export function withoutRustTests(text: string): string {
  const at = text.search(/^#\[cfg\(test\)\]/m);
  return at === -1 ? text : text.slice(0, at);
}

function lines(text: string): string[] {
  return text.split(/\r?\n/);
}

// ---------------------------------------------------------------- rules

/** Interface copy lives in `src/strings.ts`: no Chinese text in code elsewhere (comments are fine). */
export function copyOutsideStrings(files: Source[]): Breach[] {
  const breaches: Breach[] = [];
  for (const file of files) {
    if (!/^src\/.*\.(ts|tsx)$/.test(file.path) || file.path === "src/strings.ts" || /\.test\.ts$/.test(file.path)) continue;
    lines(withoutComments(file.text)).forEach((line, index) => {
      if (CJK.test(line))
        breaches.push({ rule: "copy-in-strings", file: file.path, line: index + 1, text: line.trim() });
    });
  }
  return breaches;
}

const DELETES = /\b(remove_file|remove_dir|remove_dir_all|DeleteFileW?|RemoveDirectoryW?)\s*\(/;
const MARKER = /deletes-own:/;

/**
 * Never permanently delete a photo. Every delete in shipped Rust code must
 * say, in a `deletes-own:` comment on its line or the line above, which file
 * of FrameScout's own it removes. `remove_dir_all` is never allowed.
 */
export function unmarkedDeletes(files: Source[]): Breach[] {
  const breaches: Breach[] = [];
  for (const file of files) {
    if (!/^(crates\/core\/src|src-tauri\/src)\/.*\.rs$/.test(file.path)) continue;
    const raw = lines(withoutRustTests(file.text));
    const code = lines(withoutComments(withoutRustTests(file.text)));
    code.forEach((line, index) => {
      if (!DELETES.test(line)) return;
      if (/remove_dir_all\s*\(/.test(line)) {
        breaches.push({ rule: "no-remove-dir-all", file: file.path, line: index + 1, text: line.trim() });
        return;
      }
      const marked = MARKER.test(raw[index]) || (index > 0 && MARKER.test(raw[index - 1]));
      if (!marked) breaches.push({ rule: "delete-needs-reason", file: file.path, line: index + 1, text: line.trim() });
    });
  }
  return breaches;
}

/**
 * Source files are read-only. Only the modules that own a write may touch the
 * disk: the cache (`derive`), the library database, the card copy (`ingest`),
 * finishing and its two destinations, XMP sidecars (written by `finish`),
 * and exports (`export`: copies in a folder the person chose; the photos
 * themselves are only read). The Tauri layer writes nothing itself.
 */
export const WRITERS = new Set([
  "crates/core/src/derive.rs",
  "crates/core/src/library.rs",
  "crates/core/src/ingest.rs",
  "crates/core/src/export.rs",
  "crates/core/src/finish.rs",
  "crates/core/src/holding.rs",
  "crates/core/src/recycle.rs"
]);
const WRITES =
  /\b(fs::write|File::create|OpenOptions|fs::rename|fs::copy|create_dir(_all)?|remove_file|remove_dir(_all)?|hard_link|set_permissions|set_modified|MoveFileExW?|CopyFileW?|IFileOperation|rename_new)\b/;

export function writesOutsideWriters(files: Source[]): Breach[] {
  const breaches: Breach[] = [];
  for (const file of files) {
    if (!/^(crates\/core\/src|src-tauri\/src)\/.*\.rs$/.test(file.path) || WRITERS.has(file.path)) continue;
    lines(withoutComments(withoutRustTests(file.text))).forEach((line, index) => {
      if (WRITES.test(line)) breaches.push({ rule: "read-only-module", file: file.path, line: index + 1, text: line.trim() });
    });
  }
  return breaches;
}

/** Dependencies a Cargo.toml names directly (any table that lists dependencies). */
export function cargoDependencies(toml: string): string[] {
  const names: string[] = [];
  let inDeps = false;
  for (const line of lines(toml)) {
    const header = line.match(/^\s*\[([^\]]+)\]/);
    if (header) {
      inDeps = /(^|\.)(dependencies|dev-dependencies|build-dependencies)$/.test(header[1].replace(/'/g, ""));
      continue;
    }
    const entry = inDeps && line.match(/^\s*([A-Za-z0-9_-]+)\s*=/);
    if (entry) names.push(entry[1]);
  }
  return names;
}

const NETWORK_CRATES = ["reqwest", "ureq", "hyper", "isahc", "curl", "attohttpc", "surf", "tauri-plugin-http", "tauri-plugin-websocket", "tauri-plugin-upload"];
const NETWORK_PACKAGES = ["axios", "node-fetch", "ky", "got", "@tauri-apps/plugin-http", "@tauri-apps/plugin-websocket", "@tauri-apps/plugin-upload"];
const RAW_CRATES = ["rawloader", "rawler", "libraw", "libraw-rs", "libraw-sys", "rsraw", "imagepipe", "quickraw", "dcraw"];
const RAW_PACKAGES = ["libraw", "libraw-wasm", "dcraw", "raw-decoder"];

/**
 * Local-first, and RAW files are paired by name only: no HTTP client and no
 * RAW decoder is a direct dependency. Adding the cloud lane or RAW previews
 * is a planned step that changes this list on purpose.
 */
export function forbiddenDependencies(files: Source[]): Breach[] {
  const breaches: Breach[] = [];
  for (const file of files) {
    if (file.path.endsWith("Cargo.toml")) {
      for (const name of cargoDependencies(file.text)) {
        if (NETWORK_CRATES.includes(name)) breaches.push({ rule: "no-network-client", file: file.path, line: 0, text: name });
        if (RAW_CRATES.includes(name)) breaches.push({ rule: "no-raw-decoder", file: file.path, line: 0, text: name });
      }
      if (file.path === "crates/core/Cargo.toml")
        for (const name of cargoDependencies(file.text))
          if (name.startsWith("tauri")) breaches.push({ rule: "core-without-tauri", file: file.path, line: 0, text: name });
    }
    if (file.path === "package.json") {
      const pkg = JSON.parse(file.text) as { dependencies?: Record<string, string>; devDependencies?: Record<string, string> };
      for (const name of Object.keys({ ...pkg.dependencies, ...pkg.devDependencies })) {
        if (NETWORK_PACKAGES.includes(name)) breaches.push({ rule: "no-network-client", file: file.path, line: 0, text: name });
        if (RAW_PACKAGES.includes(name)) breaches.push({ rule: "no-raw-decoder", file: file.path, line: 0, text: name });
      }
    }
  }
  return breaches;
}

/** The interface talks to nothing but the app: no absolute-URL fetch, no sockets. */
export function networkCalls(files: Source[]): Breach[] {
  const breaches: Breach[] = [];
  for (const file of files) {
    if (!/^src\/.*\.(ts|tsx)$/.test(file.path) || /\.test\.ts$/.test(file.path)) continue;
    lines(withoutComments(file.text)).forEach((line, index) => {
      if (/\bfetch\(\s*[`"']https?:/.test(line) || /\bnew\s+(WebSocket|EventSource)\b/.test(line) || /\bXMLHttpRequest\b/.test(line))
        breaches.push({ rule: "no-network-call", file: file.path, line: index + 1, text: line.trim() });
    });
  }
  return breaches;
}

/** What the window may do. A new permission (file system, shell, HTTP) is a deliberate change here. */
export const ALLOWED_PERMISSIONS = new Set(["core:default", "dialog:allow-open"]);

export function windowPermissions(files: Source[]): Breach[] {
  const breaches: Breach[] = [];
  for (const file of files) {
    if (!/^src-tauri\/capabilities\/.*\.json$/.test(file.path)) continue;
    const capability = JSON.parse(file.text) as { permissions?: (string | { identifier: string })[] };
    for (const permission of capability.permissions ?? []) {
      const id = typeof permission === "string" ? permission : permission.identifier;
      if (!ALLOWED_PERMISSIONS.has(id)) breaches.push({ rule: "window-permission", file: file.path, line: 0, text: id });
    }
  }
  return breaches;
}

interface ModelEntry {
  file: string;
  redistributionPermission: string;
}

/**
 * Nothing from `reference/` ships, and a model ships only with a recorded,
 * cleared licence in `models/manifest.json` (no "pending", no
 * "development-only").
 */
export function bundledFiles(files: Source[]): Breach[] {
  const breaches: Breach[] = [];
  const conf = files.find((file) => file.path === "src-tauri/tauri.conf.json");
  const manifest = files.find((file) => file.path === "models/manifest.json");
  if (!conf) return breaches;
  const bundle = (JSON.parse(conf.text) as { bundle?: { resources?: string[] | Record<string, string> } }).bundle;
  const resources = Array.isArray(bundle?.resources) ? bundle.resources : Object.keys(bundle?.resources ?? {});
  const models: ModelEntry[] = manifest ? (JSON.parse(manifest.text) as { models: ModelEntry[] }).models : [];
  for (const resource of resources) {
    const path = resource.replace(/\\/g, "/");
    if (/(^|\/)reference(\/|$)/.test(path)) breaches.push({ rule: "reference-not-shipped", file: conf.path, line: 0, text: resource });
    if (/\.onnx$|(^|\/)models\//.test(path)) {
      const entry = models.find((model) => path.endsWith(model.file));
      const cleared = entry && !/pending|development-only/i.test(entry.redistributionPermission);
      if (!cleared) breaches.push({ rule: "model-licence", file: conf.path, line: 0, text: resource });
    }
  }
  return breaches;
}

/**
 * README explains the grid's badges by name. A badge added or renamed in
 * `src/strings.ts` without README is the drift seen in agent runs, so every
 * label in `t.quality.badge` must appear in README in backticks.
 */
export function readmeBadges(files: Source[]): Breach[] {
  const strings = files.find((file) => file.path === "src/strings.ts");
  const readme = files.find((file) => file.path === "README.md");
  if (!strings || !readme) return [];
  const block = strings.text.match(/\bbadge:\s*\{([^}]*)\}/);
  if (!block) return [];
  const labels = [...block[1].matchAll(/:\s*"([^"]+)"/g)].map((match) => match[1]);
  return labels
    .filter((label) => !readme.text.includes(`\`${label}\``))
    .map((label) => ({ rule: "readme-badges", file: "README.md", line: 0, text: `badge "${label}" from src/strings.ts is not described` }));
}

export const RULES = [
  readmeBadges,
  copyOutsideStrings,
  unmarkedDeletes,
  writesOutsideWriters,
  forbiddenDependencies,
  networkCalls,
  windowPermissions,
  bundledFiles
];

export function check(files: Source[]): Breach[] {
  return RULES.flatMap((rule) => rule(files));
}

// ---------------------------------------------------------------- the repository

const SKIP = new Set(["node_modules", "target", "dist", ".git", ".demo", ".cache", "reference", "gen", ".claude"]);

export function readRepository(root: string): Source[] {
  const files: Source[] = [];
  const walk = (dir: string) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (SKIP.has(entry.name)) continue;
      const full = join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (/\.(rs|ts|tsx|json|toml)$/.test(entry.name) || full === join(root, "README.md"))
        files.push({ path: relative(root, full).split(sep).join("/"), text: readFileSync(full, "utf8") });
    }
  };
  walk(root);
  return files.filter((file) => file.path !== "package-lock.json");
}

const isMain = !!process.argv[1] && resolve(process.argv[1]) === import.meta.filename;
if (isMain && existsSync("package.json")) {
  const breaches = check(readRepository(process.cwd()));
  for (const breach of breaches)
    console.error(`${breach.file}${breach.line ? `:${breach.line}` : ""}  [${breach.rule}]  ${breach.text}`);
  if (breaches.length) {
    console.error(`\n${breaches.length} breach(es) of the project rules (scripts/repo-rules.ts).`);
    process.exit(1);
  }
  console.log("Project rules: all clear.");
}
