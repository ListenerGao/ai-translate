declare module "ait-wasm" {
  export const wasmReady: boolean;
  export function plain_text(nodes: string): string;
  export function markup(nodes: string): string | undefined;
  export function strip_markers(text: string): string;
  export function parse_markup(output: string, source: string): string;
  export function already_target(text: string, target: string): boolean;
  export function page_metrics(blocks: string, targetChars: number, linkDensity: number, ogArticle: boolean): string;
  export function glossary_text(input: string): string;
  export class Pending {
    update(id: string, priority: number): void;
    take_next(): string | undefined;
    cancel(id: string): boolean;
  }
}
