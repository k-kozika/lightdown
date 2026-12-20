use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::Arc,
};

use iroh::endpoint::{Connection, ReadToEndError, RecvStream, SendStream};
use iroh_blobs::{Hash, api::TempTag, protocol::ERR_PERMISSION};
use serde::{Deserialize, Serialize};

use crate::{Error, Shares};

/// Maximum UTF-8 byte length of a display name in version 1.
pub const MAX_NAME_BYTES: usize = 255;
/// Maximum number of distinct (display name, hash) pairs.
pub const MAX_ENTRIES: usize = 4096;
// Postcard uses up to two bytes each for the count and these string lengths.
const MAX_LIST_BYTES: usize = 2 + MAX_ENTRIES * (2 + MAX_NAME_BYTES + 32);
const LIST_REQUEST: &[u8] = &[0];

/// One published file. Treat the display name as untrusted metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Display name set by the publishing application.
    pub name: String,
    /// BLAKE3 hash of the original, uncompressed bytes.
    pub hash: Hash,
}

impl Entry {
    pub(crate) fn valid_name(&self) -> bool {
        (1..=MAX_NAME_BYTES).contains(&self.name.len())
    }
}

#[derive(Debug)]
struct Publication {
    names: BTreeSet<String>,
    pin: Arc<TempTag>,
}

#[derive(Debug, Default)]
pub(crate) struct Catalog {
    files: BTreeMap<Hash, Publication>,
    entries: usize,
}

impl Catalog {
    pub(crate) fn insert(&mut self, entry: &Entry, pin: TempTag) -> Result<(), Error> {
        if self
            .files
            .get(&entry.hash)
            .is_some_and(|file| file.names.contains(&entry.name))
        {
            return Ok(());
        }
        if self.entries == MAX_ENTRIES {
            return Err(Error::CatalogFull);
        }
        let file = self.files.entry(entry.hash).or_insert_with(|| Publication {
            names: BTreeSet::new(),
            pin: Arc::new(pin),
        });
        file.names.insert(entry.name.clone());
        self.entries += 1;
        Ok(())
    }

    pub(crate) fn remove(&mut self, entry: &Entry) -> bool {
        let Some(file) = self.files.get_mut(&entry.hash) else {
            return false;
        };
        if !file.names.remove(&entry.name) {
            return false;
        }
        self.entries -= 1;
        if file.names.is_empty() {
            self.files.remove(&entry.hash);
        }
        true
    }

    pub(crate) fn pin(&self, hash: Hash) -> Option<Arc<TempTag>> {
        self.files.get(&hash).map(|file| file.pin.clone())
    }

    pub(crate) fn snapshot(&self) -> Vec<Entry> {
        let mut entries = Vec::with_capacity(self.entries);
        for (&hash, file) in &self.files {
            entries.extend(file.names.iter().map(|name| Entry {
                name: name.clone(),
                hash,
            }));
        }
        entries
    }
}

impl Shares {
    pub(crate) async fn serve_list(
        &self,
        mut send: SendStream,
        mut recv: RecvStream,
    ) -> io::Result<()> {
        if recv.read_to_end(LIST_REQUEST.len()).await.as_deref() != Ok(LIST_REQUEST) {
            send.reset(ERR_PERMISSION)?;
            return Ok(());
        }
        let entries = self.catalog.lock().unwrap().snapshot();
        let bytes = postcard::to_stdvec(&entries).map_err(io::Error::other)?;
        send.write_all(&bytes).await?;
        send.finish()?;
        Ok(())
    }
}

