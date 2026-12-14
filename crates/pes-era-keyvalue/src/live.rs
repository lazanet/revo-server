//! A value shared between the composition root and a connection's handlers,
//! changed without restarting the process.
//!
//! The announcements a deployment shows players - the lobby greeting, the
//! information list - are edited from the web panel while the server keeps
//! running, so a handler cannot capture them once at start-up the way it
//! captures its port or its title. [`Live<T>`] is the seam: the composition
//! root hands every connection's handler the same handle, an edit calls
//! [`Live::set`], and the next request any handler answers reads it through
//! [`Live::snapshot`]. The shape mirrors
//! `pes_service_gate::provider::NewsFeed`, which solves the same problem for
//! that era's message of the day.

use std::sync::{Arc, RwLock};

/// A cheaply cloned handle to a value that can change while the server runs.
///
/// Every clone reads and writes the same underlying cell. The inner `Arc`
/// around the value itself means [`Self::snapshot`] never holds the lock for
/// longer than it takes to bump a reference count, so a slow renderer never
/// blocks a concurrent [`Self::set`].
#[derive(Debug)]
pub struct Live<T>(Arc<RwLock<Arc<T>>>);

impl<T> Live<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(value))))
    }

    /// The current value.
    ///
    /// A poisoned lock still yields whatever was last written rather than
    /// panicking: a connection handler answering a client must not go down
    /// because some other task panicked while holding this lock.
    pub fn snapshot(&self) -> Arc<T> {
        match self.0.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    pub fn set(&self, value: T) {
        match self.0.write() {
            Ok(mut guard) => *guard = Arc::new(value),
            Err(poisoned) => *poisoned.into_inner() = Arc::new(value),
        }
    }
}

impl<T> Clone for Live<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Default> Default for Live<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

/// Compares the current values rather than the handles, so two independently
/// constructed handles that happen to agree right now compare equal. Used
/// only by tests and by the handlers' own derived `PartialEq`, never on a
/// request path.
impl<T: PartialEq> PartialEq for Live<T> {
    fn eq(&self, other: &Self) -> bool {
        *self.snapshot() == *other.snapshot()
    }
}

impl<T: Eq> Eq for Live<T> {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_clone_sees_a_set_made_through_another() {
        let feed = Live::new(1);
        let other = feed.clone();
        feed.set(2);
        assert_eq!(*other.snapshot(), 2);
    }

    #[test]
    fn equality_compares_content_not_identity() {
        assert_eq!(Live::new(vec![1, 2]), Live::new(vec![1, 2]));
        assert_ne!(Live::new(vec![1]), Live::new(vec![2]));
    }
}
