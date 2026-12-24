import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FileIcon, PaperclipIcon } from "lucide-react";
import { useEffect, useEffectEvent, useRef, useState } from "react";
import { toast } from "sonner";
import { api, attachmentUrl, uploadFile } from "./api";
import type { Attachment, ItemDetail, ProjectPath } from "./api";
import { Button } from "./components/ui/button";
import { Progress } from "./components/ui/progress";
import { formatMoment } from "./dates";
import { useGlide, useLeaveWarning } from "./hooks";
import { LineSkeletons } from "./loading";
import { cn } from "./lib/utils";
import { changeNow, pendingId, settle, stableKey } from "./pending";
import { formatSize } from "./sizes";
import { ConfirmButton, ErrorText, itemName } from "./ui";

const MAX_BYTES = 25 * 1024 * 1024;

interface Upload {
  id: string;
  file: File;
  /** From 0 to 1. */
  progress: number;
}

export function Attachments({ item, path, canEdit }: { item: ItemDetail; path: ProjectPath; canEdit: boolean }) {
  const client = useQueryClient();
  const picker = useRef<HTMLInputElement>(null);
  const list = useGlide<HTMLUListElement>();
  const [uploads, setUploads] = useState<Upload[]>([]);
  const [dropping, setDropping] = useState(false);
  const queryKey = ["attachments", path, item.number];
  const files = useQuery({ queryKey, queryFn: () => api.attachments(path, item.number) });
  useLeaveWarning(uploads.length > 0);

  const remove = useMutation({
    mutationFn: (id: string) => api.deleteAttachment(path, id),
    onMutate: (id) => changeNow<Attachment[]>(client, queryKey, (all) => all.filter((f) => f.id !== id)),
    onError: (error, _id, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => client.invalidateQueries({ queryKey }),
  });

  async function send(chosen: File[]) {
    const small = chosen.filter((file) => {
      if (file.size <= MAX_BYTES) return true;
      toast.error(`${file.name} is ${formatSize(file.size)}. A file can be up to ${formatSize(MAX_BYTES)}.`);
      return false;
    });
    const batch = small.map((file) => ({ id: pendingId(), file, progress: 0 }));
    setUploads((all) => [...all, ...batch]);
    // One after another, so that a slow connection finishes some files early.
    for (const { id, file } of batch) {
      try {
        const saved = await uploadFile(path, item.number, file, (progress) =>
          setUploads((all) => all.map((u) => (u.id === id ? { ...u, progress } : u))),
        );
        settle(saved.id, id);
        client.setQueryData<Attachment[]>(queryKey, (all) => all && [...all.filter((f) => f.id !== saved.id), saved]);
      } catch (error) {
        toast.error(`${file.name}: ${error instanceof Error ? error.message : "The upload failed."}`);
      }
      setUploads((all) => all.filter((u) => u.id !== id));
    }
    for (const name of ["items", "activity", "org"]) client.invalidateQueries({ queryKey: name === "org" ? [name] : [name, path] });
  }

  // Files can be dropped anywhere while an item is open. Without this, a drop that misses
  // would make the browser leave the page to show the file.
  const onFiles = useEffectEvent((event: DragEvent) => {
    if (!event.dataTransfer?.types.includes("Files")) return;
    event.preventDefault();
    if (event.type === "dragover") return setDropping(canEdit);
    setDropping(false);
    if (event.type === "drop" && canEdit) send([...event.dataTransfer.files]);
  });
  const onPaste = useEffectEvent((event: ClipboardEvent) => {
    const pasted = [...(event.clipboardData?.files ?? [])];
    if (!canEdit || pasted.length === 0) return;
    event.preventDefault();
    send(pasted);
  });
  useEffect(() => {
    const drag = (event: DragEvent) => onFiles(event);
    const paste = (event: ClipboardEvent) => onPaste(event);
    for (const name of ["dragover", "dragleave", "drop"] as const) window.addEventListener(name, drag);
    window.addEventListener("paste", paste);
    return () => {
      for (const name of ["dragover", "dragleave", "drop"] as const) window.removeEventListener(name, drag);
      window.removeEventListener("paste", paste);
    };
  }, []);

  if (!canEdit && files.data?.length === 0) return null;
  return (
    <section className={cn("rounded-lg transition-[box-shadow,background-color] duration-150", dropping && "bg-primary/5 ring-2 ring-primary ring-offset-4")}>
      <div className="mb-2 flex items-center justify-between gap-2">
        <h3 className="font-medium">Files</h3>
        {canEdit && (
          <Button variant="outline" size="sm" onClick={() => picker.current?.click()}><PaperclipIcon /> Attach</Button>
        )}
        <input
          ref={picker} type="file" multiple className="hidden" aria-label="Files to attach"
          onChange={(e) => {
            const chosen = [...(e.target.files ?? [])];
            e.target.value = "";
            send(chosen);
          }}
        />
      </div>
      {files.isPending && <LineSkeletons count={1} />}
      {files.isError && !files.data && <ErrorText>{files.error.message}</ErrorText>}
      {files.data && <ul ref={list} className="divide-y overflow-hidden rounded-lg border empty:hidden">
        {files.data.map((file) => {
          const url = attachmentUrl(path, file.id);
          return (
            <li key={stableKey(file.id)} className="flex items-center gap-3 bg-card px-3 py-2">
              <Thumbnail url={file.is_image ? url : null} />
              <span className="grid min-w-0 flex-1">
                <a href={url} className="truncate hover:underline" title={file.name} {...(file.is_image ? { target: "_blank", rel: "noreferrer" } : { download: file.name })}>{file.name}</a>
                <span className="truncate text-xs text-muted-foreground" title={formatMoment(file.created_at)}>{formatSize(file.size)}, {file.uploaded_by}</span>
              </span>
              {canEdit && (
                <ConfirmButton
                  label="Remove" title={`Remove ${file.name}?`} action="Remove file" description="It is deleted for everyone. This can't be undone."
                  onConfirm={() => remove.mutate(file.id)}
                />
              )}
            </li>
          );
        })}
        {uploads.map(({ id, file, progress }) => (
          <li key={id} className="flex items-center gap-3 bg-card px-3 py-2">
            <Thumbnail url={null} />
            <span className="grid min-w-0 flex-1 gap-1.5">
              <span className="truncate">{file.name}</span>
              <Progress value={progress * 100} aria-label={`Uploading ${file.name}`} />
            </span>
          </li>
        ))}
      </ul>}
      {canEdit && files.data?.length === 0 && uploads.length === 0 && (
        <p className="rounded-lg border border-dashed p-3 text-center text-muted-foreground">
          {dropping ? `Drop to attach to ${itemName(path, item.number)}` : "Drop files here or paste a screenshot"}
        </p>
      )}
    </section>
  );
}

function Thumbnail({ url }: { url: string | null }) {
  return url
    ? <img src={url} alt="" loading="lazy" className="size-10 shrink-0 rounded-md border object-cover" />
    : <span className="grid size-10 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground"><FileIcon className="size-4" aria-hidden="true" /></span>;
}
