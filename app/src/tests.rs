use std::fs;

use iroh::{EndpointAddr, address_lookup::memory::MemoryLookup};
use tokio::{
    sync::oneshot,
    time::{sleep, timeout},
};

use super::*;

#[test]
fn saved_id_is_read_only_and_the_publisher_is_exclusive() -> Result<()> {
    let home = tempfile::tempdir()?;
    let identity = Identity {
        dir: home.path().join("data"),
    };
    let path = identity.dir.join("secret.key");
    assert!(identity.id().is_err());
    assert!(!identity.dir.exists());

    let (key, lock) = identity.acquire()?;
    assert_eq!(identity.id()?, key.public());
    assert_eq!(path.metadata()?.len(), 32);
    assert!(identity.acquire().is_err());
    drop(lock);
    assert_eq!(identity.acquire()?.0.public(), key.public());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata()?.permissions().mode() & 0o777, 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(identity.acquire().is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    fs::write(&path, b"incomplete")?;
    assert!(identity.id().is_err());
    assert!(identity.acquire().is_err());
    assert_eq!(fs::read(&path)?, b"incomplete");
    Ok(())
}

fn local(peers: &MemoryLookup) -> Builder {
    Endpoint::builder(presets::Minimal)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .address_lookup(peers.clone())
}

async fn wait_for(node: &Node, peer: EndpointId, expected: &[(&str, Hash)]) -> Result<()> {
    timeout(Duration::from_secs(5), async {
        loop {
            let files = node.list(peer).await?;
            if files.len() == expected.len()
                && expected.iter().all(|&(name, hash)| {
                    files
                        .iter()
                        .any(|file| file.name == name && file.hash == hash)
                })
            {
                return Ok(());
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .with_context(|| format!("timed out waiting for {expected:?}"))?
}

#[tokio::test]
async fn sharing_tracks_files_and_only_serves_current_snapshots() -> Result<()> {
    let root = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    let dir = root.path();
    let identity = || Identity {
        dir: dir.join("identity"),
    };
    let original = dir.join("original.txt");
    fs::write(&original, "first")?;
    fs::write(dir.join(".env"), "hidden")?;
    fs::create_dir(dir.join(".git"))?;
    fs::write(dir.join(".git/config"), "private")?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(out.path(), dir.join("link"))?;

    let peers = MemoryLookup::new();
    let publisher = Node::bind(local(&peers), Some(identity())).await?;
    fs::copy(identity().dir.join("secret.key"), dir.join("backup.bin"))?;
    fs::write(dir.join("short"), [0u8; 32])?;
    let id = publisher.id();
    peers.add_endpoint_info(
        EndpointAddr::new(id).with_ip_addr(publisher.endpoint.bound_sockets()[0]),
    );
    let sharing = publisher.share_dir(dir).await?;
    assert_eq!(sharing.id(), identity().id()?);
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(sharing.run(async {
        stopped.await.unwrap();
        Ok(())
    }));
    let client = Node::bind(local(&peers), None).await?;
    assert_ne!(id, client.id());
    let first = Hash::new("first");
    wait_for(
        &client,
        id,
        &[("original.txt", first), ("short", Hash::new([0u8; 32]))],
    )
    .await?;
    let backup = Hash::new(fs::read(dir.join("backup.bin"))?);
    assert!(
        client
            .get(id, backup, &out.path().join("backup"))
            .await
            .is_err()
    );
    fs::remove_file(dir.join("short"))?;
    let output = out.path().join("download");
    client.get(id, first, &output).await?;
    assert_eq!(fs::read(&output)?, b"first");

    let updated = Hash::new("other");
    fs::write(&original, "other")?;
    wait_for(&client, id, &[("original.txt", updated)]).await?;
    assert!(client.get(id, updated, &output).await.is_err());
    assert_eq!(fs::read(&output)?, b"first");
    let denied = out.path().join("denied");
    assert!(client.get(id, first, &denied).await.is_err());
    assert!(!denied.exists());
    assert_eq!(fs::read_dir(out.path())?.count(), 1);

    let bytes = vec![42; 1_000_000];
    let hash = Hash::new(&bytes);
    fs::create_dir(dir.join("sub"))?;
    fs::write(dir.join("sub/photo"), &bytes)?;
    fs::rename(&original, dir.join("renamed"))?;
    wait_for(&client, id, &[("renamed", updated), ("sub/photo", hash)]).await?;
    let copy = out.path().join("large");
    client.get(id, hash, &copy).await?;
    assert_eq!(fs::read(copy)?, bytes);

    fs::remove_file(dir.join("renamed"))?;
    fs::remove_dir_all(dir.join("sub"))?;
    wait_for(&client, id, &[]).await?;
    assert!(client.get(id, hash, &denied).await.is_err());
    fs::write(dir.join("empty"), [])?;
    wait_for(&client, id, &[("empty", Hash::EMPTY)]).await?;
    let empty = out.path().join("empty");
    client.get(id, Hash::EMPTY, &empty).await?;
    assert_eq!(empty.metadata()?.len(), 0);
    client.close().await;
    stop.send(()).unwrap();
    task.await??;
    let next = Node::bind(local(&peers), Some(identity())).await?;
    assert_eq!(next.id(), id);
    next.close().await;
    Ok(())
}
