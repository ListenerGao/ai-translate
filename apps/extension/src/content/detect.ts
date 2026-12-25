// 英文文章检测：决定要不要自动开启翻译。只在本地做，不发请求。
import { page_metrics } from "ait-wasm";
import type { InlineNode } from "@ai-translate/core";
import { BlockFinder, type FoundBlock } from "./blocks.ts";

export const ASK_MIN_LONG_CHARS = 500;
const SAMPLE_CHARS = 2000;
const MIN_SAMPLE_FOR_DETECTION = 200;

export interface PageDetection {
  /** 判定的语言：已经是目标语言的文字够多时就是目标语言；否则是内容检测结果，样本太少时用 <html lang> */
  language: string;
  /** 已经是目标语言的文字占全部可翻译文字的比例（按字数） */
  targetShare: number;
  english: boolean;
  /** 页面声明 og:type=article */
  ogArticle: boolean;
  /** 长段落（够长、链接文字不到一半）的段数和总字数 */
  longBlocks: number;
  longChars: number;
  /** 最长的一段的字数 */
  maxBlockChars: number;
  /** 正文集中度：得分最高的容器占全部长段落字数的比例（每段给父元素记全分、祖父元素记半分） */
  concentration: number;
  /** 全页链接文字占比，只算显示出来的链接 */
  linkDensity: number;
  article: boolean;
}

/** 段落里链接文字占多少 */
function linkShare(block: FoundBlock): number {
  let link = 0;
  const rec = (nodes: readonly InlineNode[], inLink: boolean) => {
    for (const n of nodes) {
      if (n.type === "text" || n.type === "atom") {
        if (inLink) link += n.text.replace(/\s+/g, "").length;
      } else rec(n.children, inLink || block.refs.get(n.id)?.tagName === "A");
    }
  };
  rec(block.nodes, false);
  const total = block.text.replace(/\s+/g, "").length;
  return total === 0 ? 0 : link / total;
}

export async function detectPage(target: string): Promise<PageDetection> {
  const finder = new BlockFinder();
  const blocks = finder.find(document.body, target);
  // DOM 元素只在本地映射成编号，Rust 用编号统计正文集中度。
  const ids = new Map<Element, number>();
  const id = (element: Element | null | undefined) => {
    if (!element) return null;
    if (!ids.has(element)) ids.set(element, ids.size);
    return ids.get(element)!;
  };
  const metrics = blocks.map((block) => ({
    length: block.text.length,
    linkShare: linkShare(block),
    parent: id(block.el.parentElement),
    grandparent: id(block.el.parentElement?.parentElement),
  }));
  const squash = (s: string) => s.replace(/\s+/g, "").length;
  // 只算页面上显示出来的链接：收起的菜单、折叠的目录里的链接没显示，innerText 对没显示的元素却会返回全部文字，
  // 而整页文字（分母）不含它们，算进来占比会虚高甚至超过 1（文档站的侧边目录）
  const linkText = [...document.body.querySelectorAll("a")].reduce((n, a) => n + (a.checkVisibility() ? squash(a.innerText ?? "") : 0), 0);
  const bodyText = squash(document.body.innerText ?? "");
  const linkDensity = bodyText === 0 ? 0 : linkText / bodyText;
  const ogArticle = document.querySelector('meta[property="og:type"]')?.getAttribute("content")?.trim().toLowerCase() === "article";

  const result = JSON.parse(page_metrics(JSON.stringify(metrics), finder.targetChars, linkDensity, ogArticle)) as
    Omit<PageDetection, "language" | "english" | "ogArticle"> & { selected: number[]; targetLanguage: boolean };
  const { selected, targetLanguage, ...stats } = result;
  const sample = (selected.length ? selected.map((i) => blocks[i]!) : blocks).map((b) => b.text).join(" ").slice(0, SAMPLE_CHARS);
  const htmlLang = document.documentElement.lang.trim().toLowerCase();
  let language = htmlLang.split("-")[0] ?? "";
  // 段落提取已经把目标语言的段落去掉了，剩下的样本只代表「不是目标语言的那部分」：先看整页是不是本来就是目标语言
  if (targetLanguage) language = target.toLowerCase().split("-")[0] ?? language;
  else if (sample.length >= MIN_SAMPLE_FOR_DETECTION) {
    const result = await chrome.i18n.detectLanguage(sample);
    const top = [...result.languages].sort((a, b) => b.percentage - a.percentage)[0];
    if (top !== undefined && top.percentage >= 50) language = top.language.split("-")[0] ?? language;
  }

  return { ...stats, language, english: language === "en", ogArticle };
}
