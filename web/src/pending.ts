import type { QueryClient, QueryKey } from "@tanstack/react-query";

// New things appear before the server has given them an id. Until then they carry a made-up
// one: a negative number for items, and a "new-" prefix for everything else.

let made = 0;
export const pendingNumber = () => -++made;
export const pendingId = () => `new-${++made}`;
export const isPending = (id: string | number) => (typeof id === "number" ? id < 0 : id.startsWith("new-"));

const aliases = new Map<string | number, string | number>();

/** Notes that a real id replaces a made-up one. */
export const settle = (real: string | number, madeUp: string | number) => aliases.set(real, madeUp);

/** A React key that stays the same when the real id arrives, so nothing blinks. */
export const stableKey = (id: string | number) => aliases.get(id) ?? id;

/** Changes loaded data at once. Returns a function that puts it back. */
export async function changeNow<T>(client: QueryClient, queryKey: QueryKey, change: (data: T) => T) {
  // A reply already on its way would overwrite the change with older data.
  await client.cancelQueries({ queryKey });
  const saved = client.getQueryData<T>(queryKey);
  client.setQueryData<T>(queryKey, (data) => data && change(data));
  return () => {
    client.setQueryData(queryKey, saved);
  };
}
