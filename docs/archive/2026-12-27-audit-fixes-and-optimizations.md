# 深度审查缺陷修复与工程优化施工计划

> 状态：已归档（2026-12-27 随 v0.2.6 / Build 11 验收落地，结论已回流 `README.md`、`ROADMAP.md`、`AGENTS.md` 与 `docs/development.md`）

## 目标与原则

- 彻底修复 2026-12-27 全仓深度审查发现的 1 处 Critical 崩溃、12 处 High 级缺陷、高影响 Medium 缺陷及 5 项高收益优化。
- 严格遵守 `AGENTS.md` 红线：不引入非必要外部依赖（macOS 系统代理直接走 Apple `CFNetwork.framework`），所有翻译数据不出 `127.0.0.1`，不改写历史、不提前提交或推送。
- 每批施工均补齐定向单测并运行真实行为验证，通过后再进入下一批。

---

## 第一批（P0）：Rust 桌面端崩溃、核心体验与安全边界

范围：`apps/desktop-rust/`

1. **退出弹窗崩溃修复（Critical）**：`ui.rs` 将 `Host` 句柄移出 `Ui` 的 `RefCell` 借用域，确保任何 `.runModal()` 弹窗期间退出应用不触发 `BorrowMutError` panic 且 `Host::drop` 正常停服。
2. **macOS 系统代理支持（High）**：`download.rs` 通过 Apple `CFNetwork.framework`（`CFNetworkCopySystemProxySettings`）读取系统 HTTP/HTTPS 代理与 `ExceptionsList`（零新增三方 crate，优先环境变量），同步修复「系统代理自动生效」承诺。
3. **`/Applications` 登录项与 `AppTranslocation` 拦截（High）**：`system.rs`、`ui.rs`、`settings.rs` 兼容 `/Applications/AI Translate.app` 与 `~/Applications/AI Translate.app`，启动时检测 AppTranslocation 并提示拖入「应用程序」。
4. **剪贴板 `nil` 类型容错（High）**：`system.rs` 的 `snapshot()` 跳过返回 `None` 的延迟/占位粘贴板类型，避免 `⌘C` 划词误报失败。
5. **划词卡片点击误关与监听清理（High）**：`ui.rs` 的本地鼠标监听忽略卡片窗口内点击并在点击时实时判定坐标；为 `Ui` 补 `Drop` 清理 `NSEvent` 监听。
6. **下载期间设置页并发解耦（High）**：`settings.rs` 将 `COPY_URL`/`COPY_KEY`/`INSTALL_CLI` 提前至任务锁之前，将模型下载拆为独立 `download_job`。
7. **`Translation::memo` 失效机制（High）**：`data.rs`、`translation.rs`、`ui.rs` 在 `RETRY`、`clear()`、保存术语表、切换模型和重启服务时清空内存译文缓存。
8. **下载/流式超时与磁盘预检（High）**：`download.rs` 改用 `connect_timeout(15s)` + `read_timeout(30s)`、下载前检查剩余磁盘空间、自动截断超大 `.part`；`client.rs` 改用连接/读超时并取消流式 600s 总耗时封顶、启动端口探测 `status()` 用短超时。
9. **CLI 升级覆写、LaunchAgent 回退与异步启动（High + Opt）**：`runtime.rs` 允许覆盖自有标记的旧版 `~/.local/bin/ait`；LaunchAgent 失败回退内置 Rust `aitd`，仅在已有模型时预热；`Host::drop` 超时补 `SIGKILL` + `wait()`；`ui.rs` 异步执行 `Host::start()` 不阻塞主线程首屏，并在 `REFRESH_SERVICE` 重连 `None`。
10. **桌面端高频细节修复（Medium + Opt）**：
    - `system.rs` + `settings.rs` + `ui.rs`：快捷键「恢复默认」免自冲突、录键取消、刷新辅助功能权限、移植 `SpeechVoice` 语音优选（过滤趣味语音与优选 `zh-CN`/`en-US`）、`card_frame()` 兜底防 panic。
    - `ui.rs`：`NSTimer` 加入 `NSRunLoopCommonModes` 解决拖动缩放/滚动条卡顿。
    - `data.rs` + `translation.rs`：修复 `resolve_target` 对 `・`/`ー` 及中英混排技术句误判，文件自动语言判定过滤代码块与 URL。
    - `settings.rs`：模型下载进度原地刷新标签（不每 1% 重建整页丢焦点）、下载完成不强切标签页且保留提示、校验镜像 URL 后再落盘、允许术语表「重新读取」确认放弃修改。
    - `widgets.rs` + `translation.rs`：修复 `anchors()` 越界防护、`\r\n` 同步滚动、`render()` 同步 `scroll.1`、`FileDropView` 右卡拖放、`logo_img` 不原地修改全局单例、`source_placeholder` 点击穿透、`error_banner` 与卡片错误展示、缓存动态 `NSColor` 与提升深色高亮对比度。

**第一批验证**：`cargo fmt`、`cargo clippy -D warnings`、`cargo test -p ai-translate-desktop`（新增代理/剪贴板/自动语种/CLI 覆写/语音排序单测）、`python3 tests/desktop-rust.py`、多场景 `--snapshot` 视觉自检。

