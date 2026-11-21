use std::fs;

use bytes::Bytes;

use crate::{BlobId, DocumentId, Entry, Error, RecordKind, Revision, Session};

fn blob_path(root: &std::path::Path, id: BlobId) -> std::path::PathBuf {
    let name = id.to_string();
    root.join("blobs").join(&name[..2]).join(name)
}

#[tokio::test]
async fn saves_reopens_and_maps_large_blobs() {
    let root = tempfile::tempdir().unwrap();
    let document = DocumentId::new();
    let session = Session::create(root.path(), document, Bytes::from_static(b"initial"))
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from(vec![7; 512 * 1024]);
    let id = BlobId::for_bytes(&bytes);
    let proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"updated"),
            [id],
            [(id, bytes.clone())],
        )
        .unwrap();
    let saved = session.save(&proposed, Entry::default()).await.unwrap();
    assert_eq!(saved.blobs().get(id).await.unwrap(), bytes);
    assert!(!root.path().join("temporary").exists());
    drop((initial, proposed, saved, session));

    let reopened = Session::open(root.path()).await.unwrap();
    let loaded = reopened.load().await.unwrap();
    assert_eq!(loaded.document_id(), document);
    assert_eq!(loaded.revision(), Revision::new(1));
    assert_eq!(loaded.payload(), &Bytes::from_static(b"updated"));
    assert_eq!(loaded.blobs().get(id).await.unwrap(), bytes);
}

#[tokio::test]
async fn corrupt_newest_state_falls_back_to_previous_slot() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::create(
        root.path(),
        DocumentId::new(),
        Bytes::from_static(b"initial"),
    )
    .await
    .unwrap();
    let initial = session.load().await.unwrap();
    let proposed = initial
        .update(Revision::new(1), Bytes::from_static(b"newest"), [], [])
        .unwrap();
    let saved = session.save(&proposed, Entry::default()).await.unwrap();
    drop((initial, proposed, saved, session));

    fs::write(root.path().join("state-b.khr"), b"torn").unwrap();
    let reopened = Session::open(root.path()).await.unwrap();
    assert_eq!(reopened.revision(), Revision::ZERO);
    assert_eq!(
        reopened.load().await.unwrap().payload(),
        &Bytes::from_static(b"initial")
    );
}

#[tokio::test]
async fn missing_newest_blob_falls_back_to_previous_slot() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::create(
        root.path(),
        DocumentId::new(),
        Bytes::from_static(b"initial"),
    )
    .await
    .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from_static(b"blob");
    let id = BlobId::for_bytes(&bytes);
    let proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"newest"),
            [id],
            [(id, bytes)],
        )
        .unwrap();
    let saved = session.save(&proposed, Entry::default()).await.unwrap();
    drop((initial, proposed, saved, session));
    fs::remove_file(blob_path(root.path(), id)).unwrap();

    let reopened = Session::open(root.path()).await.unwrap();
    assert_eq!(reopened.revision(), Revision::ZERO);
}

#[tokio::test]
async fn project_lock_lives_as_long_as_blob_scopes() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::create(root.path(), DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let state = session.load().await.unwrap();
    drop(session);
    assert!(matches!(
        Session::open(root.path()).await,
        Err(Error::Locked)
    ));
    drop(state);
    Session::open(root.path()).await.unwrap();
}

#[tokio::test]
async fn garbage_collection_keeps_both_slots_and_active_states() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::create(root.path(), DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from_static(b"retained");
    let id = BlobId::for_bytes(&bytes);
    let first_proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"one"),
            [id],
            [(id, bytes)],
        )
        .unwrap();
    let first = session
        .save(&first_proposed, Entry::default())
        .await
        .unwrap();
    drop(first_proposed);
    let second_proposed = first
        .update(Revision::new(2), Bytes::from_static(b"two"), [], [])
        .unwrap();
    let second = session
        .save(&second_proposed, Entry::default())
        .await
        .unwrap();
    drop(second_proposed);
    assert_eq!(session.collect_garbage().await.unwrap().blobs, 0);

    let third_proposed = second
        .update(Revision::new(3), Bytes::from_static(b"three"), [], [])
        .unwrap();
    let third = session
        .save(&third_proposed, Entry::default())
        .await
        .unwrap();
    drop(third_proposed);
    drop((initial, first, second, third));
    let report = session.collect_garbage().await.unwrap();
    assert_eq!(report.blobs, 1);
    assert!(!blob_path(root.path(), id).exists());
}

