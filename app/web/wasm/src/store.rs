//! A read-only iroh-blobs store. JS File handles never leave the local executor.
use std::{cell::RefCell, collections::HashMap, io, rc::Rc};

use bao_tree::{
    io::{
        EncodeError, Parent,
        fsm::CreateOutboard,
        mixed::{EncodedItem, traverse_selected_rec},
        outboard::{PreOrderMemOutboard, PreOrderOutboard},
        sync::Outboard,
    },
    iter::BaoChunk,
};
use bytes::Bytes;
use futures_util::StreamExt;
use iroh_blobs::{
    Hash,
    api::{
        Store, TempTag,
        proto::{BlobStatus, Command, ExportBaoMsg},
    },
    store::IROH_BLOCK_SIZE,
};
use iroh_io::AsyncStreamReader;
use js_sys::Uint8Array;
use lightdown::Entry;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use wasm_streams::{ReadableStream, readable::IntoStream};
use web_sys::File;

struct Input {
    stream: IntoStream<'static>,
    pending: Bytes,
}

impl AsyncStreamReader for Input {
    async fn read_bytes(&mut self, len: usize) -> io::Result<Bytes> {
        let mut data = Vec::with_capacity(len);
        while data.len() < len {
            if self.pending.is_empty() {
                let Some(chunk) = self.stream.next().await else {
                    break;
                };
                let chunk = chunk
                    .and_then(|value| value.dyn_into::<Uint8Array>())
                    .map_err(|_| io::Error::other("Cannot read file"))?;
                self.pending = chunk.to_vec().into();
            }
            let n = self.pending.len().min(len - data.len());
            data.extend_from_slice(&self.pending.split_to(n));
        }
        Ok(data.into())
    }
    async fn read<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        self.read_bytes_exact(N)
            .await?
            .as_ref()
            .try_into()
            .map_err(|_| io::ErrorKind::UnexpectedEof.into())
    }
}

pub struct Source {
    pub entry: Entry,
    file: File,
    outboard: PreOrderMemOutboard,
}

impl Source {
    pub async fn index(name: String, file: File) -> io::Result<Rc<Self>> {
        let mut input = Input {
            stream: ReadableStream::from_raw(file.stream()).into_stream(),
            pending: Bytes::new(),
        };
        let tree = PreOrderOutboard::<Vec<u8>>::create_sized(
            &mut input,
            file.size() as u64,
            IROH_BLOCK_SIZE,
        )
        .await?;
        if !input.read_bytes(1).await?.is_empty() {
            return Err(io::Error::other("File changed during indexing"));
        }
        let entry = Entry {
            name,
            hash: tree.root.into(),
        };
        let outboard = PreOrderMemOutboard {
            root: tree.root,
            tree: tree.tree,
            data: tree.data,
        };
        Ok(Rc::new(Self {
            entry,
            file,
            outboard,
        }))
    }

    async fn read(&self, start: u64, len: usize) -> io::Result<Bytes> {
        let end = start + len as u64;
        let slice = self
            .file
            .slice_with_f64_and_f64(start as f64, end as f64)
            .map_err(|_| io::Error::other("File unavailable"))?;
        let buffer = JsFuture::from(slice.array_buffer())
            .await
            .map_err(|_| io::Error::other("File unavailable"))?;
        let bytes = Uint8Array::new(&buffer);
        if bytes.length() as usize != len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(bytes.to_vec().into())
    }

