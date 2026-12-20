# Lightdown CLI

Lightdown shares a directory over iroh while the `share` command is running.

## Quick start

From the workspace root, install the CLI with `cargo install --locked --path app/cli`.
To run it without installing, use `cargo run --locked -p lightdown-cli --` in place of `lightdown`.

On the publishing machine, choose a directory containing only files you intend
to share.

```sh
lightdown share ./dir
```

The command prints the publisher's endpoint ID to stdout after indexing the
directory. **Anyone with the ID can list and download the shared files.** Leave
the command running and give the ID to the recipient. Run `lightdown id` in
another terminal to print the saved ID again.

On the receiving machine, copy the hash from the first column of `list`.

```sh
lightdown list <peer-id>
lightdown get <peer-id> <hash> -o ./download.pdf
```

`get` verifies the contents before saving to the path you choose. It never
overwrites an existing file or uses a remote file name as a local path.
The CLI uses iroh's default n0 address lookup and relays. It can take a few
seconds for a new publisher to become reachable.

## What gets shared

- `share` watches the directory recursively. It updates the list when files
  are added, changed, renamed, or removed. Press Ctrl+C to stop sharing.
- Names are relative to the shared directory. Hidden entries, symbolic links,
  special files, `secret.key`, `.share.lock`, Lightdown's identity directory and copies of the active
  secret key are skipped.
- The [protocol](../../docs/plans/PROTOCOL_PLAN.md) supports up to 4,096 files with
  UTF-8 names of at most 255 bytes each, including the relative path.
- The application uses temporary disk space for file snapshots and verified
  downloads. It rebuilds the list each time you start sharing.

## Identity

`share` creates a 32-byte `secret.key` in the local application data directory
selected by `directories`. On Linux this is
`${XDG_DATA_HOME:-$HOME/.local/share}/lightdown/secret.key`. Keep this file
private. Losing it changes your ID, and anyone with a copy can use your ID.
On Unix the file is created with mode `0600`.

Only one `share` process can use the saved ID at a time. `id` reads the saved
key offline and fails if it is missing. `list` and `get` use fresh temporary
identities even while `share` is running.

## Development

The root `lightdown` crate contains the protocol. The [application library](../shared/src/lib.rs)
manages identities, endpoints, files and directory monitoring. The [CLI](src/main.rs)
handles arguments, output and Ctrl+C.

Run `cargo test --locked` from the workspace root. Network tests use loopback
UDP sockets and in-memory address lookup.
