# kestrel's idle manager (`kestrel idle`)

Status (checked 2026-12-14): **the idle manager on the desktop.** kestrel-idle.service is active
and hypridle.service inactive (`systemctl --user is-active`); this line said "not switched to"
until then.

## What it is

A process of its own (`src/idle/`), run by `kestrel-idle.service`, that replaces hypridle. Its
own process because the lock and suspend triggers must never die with the shell: COSMIC runs
`cosmic-idle` as its own daemon, KDE keeps idle in PowerDevil outside plasmashell.

| Part | File | Does |
|---|---|---|
| Decisions | `src/idle/machine.rs` | pure state machine: timers, inhibitors, power source, lock, sleep. Unit tested |
| Process | `src/idle/mod.rs` | feeds the machine, carries out its actions, serves `dev.kestrel.Idle`, the CLI, Settings' helpers |
| Compositor | `crates/kestrel-services/src/idle_notify.rs` | ext-idle-notify-v1 timers, hyprland-lock-notify-v1 |
| ScreenSaver | `crates/kestrel-services/src/screensaver.rs` | `org.freedesktop.ScreenSaver`, inhibitors by caller |
| logind | `crates/kestrel-services/src/logind.rs` | `Lock`/`Unlock`, `PrepareForSleep`, idle block inhibitors, sleep delay lock, `LockedHint` |
| Unit | `packaging/arch/kestrel-idle.service` | `Restart=always`, `Type=dbus`, never touched by `make install` |

### How it decides (`machine.rs`)

- **One compositor idle timer per step** (dim, lock, screen off, suspend), each made with
  ext-idle-notify-v1's `get_idle_notification`: the request that **honours Wayland idle
  inhibitors** (a video player's, a game's). Version 2's `get_input_idle_notification` ignores
  them and is not used. This is cosmic-idle's design (`src/main.rs`, `recreate_notifications`).
- **Inhibited: no timers at all.** While anything holds idle off (an app through
  org.freedesktop.ScreenSaver, a logind idle block inhibitor such as `systemd-inhibit
  --what=idle`, or Caffeine) every timer is ended, so nothing wakes; when the last one goes,
  they are made again and count from then. What a step did (dim, screens off) is undone when its
  timer goes, as the compositor sends no `resumed` for a timer that no longer exists.
- **Power source.** `[idle.on_battery]` times replace the plugged-in ones on battery (UPower's
  `OnBattery`). Only a timer whose time changes is made again. KDE PowerDevil's per-source
  profiles; DMS's `acLockTimeout` / `batteryLockTimeout`.
- **Dim before the lock** (off by default): `dim` seconds before the lock the backlight goes
  down to 30 % of its brightness at once (no transitions, an order 2026-12-14; KDE's 30 %,
  `daemon/actions/bundled/dimdisplay.cpp`), through the shell's brightness path (logind
  `SetBrightness`, `services::power::set_brightness`); any input puts it back at once. Screens
  without a backlight (an external monitor) are not dimmed.
- **Lock.** The lock timer asks logind to lock the session (`Session.Lock`, what `loginctl
  lock-session` does); logind's `Lock` signal then starts the lock screen. So every lock (idle,
  the power menu, `loginctl lock-session`, ScreenSaver's `Lock`) takes the same path, as with
  hypridle's `lock_cmd`. The lock screen is started as a **transient unit of its own**
  (`kestrel-lock.service`, `systemd-run --user` style, no restart), never as this process's child:
  a restart of `kestrel-idle.service` kills its children, and a lock screen killed while locked
  leaves the session locked with nothing to type into. A second request while one runs is
  refused by systemd (the unit exists) and by `kestrel lock` itself (its `flock`).
- **Lock before sleep** = hypridle's `inhibit_sleep = 3`: while unlocked, a logind sleep
  **delay** lock is held. On `PrepareForSleep(true)` the lock screen starts at once; the delay
  lock is let go when the compositor reports the session locked (hyprland-lock-notify-v1
  `locked`, sent once every output shows the lock), so the desktop never shows on resume before
  the lock. logind waits at most `InhibitDelayMaxSec` (5 s) either way. On waking: screens on
  (hypridle's `after_sleep_cmd`), every timer counted again from then (otherwise a machine woken
  with no input would never sleep again: its suspend timer had already run out), and the delay
  lock taken again if unlocked.