---

## 第二批（P1）：Rust 核心、服务端 `aitd`、CLI `ait` 与打包瘦身

范围：`crates/core/`、`crates/aitd/`、`crates/ait/`、`Cargo.toml`、`scripts/`

1. **`Model::close()` 无阻塞停服与崩溃恢复锁修复（High）**：`crates/aitd/src/model.rs` 停服不再等 `access.write()`（直接发 `SIGTERM` + 5s `SIGKILL`）；`last_use` 移出 `runtime` 互斥锁且仅成功时更新；`recover()` 补 5s 后 `SIGKILL`；`manage()` 与 `POST /api/model/load` 允许从 `error`/`stopped` 态重启当前量化版本并清旧 `detail`。
2. **SRT 越界 Panic 与 Markdown O(N²)/引用块修复（High + Medium）**：`crates/core/src/document/srt.rs` 合并相邻文本节点、全文校验标记与索引边界检查；`markdown/inline.rs` 记忆失败扫描偏移降为 O(N)；`markdown.rs` 限定 frontmatter 仅在 `depth == 0` 生效。
3. **`aitd` 存储、缓存、队列与 HTTP 边界加固（Medium + Opt）**：
   - `storage.rs` 原子创建 `api-key`（`NamedTempFile` 600 + `sync_all` + `persist_noclobber`）并去 BOM。
   - `cache.rs` 加 `PRAGMA busy_timeout = 5000`、`prepare_cached` 与批量查缓存事务。
   - `queue.rs` 任务加 `Drop` 守卫防 panic 漏并发槽，区分纯文本与 markup 的在途合并键。
   - `http.rs` 严格 UTF-8 与 413/400 区分、trim 请求术语表、校验并归一化 `source` 语言、缓存已解析术语表且不持锁 `sync_all`、`/api/translate-document` 限段落上限并用 `spawn_blocking` 解析。
   - `cache_key.rs` 使用 `LazyLock` 缓存 ICU `Collator`。
4. **`ait` CLI 动态分批、空闲超时与 `Ctrl+C` 修复（High + Medium）**：`crates/ait/src/client.rs` 与 `main.rs` 按 <= 512 KB 且 <= 200 段动态分批、改用连接超时 + 120s 分片空闲超时、异步读取 stdin 响应 `Ctrl+C`、修正离线提示引导先打开桌面应用、修 `--` / `status` / `--from AUTO` / 文件错误分类 / 进度换行。
5. **二进制瘦身与脚本/打包治理（High + Medium + Opt）**：
   - 根 `Cargo.toml` 增加 `[workspace.package] version = "0.2.5"` 统一 4 个 crate 版本，新增 `[profile.release]`（`strip = "symbols"`、`lto = "thin"`、`codegen-units = 1`）；移除 `aitd` 与 `ait` 未用的 `rustls-tls` 特性。
   - `scripts/package-release-rust.sh` 改用正式包名 `AI-Translate-$VERSION-macos-arm64.zip`（旧 `package-release.sh` 改名 `-legacy-macos-arm64.zip`）、修 `AIT_SKIP_EXT_BUILD` 顺序与版本校验、检所有 `dylib` 依赖、`cargo metadata` 加 `--filter-platform aarch64-apple-darwin`、清理 `THIRD_PARTY_NOTICES.md` 旧 Wasm 字样并同步 `使用说明.txt`。
   - `scripts/install-desktop.sh` 加 `trap` 保护私钥与钥匙串并透出签名错误；`scripts/download-model.sh` 强制 HTTPS 与 `QUANT` 校验并修 HTTP 416；`scripts/build-desktop-rust.sh` 设可执行权限、只拷必需 dylib、清理旧 `dev.*`；`scripts/aitd-service.sh` 支持 Rust `aitd`；`scripts/qa.ts` 与 `check-page.mjs` 遵守 `AIT_HOME`。

**第二批验证**：`cargo test --workspace`、`npm run test:rust`、实测 Rust 发布包签名与体积对比、验证 `ait` CLI 行为与 `aitd` 停服清理。

---

## 第三批（P2）：Chrome 浏览器插件与 TS / Node 栈修复

范围：`apps/extension/`、`packages/core/`、`apps/server/`、`apps/cli/`

1. **Chrome 插件 5 项高影响修复（High）**：
   - `content/view.ts`：「只看译文」仅给直接行内子元素标 `data-ait-orig` 隐藏，保留嵌套列表/代码块/段落。
   - `options/index.ts`：只写入表单 6 字段，不再覆盖并发修改的 `siteRules` / `siteHabits`，初始化前禁用提交/测试按钮。
   - `content/selection.ts` & `speech.ts`：`#onScroll` 加 `#inside(event)` 守卫；补 `#disposed` 标志、`try/catch` 包装 `chrome.i18n.detectLanguage`、`Speaker` 加 `#token` 防异步取消竞态。
   - `background/index.ts`：每个连接端口用独立 `portSeq` 前缀取消，不再误杀划词或新端口任务；串行化 `siteRules` / `siteHabits` 写入避免跨标签页覆盖。
