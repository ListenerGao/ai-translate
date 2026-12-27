// 打包命令行到 apps/cli/dist/ait.mjs：单个文件，装到 ~/.local/bin/ait 后由 Node 22 直接运行
import { build } from "esbuild";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const { version } = JSON.parse(readFileSync(here("./package.json"), "utf8"));
await build({
  entryPoints: [here("./src/main.ts")],
  outfile: here("./dist/ait.mjs"),
  bundle: true,
  platform: "node",
  format: "esm",
  target: "node22",
  logLevel: "warning",
  legalComments: "none",
  define: { AIT_BUILD_VERSION: JSON.stringify(version) },
  banner: { js: "#!/usr/bin/env node" },
});
console.log(`built ${here("./dist/ait.mjs")}`);
