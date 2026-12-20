// @vitest-environment jsdom
import { afterEach, test, vi, expect } from "vite-plus/test";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import App from "./App";
import { msg } from "./messages";
import type { Session, View } from "./session";

afterEach(cleanup);

test("the header reports a failed connection", async () => {
  const connect = async () => {
    throw new Error(msg.another_tab);
  };
  render(<App connect={connect} />);
  const header = within(screen.getByRole("banner"));
  expect(await header.findByText(msg.start_failed)).toBeTruthy();
  expect((await screen.findByRole("alert")).textContent).toBe(msg.another_tab);
});

test("the view forwards selection and displays progress and errors without a network", async () => {
  const row = {
    id: 1,
    folder: false,
    checked: false,
    partial: false,
    label: "photo.jpg",
    depth: 1,
  };
  const root = { ...row, id: 0, folder: true, label: "All", depth: 0 };
  const state: View = {
    id: "example",
    shared: [],
    rows: [root, row],
    selected: 0,
    progress: null,
    warning: null,
  };
  const select = vi.fn();
  let interrupt!: () => void;
  const pending = new Promise<void>((resolve) => {
    interrupt = resolve;
  });
  const connect = async (update: (v: View) => void): Promise<Session> => {
    update(state);
    return {
      share: vi.fn(),
      stopSharing: vi.fn(),
      cancel: vi.fn(),
      close: vi.fn(),
      browse: vi.fn(),
      clearPeer: vi.fn(),
      select(id, checked) {
        select(id, checked);
        update({ ...state, selected: 1, rows: [root, { ...row, checked }] });
      },
      async download() {
        update({ ...state, progress: [1, 2] });
        await pending;
        throw new Error("Interrupted");
      },
    };
  };
  render(<App connect={connect} />);
  await waitFor(() =>
    expect(
      (screen.getByRole("button", { name: msg.pick_files }) as HTMLButtonElement).disabled,
    ).toBe(false),
  );
  fireEvent.click(screen.getByLabelText("photo.jpg"));
  expect(select).toHaveBeenCalledWith(1, true);
  fireEvent.click(screen.getByRole("button", { name: msg.save_count(1) }));
  expect(await screen.findByText("1 / 2")).toBeTruthy();
  interrupt();
  expect((await screen.findByRole("alert")).textContent).toBe("Interrupted");
});

test("the folder and file controls follow the shared catalogue and stop sharing", async () => {
  const state: View = {
    id: "demo",
    shared: [],
    rows: [],
    selected: 0,
    progress: null,
    warning: null,
  };
  const connect = async (update: (v: View) => void): Promise<Session> => {
    update(state);
    return {
      async share(files) {
        update({ ...state, shared: files.map((f) => f.relativePath) });
      },
      stopSharing() {
        update(state);
      },
      cancel: vi.fn(),
      close: vi.fn(),
      browse: vi.fn(),
      clearPeer: vi.fn(),
      select: vi.fn(),
      download: vi.fn(),
    };
  };
  const { container } = render(<App connect={connect} />);
  const header = within(screen.getByRole("banner"));
  expect(header.getByRole("status").textContent).toBe(msg.starting);
  await waitFor(() => expect(header.queryByRole("status")).toBeNull());
  const folder = container.querySelector("input[webkitdirectory]")!;
  const file = new File(["sample"], "photo.jpg");
  Object.defineProperty(file, "webkitRelativePath", { value: "trip/photo.jpg" });
  fireEvent.change(folder, { target: { files: [file] } });
  expect(await screen.findByText(msg.shared_count(1))).toBeTruthy();
  expect(screen.getByText("trip/photo.jpg")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: msg.stop_sharing }));
  expect(screen.getByRole("button", { name: msg.pick_folder })).toBeTruthy();
  expect(screen.queryByText("trip/photo.jpg")).toBeNull();
});

test("shared count messages interpolate every placeholder", () => {
  expect(msg.shared_count(12)).toContain("12");
  expect(msg.save_count(0)).toContain("0");
  expect(msg.save_count(4096)).not.toContain("{");
});