- **Screens off / on**: Hyprland's `hl.dsp.dpms({ action = "disable" | "enable" })` dispatcher
  over its socket, the same lines the user's hypridle.conf runs.
- **Suspend**: logind `Suspend`.
- **LockedHint**: set from the compositor's lock state (hyprland-lock-notify-v1), whoever the
  locker is (kestrel lock, or hyprlock from a TTY), as GNOME's and KDE's lockers do. It lives
  here rather than in `kestrel lock` so it is right even when the locker crashes or is another
  program, and so the lock's password path stays the compositor and PAM alone.

### org.freedesktop.ScreenSaver

Owned on the session bus at `/org/freedesktop/ScreenSaver` and `/ScreenSaver` (hypridle and
KDE serve both): `Inhibit(app, reason) → cookie`, `UnInhibit(cookie)`,
`SimulateUserActivity()` (every timer counts from now), `Lock()`, `GetActive()`,
`SetActive(true)` (locks; false is refused, only the password unlocks), `GetActiveTime()`,
signal `ActiveChanged`. Each inhibitor is kept with the caller's bus name; when that name leaves
the bus (the app quit or crashed without `UnInhibit`) all its inhibitors go
(`NameOwnerChanged`), as hypridle, KDE and DMS do. Chromium uses this interface directly;
Firefox and GTK apps go through the portal's Inhibit, which kestrel's portal backend
(`services::inhibit`, in the shell) forwards here under the app's id and reason (or
xdg-desktop-portal-gtk, where portals.conf does not route Inhibit to kestrel). The portal's
suspend and logout flags become logind block locks ("sleep", "shutdown") under the app's id, and
its idle inhibitors are taken again from a new owner of this name (a restart of kestrel idle,
the cutover from hypridle). A restart of the shell drops them (apps do not ask again).

### dev.kestrel.Idle (its own API) and the CLI

| | |
|---|---|
| `SetCaffeine(b)`, property `Caffeine` (emits change) | Caffeine, kept in `~/.local/state/kestrel/caffeine` (so it outlives restarts and logins) |
| `Status() → s` | what `kestrel idle status` prints |

- `kestrel idle status`: locked or not, power source, what will happen when (`lock at 30 min,
  screen off at 45 min, …` or "nothing (held off)"), lock before sleep, and what holds idle
  off (each app and its reason, a logind inhibitor, Caffeine).
- `kestrel idle inhibit [on|off|toggle]`: Caffeine (toggle by default).

The shell's Caffeine switch talks to it directly over D-Bus (`services::toggles::set_caffeine`)
and shows what it holds (`services::idle::caffeine`, so a change from the CLI shows too). It is
the only thing that holds Caffeine: while kestrel idle is not running the switch shows off, and
turning it on is an error said on the island.

Settings' idle times and "Lock when the laptop sleeps" write config.toml's `[idle]` (kestrel idle
applies them at once). Settings edits the plugged-in times; `[idle.on_battery]` is set in the
file.

## Configuration (`~/.config/kestrel/config.toml`)

Every key is optional; the defaults are your hypridle.conf as it is today, with no dim, so the
switch changes nothing you would notice.

```toml
[idle]
lock = 1800              # seconds without input; 0 = never      (hypridle: 1800)
screen_off = 2700        #                                        (hypridle: 2700)
suspend = 5400           #                                        (hypridle: 5400)
dim = 0                  # seconds before the lock to dim to 30 %; 0 = no dim
lock_before_sleep = true # (hypridle: before_sleep_cmd = loginctl lock-session, inhibit_sleep = 3)

[idle.on_battery]        # any time set here replaces the one above on battery
# lock = 600
# screen_off = 900
# suspend = 1800
# dim = 30
```

A change applies when the file is saved (no restart). A mistake in the file keeps the running
settings.

## Cutover (your OK first; nothing below has been done)

