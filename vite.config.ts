import { createReadStream, existsSync, statSync } from "node:fs";
import { resolve, sep } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vitest/config";

/**
 * Serves the git-ignored `.demo/` folder at `/demo/` on the dev server only, so
 * the interface can be designed in a plain browser. It is never part of a build.
 */
function demoData(): Plugin {
  const root = resolve(__dirname, ".demo");
  return {
    name: "framescout-demo-data",
    apply: "serve",
    configureServer(server) {
      server.middlewares.use("/demo", (request, response, next) => {
        const file = resolve(root, decodeURIComponent((request.url ?? "/").split("?")[0]).replace(/^\/+/, ""));
        if (!file.startsWith(root + sep) || !existsSync(file) || !statSync(file).isFile()) return next();
        response.setHeader("Content-Type", file.endsWith(".json") ? "application/json" : "image/jpeg");
        response.setHeader("Cache-Control", "max-age=3600");
        createReadStream(file).pipe(response);
      });
    }
  };
}

export default defineConfig({
  plugins: [react(), demoData()],
  clearScreen: false,
  server: { strictPort: true },
  build: { target: "es2022", outDir: "dist", emptyOutDir: true },
  test: { environment: "node", include: ["src/**/*.test.ts"] }
});
