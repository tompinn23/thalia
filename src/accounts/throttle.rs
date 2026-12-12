//! Limits password guesses: 10 wrong ones for a username from one address within 15 minutes
//! refuse more until the oldest is 15 minutes old. Counted by both, so someone guessing from
//! elsewhere doesn't lock the owner out. Behind a proxy every address is the proxy's.
//!
//! Counts are kept in memory, so a restart forgets them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ATTEMPTS: usize = 10;
const WINDOW: Duration = Duration::from_secs(15 * 60);

/// Who is being guessed, and from where.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Guesser {
    username: String,
    ip: Option<String>,
}

impl Guesser {
    /// Usernames ignore case, and none is longer than 64 characters.
    pub fn new(username: &str, ip: Option<&str>) -> Self {
        Guesser {
            username: username.chars().take(64).collect::<String>().to_lowercase(),
            ip: ip.map(String::from),
        }
    }
}

/// The recent wrong guesses.
#[derive(Clone, Default)]
pub struct Throttle(Arc<Mutex<HashMap<Guesser, Vec<Instant>>>>);

impl Throttle {
    /// Whether a password may be checked now. An admitted check counts as wrong until
    /// [`Throttle::succeeded`] says otherwise, so checks made at once can't pass the limit.
    pub fn admit(&self, who: &Guesser) -> bool {
        let now = Instant::now();
        let mut guesses = self.0.lock().unwrap();
        guesses.retain(|_, at| {
            at.retain(|t| now.duration_since(*t) < WINDOW);
            !at.is_empty()
        });
        let at = guesses.entry(who.clone()).or_default();
        if at.len() >= ATTEMPTS {
            return false;
        }
        at.push(now);
        true
    }

    /// Whether the next check would be refused.
    pub fn blocked(&self, who: &Guesser) -> bool {
        let guesses = self.0.lock().unwrap();
        guesses.get(who).is_some_and(|at| at.len() >= ATTEMPTS)
    }

    /// The password was right: the count starts over.
    pub fn succeeded(&self, who: &Guesser) {
        self.0.lock().unwrap().remove(who);
    }
}
