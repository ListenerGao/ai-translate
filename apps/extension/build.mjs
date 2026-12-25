// 打包插件到 apps/extension/dist/：后台是 ES 模块，content script 必须是 IIFE（MV3 的 content script 不支持 ES 模块）。
import { build } from "esbuild";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { existsSync } from "node:fs";
import { cp, mkdir, rm } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const dist = here("./dist/");
const root = here("../../");
const target = resolve(process.env.CARGO_TARGET_DIR ?? here("../../target"));
const bindings = resolve(target, "extension-bindings");
const env = { ...process.env, CARGO_TARGET_DIR: target };
const cargo = (args) => execFileSync("cargo", args, { cwd: root, env, stdio: "inherit" });
const tool = process.env.WASM_BINDGEN ?? resolve(target, "wasm-tools/bin/wasm-bindgen");

// 没有 Wasm 目标时，将工具链装进项目 target，不改用户的默认工具链。
const rustc = (args) => execFileSync("rustc", args, { cwd: root, env, encoding: "utf8" }).trim();
if (!existsSync(rustc(["--print", "target-libdir", "--target", "wasm32-unknown-unknown"]))) {
  const version = rustc(["--version"]).split(" ")[1];
  env.RUSTUP_HOME = resolve(target, "rustup");
  env.RUSTUP_TOOLCHAIN = version;
  execFileSync("rustup", ["toolchain", "install", version, "--no-self-update", "--profile", "minimal", "--target", "wasm32-unknown-unknown"], { cwd: root, env, stdio: "inherit" });
}
// 在项目构建目录安装对应版本的绑定工具，Wasm 内嵌到脚本中。
// 内容脚本不必请求扩展资源，也不必向网页开放任何文件。
if (!process.env.WASM_BINDGEN && !existsSync(tool)) {
  cargo(["install", "wasm-bindgen-cli", "--version", "0.2.130", "--locked", "--root", resolve(target, "wasm-tools")]);
}
cargo(["build", "--locked", "--release", "--target", "wasm32-unknown-unknown", "-p", "extension-wasm"]);
execFileSync(tool, [
  "--target", "web", "--no-typescript", "--out-dir", bindings,
  resolve(target, "wasm32-unknown-unknown/release/extension_wasm.wasm"),
], { stdio: "inherit" });

const wasm = {
  name: "ait-wasm",
  setup(builder) {
    builder.onResolve({ filter: /^ait-wasm$/ }, () => ({ path: "ait-wasm", namespace: "ait" }));
    builder.onLoad({ filter: /.*/, namespace: "ait" }, () => ({
      resolveDir: bindings,
      contents: `
        import { initSync } from "./extension_wasm.js";
        import bytes from "./extension_wasm_bg.wasm";
        export let wasmReady = false;
        try {
          initSync({ module: bytes });
          wasmReady = true;
        } catch {
          // 浏览器拒绝编译时保留界面，向用户提示重新加载。
        }
        export * from "./extension_wasm.js";
      `,
    }));
  },
};

await rm(dist, { recursive: true, force: true });
await mkdir(dist, { recursive: true });

const common = { bundle: true, target: "chrome120", logLevel: "warning", legalComments: "none", plugins: [wasm], loader: { ".wasm": "binary" } };

await Promise.all([
  build({ ...common, entryPoints: [here("./src/background/index.ts")], outfile: `${dist}background.js`, format: "esm" }),
  build({ ...common, entryPoints: [here("./src/content/index.ts")], outfile: `${dist}content.js`, format: "iife", define: { "import.meta.url": '""' } }),
  build({ ...common, entryPoints: [here("./src/options/index.ts")], outfile: `${dist}options.js`, format: "esm" }),
  build({ ...common, entryPoints: [here("./src/popup/index.ts")], outfile: `${dist}popup.js`, format: "esm" }),
]);
await cp(here("./manifest.json"), `${dist}manifest.json`);
await cp(here("./options.html"), `${dist}options.html`);
await cp(here("./popup.html"), `${dist}popup.html`);
await cp(here("./icons/"), `${dist}icons/`, { recursive: true });

console.log(`built ${dist}`);
