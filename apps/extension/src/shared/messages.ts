import type { TranslateErrorCode } from "@ai-translate/core";
import type { SiteRule } from "./settings.ts";

/** content script 连接后台用的长连接名 */
export const PAGE_PORT = "ait-page";

export interface QueueItem {
  /** 段落 id，在一个标签页内唯一 */
  id: string;
  text: string;
  /** 段内有链接、加粗等格式时的带标记原文 */
  markup?: string;
  /** 离视口的距离，越小越先翻 */
  priority: number;
}

export type PageToBackground =
  /** source、target：这个标签页的原文语言和目标语言（弹窗里临时换过就是临时的，否则原文自动检测、目标用设置里的） */
  | { type: "enqueue"; items: QueueItem[]; source: string; target: string }
  | { type: "cancel"; ids: string[] }
  | { type: "priority"; updates: { id: string; priority: number }[] };

export type BackgroundToPage =
  | { type: "result"; id: string; text: string; cached: boolean }
  | { type: "error"; id: string; code: TranslateErrorCode; message: string };

/** 串行更新按网站规则与使用习惯，避免多标签页并发写入 chrome.storage.local 互相覆盖 */
export type SiteStateAction =
  | { kind: "set-rule"; host: string; rule: SiteRule | null }
  | { kind: "habit-on"; host: string; learnTimes: number }
  | { kind: "habit-off"; host: string; learnTimes: number }
  | { kind: "habit-asked"; host: string };

export interface SiteStateResult {
  counted?: boolean;
  learned?: SiteRule;
}

/**
 * 网页端、弹窗发给后台的一次性消息：打开设置页（content script 不能直接打开）、翻译选中的文字（划词）、
 * 报告页面翻译状态（自动开启后更新图标角标）、切换标签页翻译（弹窗）、串行更新网站规则与习惯
 */
export type RuntimeMessage =
  | { type: "open-options" }
  /** target：划词气泡里临时选的目标语言，不传就用设置里的 */
  | { type: "translate-selection"; text: string; target?: string }
  | { type: "page-state"; active: boolean }
  /** 工具栏弹窗：切换指定标签页的翻译，回复 TabStatus（页面不能翻译时为 null） */
  | { type: "toggle-tab"; tabId: number }
  | { type: "site-state"; action: SiteStateAction };

export type SelectionResult = { ok: true; text: string } | { ok: false; message: string };

/**
 * 后台、弹窗发给标签页的一次性命令。detect：检测当前页面是不是英文文章，弹窗显示和自动开启都用它；
 * set-languages：弹窗里换原文语言、目标语言，只对这个标签页临时生效（刷新页面后回到默认），正在翻译时按新语言重翻
 */
export type TabCommand = { type: "toggle" } | { type: "status" } | { type: "detect" } | { type: "set-languages"; source: string; target: string };

export interface TabStatus {
  active: boolean;
  /** 这个标签页正在用的原文语言（"auto" 或语言代码）和目标语言 */
  source: string;
  target: string;
}
