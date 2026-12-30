use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Barrier, Mutex,
};
use tl_model::consent::{Consent, ConsentError, Frozen};

fn preview(book: &Consent<u64>) -> String {
    book.prepare(
        "task-a",
        "redact",
        17,
        Frozen {
            destination: "https://model.example.com/v1/chat/completions".into(),
            requests: vec![r#"{"model":"demo","messages":["合成"]}"#.into()],
        },
    )
    .id
}

#[test]
fn reject_unknown_revoked_expired_restarted_and_superseded_previews() {
    let now = Arc::new(AtomicU64::new(10));
    let clock = now.clone();
    let book = Consent::with_clock(move || clock.load(Ordering::SeqCst));
    let id = preview(&book);
    assert!(book.take("unknown").is_err());
    assert_eq!(
        Consent::<u64>::default().take(&id).unwrap_err(),
        ConsentError::Invalid
    );
    assert!(book.cancel(&id));
    assert!(book.take(&id).is_err());
    let old = preview(&book);
    let ticket = book.take(&old).unwrap();
    assert!(book.is_current(&ticket));
    let old = preview(&book);
    let current = preview(&book);
    assert_eq!(book.take(&old).unwrap_err(), ConsentError::Stale);
    now.store(300_010, Ordering::SeqCst);
    assert!(!book.is_current(&ticket));
    assert_eq!(book.take(&current).unwrap_err(), ConsentError::Invalid);
}

#[test]
fn simultaneous_confirmation_releases_one_frozen_request_to_sender() {
    let book = Arc::new(Consent::default());
    let id = preview(&book);
    let captured = Mutex::new(Vec::new());
    let barrier = Barrier::new(2);
    assert!(captured.lock().unwrap().is_empty());
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                barrier.wait();
                if let Ok(ticket) = book.take(&id) {
                    assert_eq!(ticket.task_id, "task-a");
                    assert_eq!(ticket.binding, 17);
                    captured.lock().unwrap().push(ticket.frozen);
                }
            });
        }
    });
    let hits = captured.lock().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits[0].destination,
        "https://model.example.com/v1/chat/completions"
    );
    assert_eq!(
        hits[0].requests,
        [r#"{"model":"demo","messages":["合成"]}"#]
    );
    assert!(book.take(&id).is_err());
}
