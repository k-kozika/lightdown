import { expect, test, vi, afterEach } from "vite-plus/test";
import { ZipReader, Uint8ArrayReader, Uint8ArrayWriter } from "@zip.js/zip.js";
import { BrowserDownload } from "./download";

afterEach(() => {
  vi.unstubAllGlobals();
});
function sink() {
  const chunks: Uint8Array[] = [];
  const close = vi.fn();
  const abort = vi.fn();
  const output = new WritableStream<Uint8Array>({
    write(chunk) {
      chunks.push(chunk);
    },
    close,
    abort,
  });
  vi.stubGlobal("window", {
    showSaveFilePicker: async () => ({ createWritable: async () => output }),
  });
  return {
    target: new BrowserDownload(),
    data: () => Uint8Array.from(chunks.flatMap((x) => Array.from(x))),
    close,
    abort,
  };
}
test("writes each verified stream into the archive under its full path", async () => {
  const { target, data, close } = sink();
  await target.begin("collection", "Lightdown.zip");
  await target.add("旅行/a.txt", new Response("hello").body!);
  await target.add("旅行/空", new Response("").body!);
  await target.finish();
  expect(close).toHaveBeenCalledOnce();
  const reader = new ZipReader(new Uint8ArrayReader(data()), { useWebWorkers: false });
  const entries = await reader.getEntries();
  expect(entries.map((e) => e.filename)).toEqual(["旅行/a.txt", "旅行/空"]);
  const entry = entries[0];
  if (entry.directory) throw new Error("Expected a file");
  expect(new TextDecoder().decode(await entry.getData(new Uint8ArrayWriter()))).toBe("hello");
  await reader.close();
});
test("a single file is saved directly", async () => {
  const { target, data } = sink();
  await target.begin("file", "hello.txt");
  await target.add("a/hello.txt", new Response("hello").body!);
  await target.finish();
  expect(new TextDecoder().decode(data())).toBe("hello");
});
test("an incomplete download never closes as a successful output", async () => {
  const { target, close, abort } = sink();
  await target.begin("file", "photo");
  const failed = new ReadableStream<Uint8Array>({
    start(c) {
      c.error(new Error("interrupted"));
    },
  });
  await expect(target.add("photo", failed)).rejects.toThrow("interrupted");
  await target.abort();
  expect(abort).toHaveBeenCalled();
  expect(close).not.toHaveBeenCalled();
});
