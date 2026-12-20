import { msg } from "./messages";
import type { WebSession } from "../wasm/pkg/lightdown_web.js";
import type { SelectedFile } from "./files";

export type Row = {
  id: number;
  label: string;
  depth: number;
  folder: boolean;
  checked: boolean;
  partial: boolean;
};
export type View = {
  id: string;
  shared: string[];
  rows: Row[];
  selected: number;
  progress: [number, number] | null;
  warning: string | null;
};
export type Session = Pick<
  WebSession,
  "browse" | "clearPeer" | "select" | "download" | "stopSharing" | "cancel" | "close"
> & {
  share(files: SelectedFile[]): Promise<void>;
};

export async function connect(change: (state: View) => void): Promise<Session> {
  if (!navigator.locks) throw new Error(msg.secure_origin);
  const { default: init, open } = await import("../wasm/pkg/lightdown_web.js");
  await init();
  // Keep the Web Lock for the entire endpoint lifetime, including key creation.
  return new Promise<Session>((resolve, reject) => {
    void navigator.locks
      .request("lightdown.identity", { ifAvailable: true }, async (lock) => {
        if (!lock) throw new Error(msg.another_tab);
        const session = await open((json: string) => change(JSON.parse(json) as View));
        await new Promise<void>((release) => {
          resolve({
            share: (files) => session.share(files),
            stopSharing: () => session.stopSharing(),
            browse: (id) => session.browse(id),
            clearPeer: () => session.clearPeer(),
            select: (id, checked) => session.select(id, checked),
            download: (target) => session.download(target),
            cancel: () => session.cancel(),
            close: async () => {
              try {
                await session.close();
              } finally {
                release();
              }
            },
          });
        });
      })
      .catch(reject);
  });
}
