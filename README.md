# Lightdown

Share files between devices over iroh. **Anyone with your ID can list and download the files you publish.** Keep the sending app open until transfers finish. Stopping sharing prevents new requests. A transfer already accepted may finish.

| Client | Start here | Shared files |
| --- | --- | --- |
| Windows, macOS and Linux | `cargo run --locked -p lightdown-gui` | The contents of `Documents/Lightdown/upload` |
| Android | [Build the APK](app/gui/android/README.md) | Snapshots of selected files or one folder |
| Web | [Start Vite](app/web/README.md) | Selected files, a folder or dropped items |
| CLI | [CLI guide](app/cli/README.md) | The directory passed to `lightdown share` |

## Desktop

On startup the Slint app locates your system Documents directory with `directories`. If none is configured, choose a parent folder when prompted. Pick the same location on each start to keep the same ID.

```text
Documents/Lightdown/
├── secret.key      GUI identity, keep private
├── upload/         published automatically on every launch
└── download/       received files
```

Use **Stop sharing** to stop publishing and **Resume sharing** to resume. Files added, renamed, edited or removed under `upload/` update the listing while sharing. The CLI keeps its own identity and can share a different directory at the same time.

## Receive files

Paste the sender's ID into **Sender's ID** and choose **List files**. Select individual files or folders, or use **Select all** and clear any items you want to exclude. The receiving app verifies data before completing each file. A cancelled batch can leave previously completed files in place.

Desktop and Android keep relative paths for folder downloads. Web saves one individually selected file directly. Selecting multiple files, a folder or the entire listing creates one ZIP. Empty folders and file sizes are absent from the current protocol. Listings support up to 4096 files and 255 UTF-8 bytes per relative path. Unsafe or conflicting paths are rejected.

## Workspace

- [Protocol](src/lib.rs) owns the wire format, registration and verified transfers.
- [Shared application library](app/shared/src/lib.rs) owns sessions, file selection and native storage.
- [CLI](app/cli/src/main.rs) retains the `lightdown` command.
- [Slint](app/gui/ui/window.slint) provides the desktop and Android interface.
- [Web](app/web) contains the Vite app and its [Rust/Wasm adapter](app/web/wasm/src/lib.rs).

Run `cargo test --locked` for the protocol, shared library and CLI. Use `cargo test --workspace --locked` to include the desktop build. The network tests need loopback UDP. Android and Web have separate target builds described in their guides.

## GUI messages

Edit [the English catalogue](app/shared/messages/en.json) to change a label or notice. Both GUI build scripts read this file and emit Rust bindings into Cargo's output directory. The desktop and Android build also generates the Slint `Messages` global. Vite imports the same JSON through [messages.ts](app/web/src/messages.ts). The CLI keeps its own diagnostics.

| Catalogue key | Slint | Rust | React |
| --- | --- | --- | --- |
| `save_complete` | `Messages.save-complete` | `msg::SAVE_COMPLETE` | `msg.save_complete` |
| `save_count` | `Messages.save-count(n)` | `msg::save_count(n)` | `msg.save_count(n)` |

Use one named placeholder per message. Use `{count}` for a number and `{name}` for a file name. Rust formats file-specific notices before sending them to the view. Keep platform errors as diagnostic details. Branch on error types or codes such as `AbortError` so changing the wording preserves behavior.

Rebuild the native app and run `vp run build` in `app/web` to refresh both the Wasm and React portions.
