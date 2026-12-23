//! What the app listens to while its state says so: streams kept running from one update to
//! the next as long as the app keeps asking for them (by their identity), stopped when it no
//! longer does. The app's `subscription` is asked again after every update.

use std::any::TypeId;
use std::hash::{DefaultHasher, Hash, Hasher};

use futures::stream::{BoxStream, StreamExt};

pub(crate) struct Recipe<M> {
    pub id: u64,
    pub start: Box<dyn FnOnce() -> BoxStream<'static, M> + Send>,
}

/// Streams the app listens to.
pub struct Subscription<M>(pub(crate) Vec<Recipe<M>>);

fn identity(f: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut h = DefaultHasher::new();
    f(&mut h);
    h.finish()
}

impl<M: Send + 'static> Subscription<M> {
    /// Nothing.
    #[must_use]
    pub fn none() -> Self {
        Self(Vec::new())
    }

    /// The stream `builder` makes, kept while asked for (`builder` is its identity).
    pub fn run<S>(builder: fn() -> S) -> Self
    where
        S: futures::Stream<Item = M> + Send + 'static,
    {
        let id = identity(|h| (builder as usize).hash(h));
        Self(vec![Recipe {
            id,
            start: Box::new(move || builder().boxed()),
        }])
    }

    /// The stream `builder` makes from `data`, kept while asked for with the same data.
    pub fn run_with<D, S>(data: D, builder: fn(&D) -> S) -> Self
    where
        D: Hash + Send + 'static,
        S: futures::Stream<Item = M> + Send + 'static,
    {
        let id = identity(|h| {
            (builder as usize).hash(h);
            data.hash(h);
        });
        Self(vec![Recipe {
            id,
            start: Box::new(move || builder(&data).boxed()),
        }])
    }

    /// All of `subs`.
    pub fn batch(subs: impl IntoIterator<Item = Self>) -> Self {
        Self(subs.into_iter().flat_map(|s| s.0).collect())
    }

    /// The same streams, their items made messages of another kind with `f` (part of their
    /// identity: give it no captured state that changes).
    pub fn map<N: Send + 'static, F>(self, f: F) -> Subscription<N>
    where
        F: Fn(M) -> N + Send + Sync + Clone + 'static,
    {
        let kind = TypeId::of::<F>();
        Subscription(
            self.0
                .into_iter()
                .map(|r| {
                    let f = f.clone();
                    Recipe {
                        id: identity(|h| {
                            r.id.hash(h);
                            kind.hash(h);
                        }),
                        start: Box::new(move || (r.start)().map(f).boxed()),
                    }
                })
                .collect(),
        )
    }
}

pub mod time {
    use super::{Recipe, Subscription, identity};
    use futures::StreamExt;
    use std::hash::Hash;
    use std::time::{Duration, Instant};

    /// The time, every `every` (the first after one period). A tick missed while the machine
    /// was busy is skipped, not caught up.
    #[must_use]
    pub fn every(every: Duration) -> Subscription<Instant> {
        let id = identity(|h| {
            "every".hash(h);
            every.hash(h);
        });
        Subscription(vec![Recipe {
            id,
            start: Box::new(move || {
                let mut t = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
                t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                futures::stream::unfold(t, |mut t| async move {
                    let at = t.tick().await;
                    Some((at.into_std(), t))
                })
                .boxed()
            }),
        }])
    }

    /// The time once, at `when`, known by `key`: while the same key is asked for, the one
    /// asked first stands (its deadline is not moved); a new key is a new wait. For a wake at
    /// a moment that is known (the next lyric line), where a period would be late or wasteful.
    #[must_use]
    pub fn once_at(key: impl Hash, when: Instant) -> Subscription<Instant> {
        let id = identity(|h| {
            "once_at".hash(h);
            key.hash(h);
        });
        Subscription(vec![Recipe {
            id,
            start: Box::new(move || {
                futures::stream::once(async move {
                    tokio::time::sleep_until(tokio::time::Instant::from_std(when)).await;
                    Instant::now()
                })
                .boxed()
            }),
        }])
    }
}

pub mod stream {
    use futures::channel::mpsc;
    use futures::stream::{self, Stream, StreamExt};

    /// A stream fed by `f` through a channel of `size`: what `f` sends, until it ends and the
    /// sender is dropped.
    pub fn channel<T: Send + 'static, F>(
        size: usize,
        f: impl FnOnce(mpsc::Sender<T>) -> F + Send + 'static,
    ) -> impl Stream<Item = T> + Send + 'static
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (tx, rx) = mpsc::channel(size);
        let work = stream::once(f(tx)).filter_map(|()| async { None });
        stream::select(rx, work)
    }
}