#[tokio::test]
async fn rejects_stale_saves() {
    let session = Session::memory(DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let state = session.load().await.unwrap();
    assert!(matches!(
        session.save(&state, Entry::default()).await,
        Err(Error::RevisionConflict { .. })
    ));
}

async fn saved(
    session: &Session,
    state: &crate::State,
    revision: u64,
    payload: &'static str,
) -> crate::State {
    let proposed = state
        .update(
            Revision::new(revision),
            Bytes::from_static(b"state"),
            state.blobs().ids(),
            [],
        )
        .unwrap();
    session
        .save(
            &proposed,
            Entry {
                payload: Bytes::from_static(payload.as_bytes()),
                blobs: Default::default(),
            },
        )
        .await
        .unwrap()
}

fn summary(records: &[crate::Record]) -> Vec<(u64, RecordKind, Bytes)> {
    records
        .iter()
        .map(|record| (record.revision.get(), record.kind, record.payload.clone()))
        .collect()
}

#[tokio::test]
async fn history_survives_reopening() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::create(root.path(), DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let one = saved(&session, &initial, 1, "one").await;
    session
        .append_note(Bytes::from_static(b"note"))
        .await
        .unwrap();
    let two = saved(&session, &one, 2, "two").await;
    let expected = vec![
        (1, RecordKind::Commit, Bytes::from_static(b"one")),
        (1, RecordKind::Note, Bytes::from_static(b"note")),
        (2, RecordKind::Commit, Bytes::from_static(b"two")),
    ];
    assert_eq!(summary(&session.history().await.unwrap()), expected);
    drop((initial, one, two, session));

    let reopened = Session::open(root.path()).await.unwrap();
    assert_eq!(summary(&reopened.history().await.unwrap()), expected);
}

#[tokio::test]
async fn torn_last_record_is_dropped() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::create(root.path(), DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let one = saved(&session, &initial, 1, "one").await;
    session
        .append_note(Bytes::from_static(b"note"))
        .await
        .unwrap();
    drop((initial, one, session));
    let path = root.path().join("history.khrlog");
    let length = fs::metadata(&path).unwrap().len();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(length - 3).unwrap();
    drop(file);

    let reopened = Session::open(root.path()).await.unwrap();
    assert_eq!(
        summary(&reopened.history().await.unwrap()),
        vec![(1, RecordKind::Commit, Bytes::from_static(b"one"))]
    );
    let initial = reopened.load().await.unwrap();
    saved(&reopened, &initial, 2, "two").await;
    assert_eq!(reopened.history().await.unwrap().len(), 2);
}

#[tokio::test]
async fn records_past_the_head_are_dropped() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::create(root.path(), DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let one = saved(&session, &initial, 1, "one").await;
    let two = saved(&session, &one, 2, "two").await;
    drop((initial, one, two, session));
    // Revision 2 went to slot A (0 in A, 1 in B), so the head falls back to revision 1.
    fs::write(root.path().join("state-a.khr"), b"torn").unwrap();

    let reopened = Session::open(root.path()).await.unwrap();
    assert_eq!(reopened.revision(), Revision::new(1));
    assert_eq!(
        summary(&reopened.history().await.unwrap()),
        vec![(1, RecordKind::Commit, Bytes::from_static(b"one"))]
    );
}

#[tokio::test]
async fn history_starts_after_a_record_whose_blob_is_gone() {
    let root = tempfile::tempdir().unwrap();
    let session = Session::create(root.path(), DocumentId::new(), Bytes::new())
        .await
        .unwrap();
    let initial = session.load().await.unwrap();
    let bytes = Bytes::from_static(b"page");
    let id = BlobId::for_bytes(&bytes);
    let proposed = initial
        .update(
            Revision::new(1),
            Bytes::from_static(b"one"),
            [id],
            [(id, bytes)],
        )
        .unwrap();
    let one = session.save(&proposed, Entry::default()).await.unwrap();
    drop(proposed);
    // Undoing revision 2 would bring the blob back.
    let proposed = one
        .update(Revision::new(2), Bytes::from_static(b"two"), [], [])
        .unwrap();
    let two = session
        .save(
            &proposed,
            Entry {
                payload: Bytes::from_static(b"two"),
                blobs: [id].into(),
            },
        )
        .await
        .unwrap();
    let three = saved(&session, &two, 3, "three").await;
    assert_eq!(session.collect_garbage().await.unwrap().blobs, 0);
    drop((initial, proposed, one, two, three, session));
    fs::remove_file(blob_path(root.path(), id)).unwrap();

    let reopened = Session::open(root.path()).await.unwrap();
    assert_eq!(reopened.revision(), Revision::new(3));
    assert_eq!(
        summary(&reopened.history().await.unwrap()),
        vec![(3, RecordKind::Commit, Bytes::from_static(b"three"))]
    );
}
