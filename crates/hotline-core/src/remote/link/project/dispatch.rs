//! Only the socket owns this table. Register a cancellation token before
//! spawning the request. A cancellation in the very next frame must win
//! even when the task has not been polled yet.
use super::*;
use tokio::task::{Id, JoinSet};

/// Requests one channel answers at once. A viewer of a Space computer
/// holds one while its screen is still, and a second for an instant with
/// each burst of input; two viewers, their file panels and a file being
/// sent must still leave the teammate's own tools room.
const RUNNING: usize = 16;

#[derive(Default)]
pub(in crate::remote::link) struct Operations {
    tasks: JoinSet<Option<Value>>,
    running: HashMap<Id, (String, CancellationToken)>,
}

impl Operations {
    pub(in crate::remote::link) fn busy(&self) -> bool {
        !self.tasks.is_empty()
    }

    pub(in crate::remote::link) async fn next(&mut self) -> Option<Value> {
        let (task, frame) = match self.tasks.join_next_with_id().await? {
            Ok(finished) => finished,
            Err(error) => (error.id(), None),
        };
        self.running.remove(&task);
        frame
    }

    pub(in crate::remote::link) fn receive(
        &mut self,
        frame: Value,
        desk: &str,
        room: Arc<dyn crate::wire::RoomHandle>,
        mut peer: ProjectChannel,
    ) -> Option<Value> {
        let id = frame["id"].as_i64()?;
        let rpc = &frame["params"]["request"];
        let invalid = || Some(json!({"id":id, "ok":false, "error": INVALID}));
        if rpc["method"] == "notifications/cancelled" {
            let Some(wanted) = rpc["params"]["requestId"]
                .as_str()
                .filter(|s| hands::uuid(s))
            else {
                return invalid();
            };
            // Cancellations never affect another channel or generation.
            for (op, stop) in self.running.values() {
                if op == wanted {
                    stop.cancel();
                }
            }
            return Some(json!({"id":id, "ok":true, "result":null}));
        }
        let Some(op) = rpc["id"].as_str().filter(|s| hands::uuid(s)) else {
            return invalid();
        };
        if self.running.len() >= RUNNING || self.running.values().any(|(old, _)| old == op) {
            return Some(json!({"id":id, "ok":false, "error":BUSY}));
        }
        let op = op.to_owned();
        let stop = peer.cancel.child_token();
        peer.cancel = stop.clone();
        let from = desk.to_owned();
        let task = self.tasks.spawn(async move {
            crate::wire::federation_from(
                &frame,
                &from,
                &peer.key.clone(),
                &room,
                Some(peer),
                &mut |_, _, _| {},
            )
            .await
        });
        self.running.insert(task.id(), (op, stop));
        None
    }
}
