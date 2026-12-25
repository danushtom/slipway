import { FileIcon, PaperclipIcon, XIcon } from "lucide-react";
import { useRef, useState } from "react";
import type { ClipboardEvent, DragEvent } from "react";
import { toast } from "sonner";
import { attachmentUrl } from "./api";
import type { Attachment, ProjectPath } from "./api";
import { Button } from "./components/ui/button";
import { cn } from "./lib/utils";
import { isPending, stableKey } from "./pending";
import { formatSize } from "./sizes";

export const MAX_BYTES = 25 * 1024 * 1024;

/** Leaves out files that are too large, and says so. */
export function withinLimit(files: File[]) {
  return files.filter((file) => {
    if (file.size <= MAX_BYTES) return true;
    toast.error(`${file.name} is ${formatSize(file.size)}. A file can be up to ${formatSize(MAX_BYTES)}.`);
    return false;
  });
}

/** Files that wait to be sent together with something being written. `target` goes on the
 *  form around it, so files can be dropped on it or pasted into it. */
export function useWaitingFiles() {
  const [files, setFiles] = useState<File[]>([]);
  const [dropping, setDropping] = useState(false);
  const add = (more: File[]) => setFiles((all) => [...all, ...withinLimit(more)].slice(0, 20));
  const hasFiles = (event: DragEvent) => event.dataTransfer.types.includes("Files");
  const target = {
    onPaste: (event: ClipboardEvent) => {
      if (event.clipboardData.files.length === 0) return;
      event.preventDefault();
      add([...event.clipboardData.files]);
    },
    onDragOver: (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      setDropping(true);
    },
    onDragLeave: () => setDropping(false),
    onDrop: (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      setDropping(false);
      add([...event.dataTransfer.files]);
    },
  };
  return { files, setFiles, add, dropping, target };
}

export function AttachButton({ onFiles }: { onFiles: (files: File[]) => void }) {
  const picker = useRef<HTMLInputElement>(null);
  return (
    <>
      <Button variant="ghost" size="sm" onClick={() => picker.current?.click()}><PaperclipIcon /> Attach files</Button>
      <input
        ref={picker} type="file" multiple className="hidden" aria-label="Files to attach"
        onChange={(e) => {
          const chosen = [...(e.target.files ?? [])];
          e.target.value = "";
          onFiles(chosen);
        }}
      />
    </>
  );
}

export function WaitingFiles({ files, onRemove }: { files: File[]; onRemove: (file: File) => void }) {
  return (
    <ul aria-label="Files to send" className="flex flex-wrap gap-2 empty:hidden">
      {files.map((file, i) => (
        <li key={`${file.name}-${file.size}-${file.lastModified}-${i}`} className="flex max-w-full animate-in items-center gap-2 rounded-lg border bg-card p-1 pr-0.5 text-xs duration-150 zoom-in-95 fade-in-0">
          <Preview file={file} />
          <span className="min-w-0 truncate" title={file.name}>{file.name}</span>
          <span className="shrink-0 text-muted-foreground">{formatSize(file.size)}</span>
          <Button variant="ghost" size="icon-xs" aria-label={`Leave out ${file.name}`} onClick={() => onRemove(file)}><XIcon /></Button>
        </li>
      ))}
    </ul>
  );
}

function Preview({ file }: { file: File }) {
  if (!file.type.startsWith("image/")) return <Thumbnail url={null} className="size-7" />;
  return (
    <img
      alt="" className="size-7 shrink-0 rounded-md border object-cover"
      ref={(image) => {
        if (!image) return;
        const url = URL.createObjectURL(file);
        image.src = url;
        return () => URL.revokeObjectURL(url);
      }}
    />
  );
}

export function Thumbnail({ url, className }: { url: string | null; className?: string }) {
  return url
    ? <img src={url} alt="" loading="lazy" className={cn("size-10 shrink-0 rounded-md border object-cover", className)} />
    : <span className={cn("grid size-10 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground", className)}><FileIcon className="size-4" aria-hidden="true" /></span>;
}

/** What a link to a file needs: pictures open in a new tab, everything else is downloaded. */
export const fileLink = (path: ProjectPath, file: Attachment) => ({
  href: attachmentUrl(path, file.id),
  title: file.name,
  ...(file.is_image ? { target: "_blank", rel: "noreferrer" } : { download: file.name }),
});

/** Files as they appear under a comment. */
export function SentFiles({ files, path }: { files: Attachment[]; path: ProjectPath }) {
  if (files.length === 0) return null;
  return (
    <ul className="mt-1.5 flex flex-wrap gap-2">
      {files.map((file) => {
        const row = "flex max-w-full items-center gap-2 rounded-lg border bg-card p-1 pr-2.5 text-xs";
        const size = <span className="shrink-0 text-muted-foreground">{formatSize(file.size)}</span>;
        if (isPending(file.id)) {
          return <li key={stableKey(file.id)} className={row}><Thumbnail url={null} className="size-7" /><span className="min-w-0 truncate">{file.name}</span>{size}</li>;
        }
        return (
          <li key={stableKey(file.id)} className="max-w-full">
            {file.is_image ? (
              <a {...fileLink(path, file)} className="block overflow-hidden rounded-lg border transition hover:brightness-95 focus-visible:ring-3 focus-visible:ring-ring/50">
                <img src={attachmentUrl(path, file.id)} alt={file.name} loading="lazy" className="max-h-44 min-h-10 max-w-full object-contain" />
              </a>
            ) : (
              <a {...fileLink(path, file)} className={cn(row, "transition-colors hover:bg-muted")}>
                <Thumbnail url={null} className="size-7" /><span className="min-w-0 truncate">{file.name}</span>{size}
              </a>
            )}
          </li>
        );
      })}
    </ul>
  );
}
