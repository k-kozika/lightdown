# Lightdown file sharing protocol

Lightdown implements its file sharing protocol in a standalone Rust library that apps on different platforms can reuse. This plan covers the protocol only.

## Scope

- Given a peer's iroh endpoint ID, use a custom protocol to list the display name and hash of each shared file.
- The app manages the `iroh_blobs::api::Store`, imports original files, and saves downloads. To share a file, the app passes its display name and original hash to the library.
- The app can choose a display name for each file. For example, it can share a local file named `IMG_0123.jpg` as `Vacation photo.jpg`.
- A peer lists and serves only the files its app has explicitly registered with the library. Downloading a file does not automatically share it.
- Anyone who knows the publisher's endpoint ID can list and download the registered files. The publisher does not check permissions for individual peers.
- Use the BLAKE3 hash of the original file for listing, fetching, and verification. Apply zstd compression only to the `iroh-blobs` transfer stream.

## Registering and serving files

The [iroh-blobs transfer protocol](https://docs.rs/iroh-blobs/0.105.0/iroh_blobs/#iroh-blobs) lets peers request a file directly by hash. Both listing and downloading a file require an active registration.

For example, suppose device B downloads a file from A. Until B registers the file, device C cannot see it in B's list or fetch it from B by hash. This rule also applies when the app uses the same store for uploads and downloads.

## Public API

The library provides `Shares` to manage the list of published files and `Client` to query peers. Both can use the same app-provided `iroh::Endpoint`.

### Example

The publishing app imports the original file into the store and registers its hash under a display name. The app supplies `source`, a [stream of bytes for `add_stream`](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/src/api/blobs.rs#L279-L289).

```rust
let shares = Shares::new(&store);
let router = shares.attach(Router::builder(endpoint.clone())).spawn();

let blob = store.add_stream(source).await.temp_tag().await?;
let entry = shares.register("Vacation photo.jpg", blob.hash()).await?;
```

The receiving app selects a file from the list and specifies a destination store. This example downloads the first file.

```rust
let client = Client::new(&endpoint);
let files = client.list(peer_id).await?;
if let Some(file) = files.first() {
    let received = client.fetch(peer_id, file.hash, &downloads).await?;
    let mut reader = downloads.reader(received.hash());
    tokio::io::copy(&mut reader, &mut output).await?;
}
```

The app opens the destination `output`. Never use a peer's display name directly as a file path. The app handles platform-specific file selection, chooses where to save files, and starts and stops the store and router.

The library disables the default features of `iroh-blobs`. Apps that need `FsStore` for filesystem storage should enable the `fs-store` feature on their own `iroh-blobs` dependency. If the store contains private data, exposing it through a separate, unrestricted provider lets peers bypass Lightdown's registration checks.

### Operations and return values

Each list entry is an `Entry { name: String, hash: iroh_blobs::Hash }`. The type of `peer_id` is `iroh::EndpointId`.

| Operation | Return type | Behavior |
| --- | --- | --- |
| `shares.attach(builder)` | `RouterBuilder` | Adds the list and transfer handlers to the existing router configuration. |
| `shares.register(name, hash).await` | `Result<Entry>` | Checks that the store contains the complete original file before publishing it. |
| `shares.unregister(&entry)` | `bool` | Removes one entry. Removing the last name for a hash also blocks new requests for that hash. |
| `client.list(peer_id).await` | `Result<Vec<Entry>>` | Returns the peer's current list of shared files, or an empty vector if the peer shares nothing. |
| `client.fetch(peer_id, hash, &downloads).await` | `Result<TempTag>` | Downloads and verifies the original file and keeps it temporarily in the destination store without sharing it. |

**Registration.** Each registration pairs a display name with a hash. Registering the same pair again has no effect. The same content can appear under multiple names. The library keeps the list in memory, so the app must register files again after a restart.

**Unregistering files.** Removing an entry updates the list and affects new download requests. A file remains available while any other name for its hash is registered. Transfers accepted before removal can finish. Unregistering a file leaves the original in the store.

**Data retention.** The library uses [temporary tags](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/src/util/temp_tag.rs#L12-L25) to protect registered files and data in transit. The receiving app must keep the returned tag alive until it finishes saving the file. To keep the file in the store, the app should add a persistent tag.

**Errors.** Callers can distinguish missing or incomplete source data, connection failures, invalid list responses, transfer or verification failures, and store errors. A download can fail if the peer unregisters the file after the client retrieves the list.

## Wire protocol

To [connect by ID alone](https://github.com/n0-computer/iroh/blob/v1.7.0/iroh/src/endpoint.rs#L1104-L1134), the app must configure its `Endpoint` to resolve the peer's address. Register both protocols on the same [Router](https://github.com/n0-computer/iroh/blob/v1.7.0/iroh/src/protocol.rs#L1097-L1103).

| ALPN | Request | Response |
| --- | --- | --- |
| `lightdown/list/1` | One `List` request per bidirectional stream | A snapshot of the registered files. Each entry contains a UTF-8 display name and the original file's 32-byte hash. |
| `lightdown/blobs-zstd/1` | An `iroh-blobs` `Get` request for a single blob | A zstd-compressed stream. The receiver verifies the data against the original hash as it decompresses the stream. |

A list request consists of a single byte, `0x00`. The response is a `Vec<Entry>` encoded with `postcard`. Each side ends its message by closing the send side of the stream. Display names must occupy 1 to 255 bytes in UTF-8. The list can contain up to 4,096 entries. Reject registrations and responses that exceed these limits, as well as incomplete responses.

The publisher processes up to 16 concurrent streams per connection. List exchanges and reads of incoming `Get` requests have a 30-second timeout. Apps that need a deadline for the entire transfer can set a timeout on `Client::fetch`.

### Checking which files to serve

The publisher reads each request once with [`Request::read_async`](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/src/protocol.rs#L449-L485). It passes only [single-blob range requests](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/src/protocol/range_spec.rs#L107-L131) for registered hashes to [`provider::handle_get`](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/src/provider.rs#L506-L522). It rejects `GetMany`, requests that include child blobs, `Push`, and `Observe`. The registration check still applies when the store retains a file after its last registration is removed.

### zstd compression and compatibility

Following the [iroh-blobs 0.105.0 compression example](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/examples/compression.rs#L153-L220), compress the response stream that carries the file. Use a [ZstdEncoder](https://docs.rs/async-compression/latest/async_compression/tokio/write/struct.ZstdEncoder.html) in the publisher's `provider::StreamPair` and a [ZstdDecoder](https://docs.rs/async-compression/latest/async_compression/tokio/bufread/struct.ZstdDecoder.html) in the receiver's `get::StreamPair`. Send the small download requests uncompressed.

Compressed transfers use a [dedicated protocol identifier (ALPN)](https://www.iroh.computer/blog/iroh-blobs-0-95-new-features#abstract-request-and-response-streams). Both peers must support the same compression method. The receiver limits the zstd window to 8 MiB. Files can be larger than this window.

Explicitly finish the zstd frame at the end of the response. The [standard send adapter's `sync()` method](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/src/util/stream.rs#L299-L310) only calls `flush()`, so the publisher must also close the compression stream.

## Implementation steps

1. **Transfer a file using zstd compression and its original hash.** Use `src/lib.rs` as the library root for the existing [Cargo.toml](../../Cargo.toml). Transfer one file between two local endpoints with in-memory stores using the dedicated ALPN. Check that compression reduces the number of bytes sent for compressible data and that the received bytes match the original.
2. **Enforce registration when serving files.** Implement registration and removal in `Shares`. Verify that the publisher sends no data for incomplete blobs, blobs that were never registered, or blobs whose last registration was removed. Check that requests for multiple blobs also receive no data.
3. **Implement file listing.** Connect the `Entry` codec, the list handler, and `Client::list`. Test empty lists, names with multibyte UTF-8 characters, duplicate registrations, inputs that exceed the limits, and truncated responses.
4. **Test the public API end to end.** Finish `Client::fetch` and router integration. Use three local endpoints to verify that downloads stay private. Map endpoint IDs to local addresses in the tests so they can run without an external lookup service.

## Acceptance criteria

Run `cargo test --locked` to check the [list and registration unit tests](../../src/catalog.rs), [local protocol tests](../../tests/protocol.rs), and [public API example](../../src/lib.rs). The protocol tests use loopback UDP sockets and in-memory stores.

- A client can use the publisher's endpoint ID to retrieve the chosen display name and original hash of each shared file.
- The listed hash, downloaded file's hash, and original hash all match across different zstd compression levels.
- Empty files transfer successfully. Interrupted transfers and corrupt data produce errors.
- A downloaded file stays off the receiver's list and cannot be fetched directly from the receiver by hash until the receiver registers it.
- If a file has two registered names, removing one leaves the file available under the other. Removing both takes the file off the list and blocks new transfers even if the app keeps the original in the store.

The [`iroh-blobs` `fetch` method](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/src/api/remote.rs#L519-L536) skips the request when the destination store already has the complete file. Lightdown's `Client::fetch` uses [`execute_get`](https://github.com/n0-computer/iroh-blobs/blob/v0.105.0/src/api/remote.rs#L635-L665) to send a request to the specified peer every time. Verify that no new transfers start after the last registration is removed, even for empty files and files already in the destination store.

## Out of scope

- Implementing the apps for individual platforms.