2. **插件 SPA 与边缘页面健壮性（Medium）**：
   - `content/session.ts`：`start()` 异步后校验状态防泄漏、`#scan()` 清理断连 DOM 节点并重翻内容变更的复用节点、防护空 `document.body`。
   - `content/blocks.ts`：`inline()` 与 `blockOf()` 跳过行内排除元素（`<select>`、`<button>`、`<svg>`、`[data-ait-skip]`、`<ait-translation>`）。
   - `content/auto.ts`、`detect.ts`、`index.ts`：忽略普通 `#anchor` 跳动、空 `document.body` 保护、补 `onMessage` 异常捕获与 `sendMessage` 同步异常保护。
3. **TS 核心、Node `aitd` 与 Node CLI 修复及跨栈对齐（High + Medium）**：
   - `packages/core/src/aitd-client.ts`：正确将流读 `TimeoutError` 归为 `"timeout"`，`readLines()` 用 `try/finally` 释放 reader 并 flush `decoder.decode()`。
   - `packages/core/src/cache-key.ts`：固定 `localeCompare(b, "en-US")` 与 Rust 缓存键 100% 对齐。
   - `packages/core/src/formats/markdown.ts`：修空表格单元格空格翻倍、frontmatter 仅限顶层、加 `depth < 128` 递归上限。
   - `packages/core/src/pipeline.ts`：在途去重提前到 `scheduler.enqueue` 之前。
   - `apps/server/src/model.ts`、`catalog.ts`、`cache.ts`、`main.ts`：`ExternalModel` 构造校验 `checkLocalEndpoint()`（补齐红线）；`ModelCatalog` 串行加锁防删回滚模型；`ManagedModel` 加 `#closing` 保护与 `ESRCH` 容错；`SqliteCache` 加 `busy_timeout = 5000` 与 `#closed` 检查；校验 `AIT_QUANT`；`echo: process.stdout.isTTY`。
   - `apps/cli/build.mjs`、`main.ts`、`files.ts`：注入 `AIT_BUILD_VERSION` 修 `ait --version` `ENOENT`；校验本地端点与原子写文件。

**第三批验证与总回归**：`npm run typecheck`、`npm test`（含新增定向测试）、`npm run build`、`npm run test:rust`、`python3 tests/desktop-rust.py`、重打新版发布包并装入 `~/Applications/AI Translate.app` 重启确认就绪，汇总交由主人统一验收。

---

## 实测验证摘要

- **类型与静态检查**：`npm run typecheck`（5 个 TS 工程 0 错）、`npm run build`（插件 `172 KB`，独立 `ait.mjs --version` 输出 `ait 0.2.5`）、`cargo fmt --all --check` 与 `cargo clippy --workspace --all-targets -- -D warnings` 全部 0 告警通过。
- **单测与集成测试**：
  - `npm test`：**211 / 211 通过**（含 `ExternalModel` 本地地址红线单测、Markdown 表格/引用块回归测试）。
  - `cargo test --workspace`：**27 / 27 通过**（Rust 桌面端 12 项 + `ait-core` / `aitd` / `ait` 15 项，含系统代理与 `ExceptionsList`、语音筛选、CLI 覆写保护、自动语种识别、SRT 越界防护、Markdown 线性复杂度测试）。
  - Rust `ait` + `aitd` 集成测试：`apps/cli/src/main.test.ts` **20 / 20 通过**，`tests/rust-aitd.ts` 通过。
  - Rust 桌面端 AppKit 探针：`python3 tests/desktop-rust.py` 全部 11 项通过。
  - Chrome 浏览器插件 Playwright E2E（对接瘦身版 Rust `aitd`）：首次全量 54 项捕获 `blocks.ts` 中 `<code>` 原子顺序回归（53/54），修复 `blocks.ts` 后重跑 `inline-format.spec.ts`、`scroll.spec.ts`、`structures.spec.ts` **17 / 17 通过**（累计 **54 / 54 通过**）。
- **二进制与发布包瘦身实测**：
  - `AITranslate`：`7.1 MB -> 4.6 MB`（`-35%`）
  - `aitd`：`8.7 MB -> 4.8 MB`（`-45%`）
  - `ait`：`6.3 MB -> 2.9 MB`（`-54%`）
  - 三项合计：`22.1 MB -> 12.3 MB`（减少 `9.8 MB`，`-44.3%`）
  - 正式发布包 `release/AI-Translate-0.2.5-macos-arm64.zip`：`20,344,626 B`（19.4 MiB）`-> 17,319,905 B`（16.5 MiB，减少 `3.0 MB`，`-14.9%`），App 解压体积 `41 MB`，`codesign --verify --deep --strict` 通过，`THIRD_PARTY_NOTICES.md` 与 `rust-crates-NOTICES.txt` 已清理旧 Wasm 及非 macOS 依赖项。
- **真机安装与就绪验收**：已将新版签名应用覆盖装入 `~/Applications/AI Translate.app` 并重启，`/api/status` 返回 `version: 0.2.5`、`state: ready`、`quant: Q8_0`、`cache.entries: 6124`。
