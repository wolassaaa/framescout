import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  bundledFiles,
  check,
  copyOutsideStrings,
  forbiddenDependencies,
  networkCalls,
  readRepository,
  readmeBadges,
  unmarkedDeletes,
  windowPermissions,
  withoutComments,
  writesOutsideWriters
} from "../scripts/repo-rules";

const rules = (breaches: { rule: string }[]) => breaches.map((breach) => breach.rule);

describe("the project rules", () => {
  it("hold for the repository as it is", () => {
    expect(check(readRepository(resolve(__dirname, "..")))).toEqual([]);
  });

  it("keep interface copy in strings.ts", () => {
    const files = [
      { path: "src/components/A.tsx", text: '// 注释可以\nconst a = <p title="保留">x</p>;' },
      { path: "src/strings.ts", text: 'export const t = { keep: "保留" };' },
      { path: "src/lib/b.test.ts", text: 'expect(x).toBe("保留");' }
    ];
    expect(copyOutsideStrings(files)).toMatchObject([{ rule: "copy-in-strings", file: "src/components/A.tsx", line: 2 }]);
  });

  it("do not take a // inside a string for a comment", () => {
    expect(withoutComments('const u = "http://x"; // 中文')).toBe('const u = "http://x"; ');
  });

  it("ask every delete in shipped Rust for its reason, and refuse remove_dir_all", () => {
    const text = [
      "fn a() {",
      "    // deletes-own: our temporary file",
      "    let _ = fs::remove_file(&temporary);",
      "    fs::remove_file(photo)?;",
      "    fs::remove_dir_all(folder)?;",
      "}",
      "#[cfg(test)]",
      "mod tests { fn t() { fs::remove_file(x).unwrap(); } }"
    ].join("\n");
    const breaches = unmarkedDeletes([{ path: "crates/core/src/x.rs", text }]);
    expect(breaches.map((breach) => [breach.rule, breach.line])).toEqual([
      ["delete-needs-reason", 4],
      ["no-remove-dir-all", 5]
    ]);
  });

  it("keep reading modules read-only", () => {
    const text = "fn scan() { std::fs::write(path, b\"x\").unwrap(); }";
    expect(rules(writesOutsideWriters([{ path: "crates/core/src/scan.rs", text }]))).toEqual(["read-only-module"]);
    expect(writesOutsideWriters([{ path: "crates/core/src/derive.rs", text }])).toEqual([]);
    expect(rules(writesOutsideWriters([{ path: "src-tauri/src/lib.rs", text }]))).toEqual(["read-only-module"]);
  });

  it("refuse HTTP clients, RAW decoders and Tauri in the core", () => {
    const core = '[package]\nname = "c"\n\n[dependencies]\nreqwest = "0.12"\ntauri = "2"\n\n[target.\'cfg(windows)\'.dependencies]\nrawloader = "0.37"\n';
    const pkg = JSON.stringify({ dependencies: { axios: "1" }, devDependencies: { vitest: "5" } });
    expect(
      rules(
        forbiddenDependencies([
          { path: "crates/core/Cargo.toml", text: core },
          { path: "package.json", text: pkg }
        ])
      ).sort()
    ).toEqual(["core-without-tauri", "no-network-client", "no-network-client", "no-raw-decoder"]);
  });

  it("let the interface fetch only from the app", () => {
    const text = 'fetch("/demo/manifest.json");\nfetch("https://api.example.com");\nnew WebSocket(url);';
    expect(networkCalls([{ path: "src/api.ts", text }]).map((breach) => breach.line)).toEqual([2, 3]);
  });

  it("refuse window permissions nobody chose", () => {
    const text = JSON.stringify({ permissions: ["core:default", "dialog:allow-open", "fs:allow-remove"] });
    expect(rules(windowPermissions([{ path: "src-tauri/capabilities/default.json", text }]))).toEqual(["window-permission"]);
  });

  it("make README name every badge label", () => {
    const strings = 'export const t = { quality: { badge: { review: "存疑", reject: "失焦", best: "主体最佳" } } };';
    const readme = "缩略图角上：`失焦`、`存疑`。";
    expect(
      readmeBadges([
        { path: "src/strings.ts", text: strings },
        { path: "README.md", text: readme }
      ]).map((breach) => breach.text)
    ).toEqual(['badge "主体最佳" from src/strings.ts is not described']);
  });

  it("ship no reference code and no model without a cleared licence", () => {
    const conf = JSON.stringify({ bundle: { resources: ["../reference/strategies", "../models/a.onnx", "../models/b.onnx"] } });
    const manifest = JSON.stringify({
      models: [
        { file: "a.onnx", redistributionPermission: "development-only-pending-review" },
        { file: "b.onnx", redistributionPermission: "apache-2.0" }
      ]
    });
    const breaches = bundledFiles([
      { path: "src-tauri/tauri.conf.json", text: conf },
      { path: "models/manifest.json", text: manifest }
    ]);
    expect(breaches.map((breach) => [breach.rule, breach.text])).toEqual([
      ["reference-not-shipped", "../reference/strategies"],
      ["model-licence", "../models/a.onnx"]
    ]);
  });
});
