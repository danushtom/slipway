import { useQueryClient } from "@tanstack/react-query";
import type { QueryKey } from "@tanstack/react-query";
import { useEffect } from "react";
import type { ProjectPath } from "./api";
import { splitPath } from "./api";

/** Says that something changed, never what. It is then fetched the normal way. */
export interface Note {
  topic: "item" | "code" | "run" | "page" | "test" | "package" | "comment" | "sprint" | "query" | "dashboard" | "project" | "org" | "notification" | "resync";
  org?: string | null;
  project?: ProjectPath | null;
  number?: number | null;
}

/** Which cached data a note makes out of date. */
export function affected({ topic, org, project, number }: Note): QueryKey[] {
  if (topic === "resync") return [[]];
  if (topic === "notification") return [["notifications"]];
  if (topic === "org") return [["org", org], ["orgs"], ["projects", org], ["invitations", org], ["project"], ["ai", org]];
  if (!project) return [];
  const slug = splitPath(project).org;
  switch (topic) {
    case "item":
      return [
        ...["items", "item-search", "sprint-progress", "burndown", "search", "breakdown", "capacity", "velocity", "flow"].map((name) => [name, project]),
        ["overview", slug],
        // Without a number, many items changed at once.
        ...["item", "activity", "attachments", "comments"].map((name) => (number ? [name, project, number] : [name, project])),
      ];
    case "code":
      return [["overview", slug], ...["repos", "code", "pulls", "pull", "item-code"].map((name) => [name, project])];
    case "run":
      return [["overview", slug], ...["runs", "run", "pull", "environments", "secrets"].map((name) => [name, project])];
    case "page":
      return [["pages", project], ["page", project]];
    case "test":
      return [["tests", project]];
    case "package":
      return [["packages", project]];
    case "comment":
      return [["comments", project, number], ["attachments", project, number]];
    case "sprint":
      return ["sprints", "sprint-progress", "burndown", "items", "capacity", "velocity", "search"].map((name): QueryKey => [name, project]).concat([["overview", slug]]);
    case "query":
      return [["queries", project]];
    case "dashboard":
      return [["dashboards", project]];
    case "project":
      return [["project", project], ["projects", slug], ["org", slug], ["overview", slug]];
    default:
      // A newer server can send notes that a page loaded before the update knows nothing of.
      return [];
  }
}

const NAME = "slipway-live";
const RETRY_MS = 15_000;

/** Listens for notes until the returned function is called. Browsers allow only about six
 *  connections to one server, so a single tab holds this one and passes notes to the rest.
 *  When that tab closes, another takes over. */
function listen(onNote: (note: Note) => void) {
  const others = new BroadcastChannel(NAME);
  const stop = new AbortController();
  const started = Date.now();
  others.onmessage = (event: MessageEvent<Note>) => onNote(event.data);

  function share(note: Note) {
    if (stop.signal.aborted) return;
    others.postMessage(note);
    onNote(note);
  }

  function hold() {
    return new Promise<void>((release) => {
      let source: EventSource;
      let retry: ReturnType<typeof setTimeout>;
      // Anything may have been missed while there was no connection. Only the very first
      // one, made as the page loads, has nothing to catch up on.
      let missed = Date.now() - started > 2000;
      const connect = () => {
        source = new EventSource("/api/events");
        source.onopen = () => {
          if (missed) share({ topic: "resync" });
          missed = true;
        };
        source.onmessage = (event: MessageEvent<string>) => share(JSON.parse(event.data));
        source.onerror = () => {
          // The browser reconnects by itself, except when the server turns it away.
          if (source.readyState === EventSource.CLOSED) retry = setTimeout(connect, RETRY_MS);
        };
      };
      connect();
      stop.signal.addEventListener("abort", () => {
        source.close();
        clearTimeout(retry);
        release();
      });
    });
  }

  // Locks exist only on HTTPS and localhost. Elsewhere each tab connects for itself.
  if (navigator.locks) navigator.locks.request(NAME, { signal: stop.signal }, hold).catch(() => {});
  else hold();
  return () => {
    stop.abort();
    others.close();
  };
}

/** Keeps everything on screen up to date with what other people do. */
export function useLive(active: boolean) {
  const client = useQueryClient();
  useEffect(() => {
    if (!active) return;
    const waiting = new Map<string, QueryKey>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const later = (ms: number) => { timer ??= setTimeout(flush, ms); };
    function flush() {
      timer = undefined;
      // A reply fetched now could be older than a change that is still being saved.
      if (client.isMutating() > 0) return later(300);
      const keys = [...waiting.values()];
      waiting.clear();
      for (const queryKey of keys) client.invalidateQueries({ queryKey });
    }
    const stop = listen((note) => {
      for (const key of affected(note)) waiting.set(JSON.stringify(key), key);
      // Many changes at once, such as a bulk edit, become one refresh.
      later(250);
    });
    return () => {
      stop();
      clearTimeout(timer);
    };
  }, [active, client]);
}
