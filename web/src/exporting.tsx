import { useMutation } from "@tanstack/react-query";
import { ArrowDownUpIcon, DownloadIcon } from "lucide-react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { Button } from "./components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "./components/ui/dropdown-menu";

function follow(href: string, name: string) {
  const link = document.createElement("a");
  link.href = href;
  link.download = name;
  link.click();
}

/** Saves a file that is made right here. */
export function saveText(text: string, name: string, type = "text/csv") {
  const url = URL.createObjectURL(new Blob([text], { type: `${type};charset=utf-8` }));
  follow(url, name);
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

/** Downloads from the server. The browser saves it as it comes, however large it is. */
export function download(address: string) {
  follow(`/api${address}`, "");
  toast.success("Your download is on its way");
}

/** As `download`, for addresses that take a question. */
export async function downloadFor(address: string, body: unknown) {
  const response = await fetch(`/api${address}`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  if (!response.ok) throw new Error(((await response.json().catch(() => null)) as { error?: string } | null)?.error ?? "The export did not work. Try again.");
  const name = /filename\*=UTF-8''([^;]+)/.exec(response.headers.get("Content-Disposition") ?? "")?.[1];
  const url = URL.createObjectURL(await response.blob());
  follow(url, name ? decodeURIComponent(name) : "export.csv");
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

export function ExportButton({ onExport, children = "Export", ...props }: { onExport: () => Promise<void> | void; children?: ReactNode; size?: "sm"; variant?: "ghost" }) {
  const save = useMutation({ mutationFn: async () => onExport(), onError: (error) => toast.error(error.message) });
  return <Button variant="outline" {...props} pending={save.isPending} onClick={() => save.mutate()}><DownloadIcon /> {children}</Button>;
}

/** The button that import and export of a list hide behind. */
export function TransferMenu({ children }: { children: ReactNode }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild><Button variant="outline" size="icon" aria-label="Import or export" title="Import or export"><ArrowDownUpIcon /></Button></DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-56">{children}</DropdownMenuContent>
    </DropdownMenu>
  );
}
