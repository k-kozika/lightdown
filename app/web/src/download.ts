import { msg } from "./messages";
import type { ZipWriter } from "@zip.js/zip.js";

type Output = WritableStream<Uint8Array>;
type Picker = (options: {
  suggestedName: string;
}) => Promise<{ createWritable(): Promise<Output> }>;

// A browser-only sink. The producer chooses the archive mode and validated paths.
export class BrowserDownload {
  private name = "";
  private output?: Output;
  private zip?: ZipWriter<unknown>;
  private blob?: Promise<Blob>;
  private controller = new AbortController();

  async begin(kind: "file" | "collection", name: string) {
    this.name = name;
    const picker = (window as Window & { showSaveFilePicker?: Picker }).showSaveFilePicker;
    if (picker) {
      const file = await picker.call(window, { suggestedName: name });
      this.controller.signal.throwIfAborted();
      this.output = await file.createWritable();
      if (this.controller.signal.aborted) {
        await this.output.abort();
        this.controller.signal.throwIfAborted();
      }
    } else {
      const stream = new TransformStream<Uint8Array, Uint8Array>();
      this.output = stream.writable;
      this.blob = new Response(stream.readable).blob();
      // abort() may reject the stream before finish() starts awaiting it.
      void this.blob.catch(() => {});
    }
    if (kind === "collection") {
      const { ZipWriter } = await import("@zip.js/zip.js");
      this.controller.signal.throwIfAborted();
      this.zip = new ZipWriter(this.output, {
        level: 0,
        useWebWorkers: false,
        preventClose: true,
        bufferedWrite: false,
      });
    }
  }

  async add(path: string, data: ReadableStream<Uint8Array>) {
    const { signal } = this.controller;
    if (!this.output) throw new Error(msg.missing_destination);
    if (this.zip) await this.zip.add(path, data, { signal });
    else await data.pipeTo(this.output, { preventClose: true, signal });
  }

  async finish() {
    await this.zip?.close();
    this.controller.signal.throwIfAborted();
    await this.output?.close();
    if (this.blob) {
      const blob = await this.blob;
      this.controller.signal.throwIfAborted();
      const link = document.createElement("a");
      link.href = URL.createObjectURL(blob);
      link.download = this.name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 60000);
    }
  }

  async abort() {
    this.controller.abort();
    await this.output?.abort().catch(() => {});
  }
}
