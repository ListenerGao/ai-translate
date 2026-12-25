import { expect, test } from "./fixtures.ts";

test("插件能加载，后台 service worker 在运行", async ({ background, extensionId }) => {
  expect(extensionId).toMatch(/^[a-p]{32}$/);
  expect(background.url()).toBe(`chrome-extension://${extensionId}/background.js`);
});

test("Wasm 随脚本打包，普通网页不能读取扩展文件", async ({ context, background, extensionId, site }) => {
  const manifest = await background.evaluate(() => chrome.runtime.getManifest());
  expect(manifest.permissions).toEqual(["storage", "scripting"]);
  expect(manifest.web_accessible_resources).toBeUndefined();
  const page = await context.newPage();
  await page.goto(`${site}/inline-format.html`);
  const accessible = await page.evaluate(async (id) => {
    const url = `chrome-extension://${id}/content.js`;
    return fetch(url).then((res) => res.ok, () => false);
  }, extensionId);
  expect(accessible).toBe(false);
});