    // Only the outboard is resident. Verify each requested leaf against its
    // recorded parent before letting even a partial range reach the network.
    async fn export(&self, msg: &mut ExportBaoMsg) -> Result<(), EncodeError> {
        let tree = self.outboard.tree;
        let mut expected = vec![self.outboard.root];
        if msg.tx.send(EncodedItem::Size(tree.size())).await.is_err() {
            return Ok(());
        }
        for chunk in tree.ranges_pre_order_chunks_iter_ref(&msg.inner.ranges, 0) {
            match chunk {
                BaoChunk::Parent {
                    node, left, right, ..
                } => {
                    let pair = self
                        .outboard
                        .load(node)?
                        .ok_or_else(|| io::Error::other("Missing parent"))?;
                    // Parent pairs come exclusively from the immutable local outboard.
                    expected.pop();
                    if right {
                        expected.push(pair.1);
                    }
                    if left {
                        expected.push(pair.0);
                    }
                    if msg.tx.send(Parent { node, pair }.into()).await.is_err() {
                        return Ok(());
                    }
                }
                BaoChunk::Leaf {
                    start_chunk,
                    size,
                    is_root,
                    ranges,
                    ..
                } => {
                    let bytes = self.read(start_chunk.to_bytes(), size).await?;
                    let mut items = vec![];
                    let actual = traverse_selected_rec(
                        start_chunk,
                        bytes,
                        is_root,
                        ranges,
                        IROH_BLOCK_SIZE.chunk_log().into(),
                        true,
                        &mut items,
                    );
                    if Some(actual) != expected.pop() {
                        return Err(EncodeError::LeafHashMismatch(start_chunk));
                    }
                    for item in items {
                        if msg.tx.send(item).await.is_err() {
                            return Ok(());
                        }
                    }
                }
            }
        }
        let _ = msg.tx.send(EncodedItem::Done).await;
        Ok(())
    }
}

type Index = Rc<RefCell<HashMap<Hash, Vec<Rc<Source>>>>>;

pub struct WebBlobStore {
    pub store: Store,
    index: Index,
}

impl WebBlobStore {
    pub fn new(invalid: impl Fn(Entry) + 'static) -> Self {
        let index = Index::default();
        let data = index.clone();
        let (sender, mut rx) = tokio::sync::mpsc::channel::<Command>(8);
        let invalid = Rc::new(invalid);
        spawn_local(async move {
            while let Some(cmd) = rx.recv().await {
                match cmd {
                    Command::CreateTempTag(m) => {
                        let _ = m.tx.send(TempTag::new(m.inner.value, None)).await;
                    }
                    Command::BlobStatus(m) => {
                        let status = data
                            .borrow()
                            .get(&m.inner.hash)
                            .and_then(|v| v.first())
                            .map(|s| BlobStatus::Complete {
                                size: s.outboard.tree.size(),
                            })
                            .unwrap_or(BlobStatus::NotFound);
                        let _ = m.tx.send(status).await;
                    }
                    Command::ExportBao(mut m) => {
                        let file = data
                            .borrow()
                            .get(&m.inner.hash)
                            .and_then(|v| v.first())
                            .cloned();
                        let index = data.clone();
                        let invalid = invalid.clone();
                        spawn_local(async move {
                            let Some(file) = file else {
                                let _ =
                                    m.tx.send(EncodedItem::Error(EncodeError::Io(
                                        io::ErrorKind::NotFound.into(),
                                    )))
                                    .await;
                                return;
                            };
                            if let Err(err) = file.export(&mut m).await {
                                // A previous transfer must not revoke a replacement registration.
                                let removed = index
                                    .borrow_mut()
                                    .get_mut(&file.entry.hash)
                                    .is_some_and(|files| {
                                        let len = files.len();
                                        files.retain(|s| !Rc::ptr_eq(s, &file));
                                        len != files.len()
                                    });
                                if removed {
                                    invalid(file.entry.clone());
                                }
                                let _ = m.tx.send(EncodedItem::Error(err)).await;
                            }
                        });
                    }
                    Command::Shutdown(m) => {
                        let _ = m.tx.send(()).await;
                        break;
                    }
                    // No import, mutation or filesystem operations are exposed.
                    _ => {}
                }
            }
        });
        Self {
            store: Store::from_client(irpc::LocalSender::from(sender)),
            index,
        }
    }

    pub fn add(&self, file: Rc<Source>) {
        self.index
            .borrow_mut()
            .entry(file.entry.hash)
            .or_default()
            .push(file);
    }

    pub fn clear(&self) {
        self.index.borrow_mut().clear();
    }
}
