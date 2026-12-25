// 工具栏弹窗：原文 / 目标语言、模型和本机服务状态、按网站设置、显示方式切换、翻译开关。
// 默认操作当前窗口的活动标签页；网址带 ?tab=<id> 时操作指定标签页（e2e 点不了浏览器工具栏，靠它测试）。
import { AITD_API, TranslateError, aitdHealth, aitdStatus, checkLocalEndpoint } from "@ai-translate/core";
import type { PageDetection } from "../content/detect.ts";
import { LANGUAGES, languageLabel } from "../shared/languages.ts";
import type { RuntimeMessage, TabCommand, TabStatus } from "../shared/messages.ts";
import { flipDisplayMode, loadSettings, saveSettings, type DisplayMode, type Settings, type SiteRule } from "../shared/settings.ts";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const source = $<HTMLSelectElement>("source");
const target = $<HTMLSelectElement>("target");
const siteRule = $<HTMLSelectElement>("site-rule");
const modeButton = $<HTMLButtonElement>("mode");
const toggleButton = $<HTMLButtonElement>("toggle");

let tabId = -1;
let host = "";
let active = false;
let detected: PageDetection | null = null;
let settings: Settings;
/** 这个标签页正在用的原文语言、目标语言（弹窗里换的只对这个标签页临时生效，不改设置）；页面不能翻译时为 null */
let pageSource: string | null = null;
let pageTarget: string | null = null;

// ---------- 快捷键显示 ----------

const KEY_SYMBOLS: Record<string, string> = { Alt: "⌥", Option: "⌥", Shift: "⇧", Command: "⌘", Ctrl: "⌃", MacCtrl: "⌃" };

/** chrome.commands 给的快捷键可能是「⌥⇧M」也可能是「Alt+Shift+M」，统一拆成一个个键帽 */
function keycaps(shortcut: string): string[] {
  if (shortcut === "") return [];
  return shortcut.includes("+") ? shortcut.split("+").map((k) => KEY_SYMBOLS[k] ?? k) : [...shortcut];
}

async function renderShortcuts(): Promise<void> {
  const commands = await chrome.commands.getAll();
  const fill = (id: string, name: string) => {
    const caps = keycaps(commands.find((c) => c.name === name)?.shortcut ?? "");
    $(id).replaceChildren(...caps.map((k) => Object.assign(document.createElement("kbd"), { textContent: k })));
  };
  fill("toggle-keys", "toggle-translate");
  fill("mode-keys", "toggle-display-mode");
}

// ---------- 渲染 ----------

function renderLanguages(): void {
  const from = pageSource ?? "auto";
  if (from === "auto") {
    $("source-label").textContent = detected?.language ? languageLabel(detected.language) : "自动检测";
    $("source-sub").textContent = "自动检测";
  } else {
    $("source-label").textContent = languageLabel(from);
    $("source-sub").textContent = "仅本页临时";
  }
  const to = pageTarget ?? settings.target;
  $("target-label").textContent = languageLabel(to);
  $("target-sub").textContent = to === settings.target ? "目标语言" : "仅本页临时";
  source.value = from;
  target.value = to;
}

function renderMode(mode: DisplayMode): void {
  const bilingual = mode === "bilingual";
  modeButton.setAttribute("aria-pressed", String(!bilingual));
  modeButton.setAttribute("aria-label", bilingual ? "当前为双语对照，点击切换为仅译文" : "当前为仅译文，点击切换为双语对照");
  $("mode-tip-text").innerHTML = bilingual ? "当前为双语对照<br>点击切换为仅译文" : "当前为仅译文<br>点击切换为双语对照";
}

function renderToggle(): void {
  $("toggle-label").textContent = active ? "还原" : "翻译";
}

function renderDetection(): void {
  const hint = $("detect");
  if (detected === null) return;
  if (!detected.english) hint.textContent = "这个页面不是英文，不会自动翻译";
  else if (!detected.article) hint.textContent = "英文页面，但不像文章，不会自动翻译";
  else hint.textContent = settings.autoTranslate ? "英文文章，打开时会自动翻译" : "英文文章（自动翻译已在设置里关闭）";
}

