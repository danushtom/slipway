import { useSyncExternalStore } from "react";

// Whether the panel of the assistant is open, and what it was opened with. Kept outside of the
// pages, as things on any page can open it.

interface Panel { open: boolean; /** A question to send right away, with a number that tells two apart. */ ask: { text: string; n: number } | null }

let panel: Panel = { open: false, ask: null };
const listeners = new Set<() => void>();

function set(next: Partial<Panel>) {
  panel = { ...panel, ...next };
  for (const tell of listeners) tell();
}
export const closeAssistant = () => set({ open: false });
export const toggleAssistant = () => set({ open: !panel.open });
export const askAssistant = (text: string) => set({ open: true, ask: { text, n: (panel.ask?.n ?? 0) + 1 } });

const subscribe = (tell: () => void) => { listeners.add(tell); return () => { listeners.delete(tell); }; };
export const usePanel = () => useSyncExternalStore(subscribe, () => panel);
