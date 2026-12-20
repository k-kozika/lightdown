import { msg } from "./messages";
export type SelectedFile = { relativePath: string; file: File };

export function selected(files: ArrayLike<File>): SelectedFile[] {
  return Array.from(files, (file) => ({
    file,
    relativePath: file.webkitRelativePath || file.name,
  }));
}

async function walk(entry: FileSystemEntry, parent: string, files: SelectedFile[]) {
  const relativePath = parent + entry.name;
  if (entry.isFile) {
    const file = await new Promise<File>((resolve, reject) =>
      (entry as FileSystemFileEntry).file(resolve, reject),
    );
    files.push({ relativePath, file });
    return;
  }
  const reader = (entry as FileSystemDirectoryEntry).createReader();
  // Chromium returns batches of at most 100 entries. Only [] means EOF.
  for (;;) {
    const batch = await new Promise<FileSystemEntry[]>((resolve, reject) =>
      reader.readEntries(resolve, reject),
    );
    if (!batch.length) break;
    for (const child of batch) await walk(child, relativePath + "/", files);
  }
}

export async function dropped(data: DataTransfer): Promise<SelectedFile[]> {
  // Copy every handle before awaiting: the drag data store is only readable during drop.
  const items = Array.from(data.items).filter((item) => item.kind === "file");
  if (!items.length || !items[0].webkitGetAsEntry) return selected(data.files);
  const entries = items.map((item) => item.webkitGetAsEntry());
  const files: SelectedFile[] = [];
  for (const entry of entries) {
    if (!entry) throw new Error(msg.unreadable_item);
    await walk(entry, "", files);
  }
  return files;
}
