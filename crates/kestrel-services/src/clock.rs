//! Wakes exactly when the minute (or second) changes on the wall clock; nothing ticks in
//! between.
//!
//! The wait is a timerfd on the real-time clock set to the boundary as an absolute time, with
//! `TFD_TIMER_CANCEL_ON_SET`, as GNOME's wall clock does (gnome-desktop,
//! libgnome-desktop/gnome-datetime-source.c: `timerfd_create (CLOCK_REALTIME, …)`,
//! `TFD_TIMER_ABSTIME`, `TFD_TIMER_CANCEL_ON_SET`). A sleep on tokio's clock (monotonic, which
//! stands still while the machine sleeps) woke at the boundary plus a few milliseconds of
//! slack, and after a suspend showed the time from before it until the rest of that minute had
//! passed again; a clock set (NTP, by hand) was not seen until the next boundary either. The
//! timer fires at once on resume when its time has passed, and ends early when the clock is
//! set.

use futures::{SinkExt, Stream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

/// A timer on the wall clock.
struct WallTimer(tokio::io::unix::AsyncFd<OwnedFd>);

impl WallTimer {
    fn new() -> std::io::Result<WallTimer> {
        // Safety: timerfd_create takes a clock id and flags and returns a new fd or -1.
        let fd = unsafe {
            libc::timerfd_create(libc::CLOCK_REALTIME, libc::TFD_CLOEXEC | libc::TFD_NONBLOCK)
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // Safety: a fresh fd that nothing else owns.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // Safety: the fd is owned here and stays open as long as the AsyncFd holds it.
        let fd = unsafe {
            tokio::io::unix::AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE)
        }?;
        Ok(WallTimer(fd))
    }

    /// Waits until the next whole multiple of `every` seconds since the epoch on the wall
    /// clock, or until the clock is set, whichever comes first.
    async fn next(&self, every: i64) -> std::io::Result<()> {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // Safety: writes the time into `now`.
        unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &raw mut now) };
        self.until(libc::timespec {
            tv_sec: (now.tv_sec / every + 1) * every,
            tv_nsec: 0,
        })
        .await
    }

    /// Waits until the wall clock reaches `at`, or until the clock is set, whichever comes
    /// first (at once when `at` has passed).
    async fn until(&self, at: libc::timespec) -> std::io::Result<()> {
        let at = libc::itimerspec {
            it_interval: libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: at,
        };
        let fd = self.0.get_ref().as_raw_fd();
        // Safety: `at` is a valid itimerspec; the old value is not asked for.
        let set = unsafe {
            libc::timerfd_settime(
                fd,
                libc::TFD_TIMER_ABSTIME | libc::TFD_TIMER_CANCEL_ON_SET,
                &raw const at,
                std::ptr::null_mut(),
            )
        };
        if set < 0 {
            return Err(std::io::Error::last_os_error());
        }
        loop {
            let mut ready = self.0.readable().await?;
            let mut n = 0u64;
            // Safety: reads at most 8 bytes into `n`.
            let read = unsafe { libc::read(fd, (&raw mut n).cast(), 8) };
            if read == 8 {
                return Ok(());
            }
            match std::io::Error::last_os_error().raw_os_error() {
                // The clock was set: the time shown changed.
                Some(libc::ECANCELED) => return Ok(()),
                Some(libc::EAGAIN | libc::EINTR) => ready.clear_ready(),
                _ => return Err(std::io::Error::last_os_error()),
            }
        }
    }
}

/// A tick at each boundary of `every` seconds on the wall clock, for as long as it is polled.
fn ticks(every: i64) -> impl Stream<Item = ()> {
    crate::stream::channel(1, async move |mut out| {
        let timer = match WallTimer::new() {
            Ok(t) => t,
            Err(e) => {
                log::warn!("clock: no wall-clock timer: {e}");
                return;
            }
        };
        loop {
            if let Err(e) = timer.next(every).await {
                log::warn!("clock: {e}");
                // Never a busy loop on a timer that keeps failing.
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            if out.send(()).await.is_err() {
                return;
            }
        }
    })
}

/// The service's state stream: a tick when the minute changes.
pub fn stream() -> impl Stream<Item = ()> {
    ticks(60)
}

/// A tick at each whole second (the clock showing seconds), for as long as it is polled.
pub fn seconds() -> impl Stream<Item = ()> {
    ticks(1)
}

/// One item when the wall clock reaches `at` (milliseconds since 1970), then the end: a
/// timer's or an alarm's time. A timerfd on CLOCK_REALTIME at an absolute time, as systemd's
/// calendar timers wait: the time asleep counts (a monotonic sleep stops while the machine
/// sleeps, so an alarm due during sleep rang that much later after waking), and a change of
/// the clock wakes it to look again. A time already past answers at once.
pub fn wall_at(at: u64) -> impl Stream<Item = ()> {
    crate::stream::channel(1, async move |mut out| {
        let timer = match WallTimer::new() {
            Ok(t) => t,
            Err(e) => {
                log::warn!("clock: no wall-clock timer: {e}");
                return;
            }
        };
        loop {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            if now >= at {
                let _ = out.send(()).await;
                return;
            }
            let when = libc::timespec {
                tv_sec: (at / 1000) as libc::time_t,
                tv_nsec: ((at % 1000) * 1_000_000) as libc::c_long,
            };
            // Expired, or woken by a change of the clock: either way, look again.
            if let Err(e) = timer.until(when).await {
                log::warn!("clock: {e}");
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    #[tokio::test]
    async fn wakes_at_the_next_whole_second() {
        let t = super::WallTimer::new().unwrap();
        t.next(1).await.unwrap();
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        assert!(ns < 50_000_000, "{ns} ns past the second");
    }

    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    }

    #[tokio::test]
    async fn the_wall_clock_wake_comes_at_its_time_once() {
        let at = now() + 60;
        let mut s = Box::pin(super::wall_at(at));
        assert_eq!(s.next().await, Some(()));
        assert!(now() >= at, "not before its time");
        assert_eq!(s.next().await, None, "then nothing");
        // A time gone by answers at once.
        let mut s = Box::pin(super::wall_at(now() - 5_000));
        assert_eq!(s.next().await, Some(()));
    }
}
