//! The version floor (task-606): a desk on 0.53 or later links only with
//! desks on 0.53 or later, and its window opens and pairs only with them. A
//! desk or window from before 0.53 keeps everything it could do towards a
//! 0.53 desk as an owner or a phone; it only cannot link.
//!
//! What a desk is is said as a small number, its generation, never as its
//! version string: on the wire hello of every seat, in a pairing invitation,
//! in the answer of its link door, in a link dialler's first frame and in
//! `desks.link_accept`. Each is sealed as the fields around it are: the
//! hello, the dialler's frame and the ask go over the Noise channel, and the
//! door's answer is the handshake's second message, from the pinned key. A
//! desk from before 0.53 says none, so none is 0.52 or older.
use serde_json::Value;

/// This desk's generation: the link and pairing rules it keeps. 53 was the
/// first 0.53 beta; 54 is the 0.53 beta whose Space keeps its settings once
/// for every desk, whose records a desk of 53 cannot read.
pub const GENERATION: u32 = 54;
/// The oldest generation a desk of this one's links with or opens. Spaces
/// are on the beta track alone, so an earlier 0.53 beta is asked to update
/// rather than kept in step.
pub const FLOOR: u32 = 54;
/// What a desk under the floor is shown as on a 0.53 desk or window.
pub use crate::linked::UPDATE_THAT_DESK;
/// What an older desk is told when it asks this one to link: its own
/// person reads it, about their own desk.
pub const UPDATE_THIS_DESK: &str = "Update this desk first.";

/// Whether a desk that said `generation` (none: it said nothing) is at or
/// above the floor.
pub fn current(generation: Option<u64>) -> bool {
    generation.is_some_and(|said| said >= u64::from(FLOOR))
}

/// The generation `said` names, if it names one.
pub fn said(said: &Value) -> Option<u64> {
    said.get("generation").and_then(Value::as_u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn none_or_an_older_generation_is_under_the_floor() {
        assert!(!current(None));
        assert!(!current(Some(52)));
        assert!(
            !current(Some(53)),
            "a beta from before the Space kept its settings"
        );
        assert!(current(Some(54)));
        assert!(current(Some(60)));
        assert_eq!(said(&json!({"generation": 53})), Some(53));
        assert_eq!(said(&json!({"generation": "53"})), None);
        assert_eq!(said(&json!({"type": "hello"})), None);
    }
}
