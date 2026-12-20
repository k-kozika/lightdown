# Lightdown Web

The React interface uses Material UI and MUI Icons. The [message adapter](src/messages.ts) reads the [shared GUI catalogue](../shared/messages/en.json). The ZIP writer loads on the first batch download.

Run these commands from `app/web` with Rust, Clang, Vite+ and Bun installed.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
vp install
vp run dev
```

The package scripts build Rust first. Run `vp run wasm` to regenerate the JS bindings and declarations after changing Rust. Match the wasm-bindgen CLI version to the crate in the workspace lockfile. Generated bindings in `wasm/pkg/` are ignored.

```sh
vp check
vp test --run
vp run build
vp run preview
```

Serve the resulting `dist/` at the site root over HTTPS or use localhost. Serve Wasm as `application/wasm`. The origin must allow local storage and Web Locks. The browser keeps the identity key in `localStorage` under `lightdown.identity.v1`. Only one tab may own it at a time. Clearing site data loses the ID. Scripts on this origin can read the key, so use a dedicated origin with trusted scripts.

## File handling

- Choose files, choose a folder, or drop files and folders. Keep the tab open. Reloading clears the shared list and retains the ID.
- Rust streams each browser `File` once to build a Bao outboard. The read-only store holds that index and the selected handle. It reads requested slices on demand, without staging a copy in OPFS. A failed read or a block that no longer matches removes the affected source. Stop sharing and reselect to refresh the list.
- Rust manages the peer, selection and transfer verification. [files.ts](src/files.ts) normalizes browser input. [download.ts](src/download.ts) accepts verified streams and creates ZIPs with zip.js in store mode, retaining folder paths.
- Where the save picker is available, output is streamed into the chosen destination. Other browsers assemble a Blob before downloading. Large downloads can require substantial browser storage or memory in that mode.
