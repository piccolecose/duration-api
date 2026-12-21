import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["tests/**/*.test.ts"],
    coverage: {
      provider: "v8",
      include: ["src/**"],
      exclude: ["src/cli.ts", "src/index.ts"],
      reporter: ["text", "json-summary"],
      thresholds: { lines: 75 },
    },
  },
});
