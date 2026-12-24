import { useEffect, useRef } from "react";
import type { ReactNode } from "react";
import { Button } from "./components/ui/button";
import { Skeleton } from "./components/ui/skeleton";
import { TableCell, TableRow } from "./components/ui/table";
import { cn } from "./lib/utils";

/** Wraps placeholders. They fade in after a moment, so a fast load does not flicker. */
export function Loading({ className, children }: { className?: string; children: ReactNode }) {
  return (
    <div role="status" className={cn("animate-in fade-in-0 fill-mode-backwards delay-150 duration-200", className)}>
      <span className="sr-only">Loading</span>
      {children}
    </div>
  );
}

const range = (count: number) => Array.from({ length: count }, (_, i) => i);

export function CardSkeletons({ count = 3 }: { count?: number }) {
  return (
    <Loading className="space-y-2">
      {range(count).map((i) => (
        <div key={i} className="space-y-2.5 rounded-md border bg-card p-3">
          <Skeleton className="h-3 w-16" />
          <Skeleton className={cn("h-3.5", i % 2 ? "w-3/5" : "w-5/6")} />
          <div className="flex items-center justify-between"><Skeleton className="h-3 w-10" /><Skeleton className="size-7 rounded-full" /></div>
        </div>
      ))}
    </Loading>
  );
}

export function RowSkeletons({ count = 6 }: { count?: number }) {
  return range(count).map((i) => (
    <TableRow key={i} className="hover:bg-transparent">
      <TableCell><Skeleton className="h-3.5 w-14" /></TableCell>
      <TableCell className="w-1/2 min-w-72"><Skeleton className={cn("ml-8 h-3.5", i % 2 ? "w-2/5" : "w-3/5")} /></TableCell>
      <TableCell><Skeleton className="h-5 w-20 rounded-full" /></TableCell>
      <TableCell><Skeleton className="size-7 rounded-full" /></TableCell>
      <TableCell><Skeleton className="ml-auto h-3.5 w-4" /></TableCell>
      <TableCell><Skeleton className="h-7 w-36" /></TableCell>
    </TableRow>
  ));
}

/** Rows of a bordered list, such as projects. `round` adds a photo at the start. */
export function ListSkeletons({ count = 4, round = false }: { count?: number; round?: boolean }) {
  return (
    <Loading className="divide-y rounded-lg border">
      {range(count).map((i) => (
        <div key={i} className="flex items-center gap-4 px-4 py-3">
          <Skeleton className={round ? "size-10 rounded-full" : "h-5 w-14"} />
          <div className="flex-1 space-y-2"><Skeleton className="h-3.5 w-40" /><Skeleton className="h-3 w-3/5" /></div>
        </div>
      ))}
    </Loading>
  );
}

export function CommentSkeletons({ count = 2 }: { count?: number }) {
  return (
    <Loading className="space-y-4">
      {range(count).map((i) => (
        <div key={i} className="flex gap-2.5">
          <Skeleton className="size-7 rounded-full" />
          <div className="flex-1 space-y-2"><Skeleton className="h-3 w-40" /><Skeleton className="h-3 w-4/5" /></div>
        </div>
      ))}
    </Loading>
  );
}

export function LineSkeletons({ count = 3 }: { count?: number }) {
  return <Loading className="space-y-3 py-1">{range(count).map((i) => <Skeleton key={i} className={cn("h-3.5", i % 2 ? "w-3/5" : "w-4/5")} />)}</Loading>;
}

export function PanelSkeleton() {
  return (
    <Loading className="space-y-6">
      <div className="space-y-2"><Skeleton className="h-3.5 w-10" /><Skeleton className="h-8" /></div>
      <div className="space-y-2"><Skeleton className="h-3.5 w-20" /><Skeleton className="h-16" /></div>
      <div className="grid grid-cols-2 gap-4">
        {range(8).map((i) => <div key={i} className="space-y-2"><Skeleton className="h-3.5 w-16" /><Skeleton className="h-8" /></div>)}
      </div>
    </Loading>
  );
}

export function ProjectSkeleton() {
  return (
    <Loading className="space-y-4 p-4">
      <div className="flex gap-2"><Skeleton className="h-8 w-64" /><Skeleton className="h-8 w-28" /><Skeleton className="h-8 w-28" /></div>
      <div className="grid gap-3 sm:grid-cols-4">{range(4).map((i) => <Skeleton key={i} className="h-72" />)}</div>
    </Loading>
  );
}

interface MoreQuery {
  hasNextPage: boolean;
  isFetching: boolean;
  isFetchingNextPage: boolean;
  isFetchNextPageError: boolean;
  fetchNextPage: (options?: { cancelRefetch?: boolean }) => unknown;
}

/** Goes at the end of a list and loads the next page when it scrolls into view. It is also
 *  a real button, for keyboards and for trying again after a failure. */
export function LoadMore({ query, skeleton }: { query: MoreQuery; skeleton: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const { hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = query;
  const waiting = hasNextPage && !isFetching && !isFetchNextPageError;

  useEffect(() => {
    if (!waiting || !ref.current) return;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) fetchNextPage({ cancelRefetch: false });
    });
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, [waiting, fetchNextPage]);

  if (!hasNextPage) return null;
  if (query.isFetchingNextPage) return skeleton;
  return (
    <div ref={ref}>
      <Button variant="ghost" size="sm" className="w-full" onClick={() => fetchNextPage()}>
        {isFetchNextPageError ? "Couldn't load more. Try again" : "Load more"}
      </Button>
    </div>
  );
}