pub(crate) async fn query(conn: Connection) -> Result<Vec<Entry>, Error> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(io::Error::from)?;
    send.write_all(LIST_REQUEST)
        .await
        .map_err(io::Error::from)?;
    send.finish().map_err(io::Error::from)?;
    let bytes = recv
        .read_to_end(MAX_LIST_BYTES)
        .await
        .map_err(|err| match err {
            ReadToEndError::TooLong => Error::InvalidList,
            ReadToEndError::Read(source) => Error::Stream(source.into()),
        })?;
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Result<Vec<Entry>, Error> {
    // Validate the count before allocating the peer-supplied Vec length.
    let (count, mut rest) =
        postcard::take_from_bytes::<usize>(bytes).map_err(|_| Error::InvalidList)?;
    if count > MAX_ENTRIES {
        return Err(Error::InvalidList);
    }
    let mut files = Vec::with_capacity(count);
    for _ in 0..count {
        let (entry, remaining) =
            postcard::take_from_bytes::<Entry>(rest).map_err(|_| Error::InvalidList)?;
        if !entry.valid_name() {
            return Err(Error::InvalidList);
        }
        files.push(entry);
        rest = remaining;
    }
    if !rest.is_empty() {
        return Err(Error::InvalidList);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_blobs::store::mem::MemStore;

    #[test]
    fn list_codec_checks_message_boundaries_and_limits() {
        let file = Entry {
            name: "a".repeat(MAX_NAME_BYTES),
            hash: Hash::EMPTY,
        };
        let files = vec![file; MAX_ENTRIES];
        let bytes = postcard::to_stdvec(&files).unwrap();
        assert_eq!(bytes.len(), MAX_LIST_BYTES);
        assert_eq!(decode(&bytes).unwrap(), files);
        assert!(decode(&[0]).unwrap().is_empty());
        let too_many = postcard::to_stdvec(&(MAX_ENTRIES + 1)).unwrap();
        let long_name = Entry {
            name: "あ".repeat(86),
            hash: Hash::EMPTY,
        };
        let long_name = postcard::to_stdvec(&[long_name][..]).unwrap();
        for bad in [
            &[][..],
            &[0, 1],
            &[1, 1, 0xff],
            &bytes[..bytes.len() - 1],
            &too_many,
            &long_name,
        ] {
            assert!(matches!(decode(bad), Err(Error::InvalidList)));
        }
    }

    #[tokio::test]
    async fn registration_checks_name_and_completeness() {
        let store = MemStore::new();
        let shares = Shares::new(&store);
        for name in [String::new(), "あ".repeat(86)] {
            assert!(matches!(
                shares.register(name, Hash::EMPTY).await,
                Err(Error::InvalidName)
            ));
        }
        let missing = Hash::new(b"missing");
        assert!(
            matches!(shares.register("absent", missing).await, Err(Error::Incomplete(h)) if h == missing)
        );
        assert!(shares.catalog.lock().unwrap().snapshot().is_empty());
        let entry = shares.register("あ".repeat(85), Hash::EMPTY).await.unwrap();
        assert!(shares.clone().unregister(&entry));
    }

    #[tokio::test]
    async fn partial_blobs_cannot_be_registered() {
        use iroh_blobs::protocol::{ChunkRanges, ChunkRangesExt};

        let original = MemStore::new();
        let partial = MemStore::new();
        let hash = original.add_bytes(vec![5; 128 * 1024]).await.unwrap().hash;
        let ranges = ChunkRanges::chunk(0);
        let mut encoded = Vec::new();
        original
            .export_bao(hash, ranges.clone())
            .write(&mut encoded)
            .await
            .unwrap();
        partial
            .import_bao_bytes(hash, ranges, encoded)
            .await
            .unwrap();
        let shares = Shares::new(&partial);
        assert!(
            matches!(shares.register("partial", hash).await, Err(Error::Incomplete(h)) if h == hash)
        );
        assert!(shares.catalog.lock().unwrap().snapshot().is_empty());
    }

    #[tokio::test]
    async fn a_full_catalog_accepts_duplicates_and_reuses_released_slots() {
        let store = MemStore::new();
        let shares = Shares::new(&store);
        for i in 0..MAX_ENTRIES {
            shares.register(i.to_string(), Hash::EMPTY).await.unwrap();
        }
        assert!(matches!(
            shares.register("extra", Hash::EMPTY).await,
            Err(Error::CatalogFull)
        ));
        let first = shares.register("0", Hash::EMPTY).await.unwrap();
        assert!(shares.unregister(&first));
        shares.register("extra", Hash::EMPTY).await.unwrap();
    }
}
