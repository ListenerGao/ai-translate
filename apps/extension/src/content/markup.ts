import type { InlineNode, ParsedNode } from "@ai-translate/core";
import { markup, parse_markup, plain_text } from "ait-wasm";

export { strip_markers as stripMarkers } from "ait-wasm";

export function plainText(nodes: readonly InlineNode[]): string {
  return plain_text(JSON.stringify(nodes));
}

export function toMarkup(nodes: readonly InlineNode[]): string | null {
  return markup(JSON.stringify(nodes)) ?? null;
}

export function parseMarkup(output: string, source: string): ParsedNode[] | null {
  return JSON.parse(parse_markup(output, source)) as ParsedNode[] | null;
}
