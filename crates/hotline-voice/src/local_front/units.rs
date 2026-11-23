//! The local front's reply cut into speakable units as its tokens arrive.
//! The first unit may end at a clause (a comma or other pause after at least
//! six words, as `take_opening_clause` reads it) so sound starts sooner;
//! every later unit is a whole sentence, so prosody holds.

use crate::spoken::{take_opening_clause, take_sentences};

#[derive(Default)]
pub(crate) struct Units {
    pending: String,
    /// Whether a unit has been cut yet: only the first may end at a clause.
    cut: bool,
}

impl Units {
    /// Tokens in, the units now complete out.
    pub(crate) fn push(&mut self, tokens: &str) -> Vec<String> {
        self.pending.push_str(tokens);
        let mut out = take_sentences(&mut self.pending, false);
        if out.is_empty()
            && !self.cut
            && let Some(clause) = take_opening_clause(&mut self.pending)
        {
            out.push(clause);
        }
        self.cut |= !out.is_empty();
        out
    }

    /// The reply is over: whatever is left is the last unit.
    pub(crate) fn finish(&mut self) -> Vec<String> {
        let out = take_sentences(&mut self.pending, true);
        self.cut |= !out.is_empty();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(tokens: &[&str]) -> Vec<Vec<String>> {
        let mut units = Units::default();
        let mut out: Vec<Vec<String>> = tokens.iter().map(|t| units.push(t)).collect();
        out.push(units.finish());
        out
    }

    #[test]
    fn a_sentence_is_a_unit_as_soon_as_it_ends() {
        let out = cut(&["The build", " is green.", " Two tests", " were flaky."]);
        assert_eq!(out[0], Vec::<String>::new());
        assert_eq!(
            out[1],
            Vec::<String>::new(),
            "a stop needs the space after it"
        );
        assert_eq!(out[2], ["The build is green."]);
        assert_eq!(out[3], Vec::<String>::new());
        assert_eq!(out[4], ["Two tests were flaky."]);
    }

    #[test]
    fn only_the_first_unit_may_end_at_a_clause() {
        let mut units = Units::default();
        let none: [String; 0] = [];
        assert_eq!(units.push("The parser test fails on nested quotes"), none);
        assert_eq!(
            units.push(", and the beacon tests"),
            ["The parser test fails on nested quotes,"]
        );
        assert_eq!(
            units.push(" pass. After that, the deploy logs are clean"),
            ["and the beacon tests pass."]
        );
        // The second sentence's comma does not cut it.
        assert_eq!(units.push(", so nothing else is waiting"), none);
        assert_eq!(
            units.finish(),
            ["After that, the deploy logs are clean, so nothing else is waiting"]
        );
    }

    #[test]
    fn a_short_lead_in_waits_for_its_sentence() {
        let mut units = Units::default();
        assert_eq!(units.push("Yes, it is"), [] as [String; 0]);
        assert_eq!(units.push(" Canberra. "), ["Yes, it is Canberra."]);
    }

    #[test]
    fn what_is_left_at_the_end_is_said() {
        assert_eq!(cut(&["Done"]).concat(), ["Done"]);
        assert_eq!(cut(&["  "]).concat(), [] as [String; 0]);
    }
}
