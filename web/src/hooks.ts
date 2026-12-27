import { useAutoAnimate } from "@formkit/auto-animate/react";
import { useEffect, useState } from "react";
import { toDay } from "./dates";

/** Makes the children of an element glide when they are added, removed or reordered. It
 *  does nothing for people who ask for less motion. Leave the element out until its data is
 *  there, or everything glides into place as the page loads. */
export function useGlide<T extends HTMLElement>() {
  return useAutoAnimate<T>({ duration: 180, easing: "ease-out" })[0];
}

/** Warns before the tab closes while something is still being saved. */
export function useLeaveWarning(active: boolean) {
  useEffect(() => {
    if (!active) return;
    const warn = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [active]);
}

export function useTitle(...parts: string[]) {
  const title = [...parts, "Slipway"].join(" · ");
  useEffect(() => {
    document.title = title;
  }, [title]);
}

export function useDebounced<T>(value: T, delay = 250) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return settled;
}

/** Today as YYYY-MM-DD. Moves on at midnight in a tab that stays open. */
export function useToday() {
  const [today, setToday] = useState(() => toDay(new Date()));
  useEffect(() => {
    const timer = setInterval(() => setToday(toDay(new Date())), 60_000);
    return () => clearInterval(timer);
  }, []);
  return today;
}

/** Shows a list that is already loaded a stretch at a time, for use with LoadMore. */
export function useReveal<T>(list: T[], step = 30) {
  const [count, setCount] = useState(step);
  return {
    shown: list.slice(0, count),
    query: {
      hasNextPage: count < list.length,
      isFetching: false,
      isFetchingNextPage: false,
      isFetchNextPageError: false,
      fetchNextPage: () => setCount(count + step),
    },
  };
}

/** For the first field of a form that someone just asked for. Give it as `ref`. */
export const focusFirst = (field: HTMLElement | null) => field?.focus();
