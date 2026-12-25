import { useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import type { InfiniteData } from "@tanstack/react-query";
import { BellIcon } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { toast } from "sonner";
import { api, splitPath } from "./api";
import type { Notification, NotificationPage } from "./api";
import { Button } from "./components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "./components/ui/popover";
import { formatAgo, formatMoment } from "./dates";
import { CommentSkeletons, LoadMore } from "./loading";
import { cn } from "./lib/utils";
import { changeNow } from "./pending";
import { Count, ErrorText, Person, itemName } from "./ui";
import { stateName } from "./states";

type Pages = InfiniteData<NotificationPage, string | null>;

function what({ reason, detail }: Notification) {
  switch (reason) {
    case "assigned": return "assigned this to you";
    case "mentioned": return "mentioned you";
    case "commented": return "commented";
    case "review": return "asked you to review";
    case "approved": return "approved your pull request";
    case "waiting": return "is waiting for changes";
    case "merged": return "merged this";
    case "closed": return "closed this";
    case "failed": return "did not pass";
    case "approval": return "wait for your approval";
    case "moved": return `moved this to ${stateName(detail ?? "")}`;
  }
}

export function NotificationBell() {
  const client = useQueryClient();
  const [open, setOpen] = useState(false);
  const queryKey = ["notifications"];
  const query = useInfiniteQuery({
    queryKey,
    queryFn: ({ pageParam }) => api.notifications(pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
  });
  const all = query.data?.pages.flatMap((p) => p.items) ?? [];
  const unread = query.data?.pages[0]?.unread ?? 0;
  const read = useMutation({
    /** Without ids it marks all of them. */
    mutationFn: (ids?: string[]) => api.markRead(ids),
    onMutate: (ids) =>
      changeNow<Pages>(client, queryKey, (data) => ({
        ...data,
        pages: data.pages.map((page) => ({
          ...page,
          unread: page.unread === undefined ? undefined : ids ? Math.max(0, page.unread - ids.length) : 0,
          items: page.items.map((n) => (!ids || ids.includes(n.id) ? { ...n, read: true } : n)),
        })),
      })),
    onError: (error, _ids, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => client.invalidateQueries({ queryKey }),
  });

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="icon" className="relative" aria-label={unread ? `Notifications, ${unread} unread` : "Notifications"}>
          <BellIcon />
          {unread > 0 && <Count value={unread > 99 ? "99+" : unread} className="absolute -top-0.5 -right-0.5 min-w-4 rounded-full bg-primary px-1 text-center text-[0.65rem] leading-4 font-semibold text-primary-foreground" />}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-88 max-w-[calc(100vw-1rem)] gap-0 p-0">
        <div className="flex min-h-11 items-center justify-between border-b px-3">
          <h2 className="font-medium">Notifications</h2>
          {unread > 0 && <Button variant="ghost" size="sm" onClick={() => read.mutate(undefined)}>Mark all as read</Button>}
        </div>
        <div className="max-h-[min(28rem,70dvh)] overflow-y-auto">
          {query.isPending && <div className="p-3"><CommentSkeletons /></div>}
          {query.isError && !query.data && <div className="p-3"><ErrorText>{query.error.message}</ErrorText></div>}
          {query.data && all.length === 0 && <p className="p-6 text-center text-muted-foreground">Nothing yet. You'll hear when someone assigns you work, mentions you, or changes an item you follow.</p>}
          <ul className="divide-y">
            {all.map((n) => {
              const { org, key } = splitPath(n.path);
              return (
                <li key={n.id}>
                  <Link
                    to={`/o/${org}/p/${key}/${n.link ?? `board?item=${n.number}`}`}
                    className={cn("flex gap-2.5 px-3 py-2.5 transition-colors hover:bg-muted/60", !n.read && "bg-primary/5")}
                    onClick={() => { setOpen(false); if (!n.read) read.mutate([n.id]); }}
                  >
                    <Person person={{ name: n.actor_name, photo: n.actor_photo }} />
                    <span className="grid min-w-0 flex-1 gap-0.5 break-words">
                      <span><span className="font-medium">{n.actor_name}</span> {what(n)}</span>
                      <span className="truncate text-muted-foreground">{n.label ?? itemName(n.path, n.number)} {n.title}</span>
                      {n.detail && n.reason !== "moved" && <span className="line-clamp-2 rounded-md bg-muted px-2 py-1">{n.detail}</span>}
                      <time dateTime={n.created_at} title={formatMoment(n.created_at)} className="text-xs text-muted-foreground">{formatAgo(n.created_at)}</time>
                    </span>
                    {!n.read && <span className="mt-1.5 size-2 shrink-0 rounded-full bg-primary"><span className="sr-only">Unread</span></span>}
                  </Link>
                </li>
              );
            })}
          </ul>
          <LoadMore query={query} skeleton={<div className="p-3"><CommentSkeletons /></div>} />
        </div>
      </PopoverContent>
    </Popover>
  );
}
