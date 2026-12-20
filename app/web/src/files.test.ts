import { expect, test } from "vite-plus/test";
import { dropped, selected } from "./files";

test("picker and drag-and-drop retain the same 101 paths across directory batches", async () => {
  const files = Array.from({ length: 101 }, (_, i) => {
    const file = new File(["data"], i + ".txt");
    Object.defineProperty(file, "webkitRelativePath", { value: "photos/" + file.name });
    return file;
  });
  const entries = files.map((f) => ({
    name: f.name,
    isFile: true,
    file: (cb: (file: File) => void) => cb(f),
  }));
  const batches = [entries.slice(0, 100), entries.slice(100), []];
  const root = {
    name: "photos",
    isFile: false,
    createReader: () => ({
      readEntries: (cb: (b: typeof entries) => void) => cb(batches.shift()!),
    }),
  };
  const data = {
    items: [{ kind: "file", webkitGetAsEntry: () => root }],
  } as unknown as DataTransfer;
  const result = await dropped(data);
  expect(result).toEqual(selected(files));
  expect(result[100].relativePath).toBe("photos/100.txt");
  expect(batches).toHaveLength(0);
});
