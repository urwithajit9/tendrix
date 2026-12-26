//! Commands forwarded to the hub and not answered yet (CLD-031).

use std::collections::BTreeMap;

/// How long Heartwood or Cambium has to answer. Both do so in the same loop
/// pass; CLD-031 wants the whole round trip under five seconds, so by ten
/// something is wrong and the person should hear it.
pub const ANSWER_WITHIN_S: u64 = 10;

/// Ids by the time they were forwarded. Bounded by [`Waiting::overdue`].
#[derive(Debug, Default)]
pub struct Waiting(BTreeMap<String, u64>);

impl Waiting {
    pub fn forwarded(&mut self, command_id: &str, now: u64) {
        self.0.insert(command_id.to_owned(), now);
    }

    /// Whether this was still waited for. Each command is answered once, and
    /// an id Canopy never sent is not passed on.
    pub fn answered(&mut self, command_id: &str) -> bool {
        self.0.remove(command_id).is_some()
    }

    /// Takes out the commands nobody answered in time.
    pub fn overdue(&mut self, now: u64) -> Vec<String> {
        let late: Vec<String> = self
            .0
            .iter()
            .filter(|(_, &at)| now.saturating_sub(at) >= ANSWER_WITHIN_S)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &late {
            self.0.remove(id);
        }
        late
    }
}