/** 本机翻译服务 aitd 和模型的状态：先看 aitd 在不在（/health 不要密钥），再看模型是运行中、启动中还是已休眠 */
async function renderStatus(): Promise<void> {
  const show = (state: "ok" | "bad" | "warn" | "idle", text: string, title = "") => {
    $("dot").dataset.state = state;
    $("status").textContent = text;
    $("status").title = title;
  };
  if (!checkLocalEndpoint(settings.endpoint).ok) return show("bad", "服务地址不对");
  const api = await aitdHealth(settings.endpoint);
  if (api === null) return show("bad", "aitd 没启动", "打开 AI Translate 桌面应用就会启动它（已经开着的话，在它的「设置 → 翻译服务」核对服务地址）；从源码安装的，在项目目录运行 scripts/aitd-service.sh install 或 npm run aitd");
  if (api !== AITD_API) return show("bad", "版本对不上", "插件和 aitd 更新到同一版本");
  if (settings.apiKey.trim() === "") return show("warn", "还没填密钥");
  try {
    const { model } = await aitdStatus(settings);
    if (model.quant !== undefined) $("model-name").textContent = `Index-Translate-2B · ${model.quant}`;
    if (model.state === "ready") return show("ok", "运行中");
    if (model.state === "starting") return show("warn", "启动中");
    if (model.state === "stopped") return show("idle", "已休眠", "用到时自动启动");
    return show("bad", "出错", model.detail ?? "");
  } catch (err) {
    return show("bad", err instanceof TranslateError && err.code === "unauthorized" ? "密钥不对" : "连不上 aitd");
  }
}

// ---------- 操作 ----------

async function toggle(): Promise<void> {
  toggleButton.disabled = true;
  const status: TabStatus | null = await chrome.runtime.sendMessage({ type: "toggle-tab", tabId } satisfies RuntimeMessage);
  if (status?.wasmFailed) {
    $("detect").textContent = "插件核心加载失败，请重新加载插件并刷新网页";
    return;
  }
  active = status?.active ?? active;
  renderToggle();
  toggleButton.disabled = false;
}

/**
 * 语言改了：只对这个标签页临时生效、不改设置（默认目标语言在设置页改，原文语言默认自动检测，主人 2026-11-09 定），
 * 正在翻译时页面自己按新语言重翻
 */
async function changeLanguages(): Promise<void> {
  const command: TabCommand = { type: "set-languages", source: source.value, target: target.value };
  const status: TabStatus | null = await chrome.tabs.sendMessage(tabId, command).catch(() => null);
  if (status !== null) {
    pageSource = status.source;
    pageTarget = status.target;
  }
  renderLanguages();
}

async function setRule(rule: SiteRule | "auto"): Promise<void> {
  const settings = await loadSettings();
  const siteRules = { ...settings.siteRules };
  if (rule === "auto") delete siteRules[host];
  else siteRules[host] = rule;
  // 自己定了规则，之前记的使用习惯作废，从头算
  const siteHabits = { ...settings.siteHabits };
  delete siteHabits[host];
  await saveSettings({ siteRules, siteHabits });
  // 当前页面跟着规则走：选「总是翻译」就开启，选「从不翻译」就还原
  if ((rule === "always" && !active) || (rule === "never" && active)) await toggle();
}

// ---------- 初始化 ----------

async function targetTab(): Promise<chrome.tabs.Tab | undefined> {
  const id = Number(new URLSearchParams(location.search).get("tab"));
  if (Number.isInteger(id) && id > 0) return chrome.tabs.get(id);
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  return tab;
}

async function init(): Promise<void> {
  source.replaceChildren(new Option("自动检测", "auto"), ...LANGUAGES.map((l) => new Option(`${l.name} (${l.native})`, l.code)));
  target.replaceChildren(...LANGUAGES.map((l) => new Option(`${l.name} (${l.native})`, l.code)));
  settings = await loadSettings();
  renderLanguages();
  renderMode(settings.displayMode);
  void renderStatus();
  void renderShortcuts();

  const tab = await targetTab();
  const status: TabStatus | null =
    tab?.id === undefined ? null : await chrome.tabs.sendMessage(tab.id, { type: "status" } satisfies TabCommand).catch(() => null);
  if (status?.wasmFailed) {
    $("detect").textContent = "插件核心加载失败，请重新加载插件并刷新网页";
    source.disabled = target.disabled = true;
    return;
  }
  if (tab?.id === undefined || tab.url === undefined || status === null) {
    $("detect").textContent = "此页面无法翻译：浏览器内置页面、应用商店等不允许插件运行；插件刚安装完成后，已打开的页面需刷新后才能使用";
    source.disabled = target.disabled = true;
    return;
  }
  tabId = tab.id;
  host = new URL(tab.url).hostname;
  active = status.active;
  pageSource = status.source;
  pageTarget = status.target;
  renderToggle();
  toggleButton.disabled = false;
  siteRule.value = settings.siteRules[host] ?? "auto";
  siteRule.disabled = false;
  siteRule.title = host;

  detected = await chrome.tabs.sendMessage(tabId, { type: "detect" } satisfies TabCommand).catch(() => null);
  renderLanguages();
  renderDetection();
}

toggleButton.addEventListener("click", () => void toggle());
modeButton.addEventListener("click", () => void flipDisplayMode().then(renderMode));
source.addEventListener("change", () => void changeLanguages());
target.addEventListener("change", () => void changeLanguages());
siteRule.addEventListener("change", () => void setRule(siteRule.value as SiteRule | "auto"));
$("options").addEventListener("click", () => void chrome.runtime.openOptionsPage());

void init();
