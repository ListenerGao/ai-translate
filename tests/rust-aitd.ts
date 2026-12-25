// 黑盒测试使用隔离目录、随机服务端口和本机模拟模型。
import { spawn } from "node:child_process";
import { once } from "node:events";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

export const rustAitd = process.env.AITD_TEST_BINARY;

interface Options {
  home: string;
  key: string;
  port: number;
  modelUrl?: string;
  command?: string;
  modelPort?: number;
}

export async function startRustAitd(options: Options) {
  if (!rustAitd) throw new Error("缺少 Rust 服务路径");
  writeFileSync(join(options.home, "api-key"), options.key, { mode: 0o600 });
  const child = spawn(rustAitd, [], {
    env: {
      PATH: process.env.PATH,
      HOME: process.env.HOME,
      TMPDIR: process.env.TMPDIR,
      AIT_HOME: options.home,
      AIT_PORT: String(options.port),
      AIT_MODEL_URL: options.modelUrl,
      AIT_LLAMA_SERVER: options.command,
      AIT_LLAMA_PORT: options.modelPort?.toString(),
      AIT_EXIT_WITH_PARENT: "1",
    },
    stdio: ["pipe", "pipe", "inherit"],
  });
  const stopped = once(child, "exit");
  const lines = createInterface({ input: child.stdout });
  const stop = async () => {
    child.stdin.end();
    await stopped;
  };
  try {
    const [line] = await once(lines, "line", { signal: AbortSignal.timeout(5000) });
    const url = String(line).match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
    if (!url) throw new Error("Rust 服务启动失败");
    return { url, port: Number(new URL(url).port), close: stop };
  } catch (error) {
    child.kill();
    throw error;
  } finally {
    lines.close();
  }
}
