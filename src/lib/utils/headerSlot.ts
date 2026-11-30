import { getContext, setContext, type Snippet } from "svelte";

const HEADER_SLOT_KEY = Symbol("app-header-slot");

export type HeaderSlotContext = {
  set: (snippet: Snippet) => void;
  clear: (snippet: Snippet) => void;
};

export function setHeaderSlotContext(ctx: HeaderSlotContext): void {
  setContext(HEADER_SLOT_KEY, ctx);
}

export function getHeaderSlotContext(): HeaderSlotContext | undefined {
  return getContext<HeaderSlotContext | undefined>(HEADER_SLOT_KEY);
}
