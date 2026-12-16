//! A computer capture leaves its line as a thumbnail, its whole kept on the
//! desk ([`crate::sent::capture`]).
//!
//! The turn's updates become lines in one place ([`super::prompt::event_of`]),
//! which knows neither the desk's folder nor whose turn it is; each writer
//! that does knows them, and hands a capture's line through [`kept`] on its
//! way to the stream. A writer that cannot (a test's) writes the whole
//! capture, as every writer did before.

use crate::contract::TranscriptEvent;
use crate::images::DECODERS;
use std::path::Path;

/// The frame line with its capture kept as a file and a thumbnail in its
/// place, or the line as it came: any other line, one already kept, and one
/// whose capture could not be kept, which is written whole as it always was.
///
/// The picture work (a decode of the whole screen and an encode of its
/// thumbnail) runs on a blocking thread, two at a time across the desk with
/// every other picture it makes, so a turn's frames wait on each other and
/// never on the async workers.
pub(super) async fn kept(root: &Path, persona_id: &str, event: TranscriptEvent) -> TranscriptEvent {
    let TranscriptEvent::ComputerFrame {
        id,
        ts,
        data_url,
        whole: None,
    } = event
    else {
        return event;
    };
    let Ok(permit) = DECODERS.acquire().await else {
        return TranscriptEvent::ComputerFrame {
            id,
            ts,
            data_url,
            whole: None,
        };
    };
    let (root, persona_id, frame_id, capture) = (
        root.to_path_buf(),
        persona_id.to_string(),
        id.clone(),
        data_url.clone(),
    );
    let made = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        crate::sent::capture::keep(&root, &persona_id, &frame_id, &capture)
    })
    .await
    .unwrap_or_else(|_| Err("its thumbnail's thread stopped.".to_string()));
    match made {
        Ok(kept) => TranscriptEvent::ComputerFrame {
            id,
            ts,
            data_url: kept.thumbnail,
            whole: Some(kept.whole),
        },
        Err(reason) => {
            eprintln!("A computer capture is written whole in its line: {reason}");
            TranscriptEvent::ComputerFrame {
                id,
                ts,
                data_url,
                whole: None,
            }
        }
    }
}