Two idle managers must never run together (both would lock and suspend). `kestrel idle`
refuses to start while hypridle runs in the session or holds org.freedesktop.ScreenSaver (it
exits with status 3, which the unit does not restart).

1. Install a build with this in it (`make install`). It installs `kestrel-idle.service` but
   neither starts nor enables it.
2. Stop this session's hypridle, by the pid that owns the session bus's ScreenSaver name (a
   name match could hit a nested test compositor's copy):
   `busctl --user status org.freedesktop.ScreenSaver | grep -E '^(PID|Comm)='` (Comm=hypridle),
   then `kill <that PID>`. It is Hyprland's child and stays gone until the next login.
3. Start and enable kestrel idle:
   `systemctl --user enable --now kestrel-idle`
   Check: `systemctl --user status kestrel-idle` (active), `kestrel idle status`,
   `busctl --user status org.freedesktop.ScreenSaver | grep Comm` (kestrel),
   `systemd-inhibit --list` (a `kestrel` sleep **delay** lock).
4. Remove the line that starts hypridle at login, in `~/.config/hypr/conf/execs.lua`:
   ```lua
   -- An enabled hypridle.service starts with hyprland-session.target; never run two.
   hl.exec_cmd("systemctl --user -q is-enabled hypridle.service || hypridle")
   ```
   (both lines). `hypridle.service` is already disabled; leave it so.
5. Optional, once happy: `~/.config/hypr/hypridle.conf` is no longer read (keep it until you
   are sure; Settings no longer writes it once kestrel idle runs). hypridle can be uninstalled
   later (`pacman -Qi hypridle` first).
6. Caffeine starts off after the switch (its state now lives in kestrel idle); turn it on again
   if you want it.
7. Register `kestrel-idle.service` (and the transient `kestrel-lock.service`) in
   `~/.config/system-layout.md`.

Check after the switch, safely:
- `loginctl lock-session` → the lock screen shows; `loginctl show-session $XDG_SESSION_ID -p
  LockedHint` says `yes` while locked, `no` after the password.
- `kestrel idle inhibit on` → `kestrel idle status` says "held off by: Caffeine", the bar's
  Caffeine shows on.
- A video playing in Chromium → `kestrel idle status` lists it.

Back to hypridle at any time: `systemctl --user disable --now kestrel-idle`, put the
`execs.lua` lines back, run `hypridle &` (or log in again).

After later updates: `make install` leaves the running kestrel idle on the old build (on
purpose: a restart drops the apps' screensaver inhibitors, which they do not take again until
their next video). `systemctl --user restart kestrel-idle` runs the new one.

## Not done / open

- **Never run against a compositor.** Only the pure parts are tested (machine, inhibitor table,
  config, logind's block list). The Wayland, D-Bus, logind and systemd paths compile but are
  unverified; run them in the nested rig before the cutover (`kestrel idle` with the rig's
  `WAYLAND_DISPLAY`; logind and the system bus are the real machine's, so suspend is real).
- `kestrel lock` started as a transient unit: its PAM `login` check from a user unit (rather
  than as Hyprland's grandchild) is expected to work the same (pam_unix's helper) but is untested.
- `loginctl unlock-session` (logind `Unlock`) does not end the lock screen: only the password
  does. hypridle's config had no `unlock_cmd` either, so nothing changes. GNOME honours it; ask
  before adding (it would be a path to unlock without the password, for root).
- No "no idle while audio plays" (Caelestia's `inhibitWhenAudio`); browsers already inhibit
  through ScreenSaver while a video plays.
- The dim only covers the built-in backlight, not DDC monitors or software dimming.
- If the charger is plugged in or out while dimmed, the shell's per-source brightness may save
  the dimmed value (the dim is undone a moment later, as the timers are made again).
- No watchdog ping (`WatchdogSec`) yet: a hang would go unnoticed (a crash restarts it).
- A "what keeps it awake" view in the shell (NATIVE-GAPS B.2 #3) builds on this and is not
  done (`kestrel idle status` lists the apps). The portal's Inhibit is built, untested against
  real apps, and needs `org.freedesktop.impl.portal.Inhibit = kestrel;gtk` in
  hyprland-portals.conf.
