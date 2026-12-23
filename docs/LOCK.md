# kestrel's lock screen (`kestrel lock`)

Status (2026-11-23): **in daily use** as the session's lock screen. Passed every rig step below
(keys, wrong password, Caps Lock line, unlock, kill -9 while locked stays locked, a second lock
refused, an output added and removed while locked); hypridle's `lock_cmd` is `kestrel lock`
(Super+L, idle and sleep all go through it). hyprlock stays installed as the TTY recovery below.

## What it is

A process of its own (`src/lock/`), like the prompt process: the shell crashing, freezing or
restarting has no effect on it, and it shares nothing with the shell but the colour seed in
state.toml and the wallpaper's file (both read only).

| Part | File | Does |
|---|---|---|
| Process | `src/lock/mod.rs` | asks for the lock, one lock surface per output, keys, clock, look, unlock and exit |
| State | `src/lock/state.rs` | typed input, attempts, the message shown, when it may unlock. Pure, unit tested |
| Password | `src/lock/secret.rs` | one fixed 511-byte buffer, never reallocated, wiped on clear, submit and drop |
| PAM | `src/lock/pam.rs` | `pam_start` / `pam_authenticate` / `pam_setcred(REFRESH)` / `pam_end`, the conversation |
| Session lock | `crates/kestrel-runtime` (`task::lock_session`, `new_lock_surface`, `unlock_session`) | ext-session-lock-v1 on SCTK 0.20's `session_lock` |

### How locking works (ext-session-lock-v1)

Protocol: <https://wayland.app/protocols/ext-session-lock-v1>. Implemented as swaylock and
hyprlock do.

1. At start it asks the compositor for the lock, before reading anything else (the wallpaper
   comes later, off the UI thread).
2. For every output (and every output plugged in later) it makes a lock surface; the compositor
   sizes it to the output. An output that goes away loses its surface.
3. The compositor sends `locked` once every output shows a lock frame. Hyprland
   (src/managers/SessionLockManager.cpp) also sends it after 5 s if a client is slow, showing
   its own blank "lockdead" frame on outputs with nothing drawn.
4. From then on only the lock surfaces get input, until this process sends
   `unlock_and_destroy`. **If the process crashes or is killed, the session stays locked**:
   Hyprland only clears its locked state on `unlock_and_destroy` (src/protocols/SessionLock.cpp).
5. If the compositor refuses (another lock screen holds the session; Hyprland does this unless
   `misc:allow_session_lock_restore` is on) it sends `finished`: `kestrel lock` exits with an
   error and changes nothing.

Rules kept in the code, each because breaking it is a lockout or a crash of the lock:

- Unlocking needs a `pam::Accepted`, which only a successful `pam_authenticate` creates.
- Never unlock before `locked` (a protocol error). A password accepted earlier is held until
  `locked` arrives, then the session unlocks.
- Never exit before `locked`: leaving between the request and `locked` leaves Hyprland locked
  with nobody to unlock it.
- A lock surface is never committed without a buffer (Hyprland drops the client for that).
- The unlock is flushed to the compositor before the process ends.
- One `kestrel lock` per display: a second one finds the first's `flock` on
  `$XDG_RUNTIME_DIR/kestrel-lock-<display>.lock` and exits at once. The kernel drops the
  `flock` when the process dies, so a crash never leaves a stale lock behind.

### Input

Type the password; Enter checks it; Backspace deletes a character; Esc (or Ctrl+U, as swaylock)
clears the field. A wrong password shows "Wrong password", plus PAM's own words when it says
any (pam_faillock: "The account is locked due to 3 failed logins", "(9 minutes left to
unlock)"). The message stays until the next key, then you can try again. While a check runs,
typing waits; **Esc gives up on that check** (its answer is then ignored), so a PAM module
that never answers can never leave the screen unusable. A Caps Lock line shows while Caps Lock
is on (the compositor's own modifier state, `keyboard::Modifiers::caps_lock`).

### Look

One centred column, nothing in the corners, as macOS's and iOS's lock screens (a pick B from
a picture, 2026-11-28; the take with a status pill top right, an account picture and power
buttons bottom right read as scattered). Its cards and field are on the bar's glass (`glass`).

Its type and room are the design system's (DESIGN-SYSTEM §1.8, row B19 of the master plan):
three text sizes (`caption`, `body`, `title-l`) and the one display figure, the clock.

- At the top the date (`title-l`, "Tuesday, 15 December"), then the clock in Inter Display
  Light (`Role::Hero`, a sixth of the screen's height, tabular digits, the bar's 24h/12h
  setting). In 12 h its AM or PM follows at the date's size on the digits' baseline, as
  Windows' lock sets it (at the digits' size it outweighed them).
- Close under the clock, quiet (`body`, the second ink): the weather the shell last read (its
  picture, in the user's units), Wi-Fi and the battery.
- Then the music when something plays: one quiet card in the lock's glass (cover, title over
  artist, previous, play/pause and next as the kit's ghost buttons; no accent block, no wash
  of the cover's colour), and what came in while locked, a card each.
- Near the bottom the password field: the kit's field (a tonal box with a control's corners,
  not a pill) on the lock's glass, 48 px tall (a pick). A dot per character; the sent dots
  stay, dimmed, while the password is checked; the placeholder and the dots in one place; a
  wrong password turns its edge `bad`; Enter as a tonal button that sends it, as the key does.
  One line under it for what went wrong (in ink: the edge is its mark), else "Caps Lock is
  on" (fixed height: nothing moves).
- No account picture, keyboard layout or power buttons: one user, one layout; the machine
  sleeps by its lid and keys.

The wallpaper shows sharp (the shell's screen-sized copy), shaded only behind the clock and
under the field. The first frame waits for the wallpaper (at most `HOLD`); the words are in
it, at their place. Nothing on the lock moves (a call 2026-12-14: no motion anywhere).

### A live wallpaper plays on under the lock (`src/lock/live.rs`)

As macOS plays its aerial behind its lock screen:

- The lock asks the shell where its clip is (`kestrel wallpaper position`, at most 150 ms) and
  opens it there as a *running start* (`kestrel_video::Options::running_since`): the clip runs
  on from the moment its place was read, and the first picture shown is the one due when the
  decoder has caught up. A video can only start at a key picture (8.3 s apart in a typical 4K
  H.264 wallpaper), so reaching the desktop's place means decoding up to several seconds of
  pictures; on the way the player leaves out H.264 pictures no other refers to
  (`nal_ref_idc` 0: about half) and waits for none of the rest (journal and rig 2026-12-04:
  ~1 s down to 150-450 ms). A fixed allowance ("a little ahead") put the lock a second behind.
  The first frame waits for that picture (at most `HOLD_LIVE`, 800 ms; then the still, which
  gives way to the clip). HEVC is decoded whole on the way (a sub-layer non-reference picture
  may still be referred to by a higher sub-layer).
- The lock's words and shade are on the playing picture from its first frame.
- The clip is drawn by the shell's live wallpaper renderer (`kestrel_scene::live`) on a
  subsurface placed under each lock surface (`kestrel_runtime::hand_over_below`); the lock's
  words stay on the lock surface, which keeps the keyboard and pointer.
- Hyprland repaints a lock screen only for the lock surface's own damage (its
  `SessionLockManager` damages the monitor on the lock surface's commit; a subsurface's commits
  and commits with no damage repaint nothing): each picture is followed by a commit of the
  lock surface with one pixel of damage (`Client::toucher`), or the clip would show only when
  the clock changed (measured: bursts every ~3 s; with it, 347 of 348 frames 16 ms apart).
- On the first key typed (or at Enter, if not within `live::HANDED_FOR`), the shell is told
  where the lock's clip is (`kestrel wallpaper from SECONDS`); it opens its clip there as a
  running start and plays it on under the lock, in step, for `HANDED_FOR` (its "locked" hold
  waits meanwhile), answering once its picture is on screen. Told only at Enter, an accepted
  password sat 0.5-0.9 s on the dots for the shell's catch-up; now it waits for nothing (an
  accepted password still waits for an answer under way, at most `live::HAND_BACK`, 800 ms).
- Every lock covers the screen in its first frame (~50-100 ms after it is asked) with the
  desktop's own picture of that moment: the shell reads each wallpaper surface's next frame
  back (`kestrel wallpaper frame`, files in $XDG_RUNTIME_DIR, removed once read), and the
  lock draws it with the shade and the words, all in one frame; the clip, opened as a
  running start from the same moment, takes over behind it once in step. Before (2026-12-04): waiting for the clip, the lock came
  0.2-0.5 s after Super+L ("dead"); a dark veil over the session while waiting read as a
  black flash; the words faded and glided in after the picture ("late"). A held clip is read
  back too (its renderer draws its held picture once for it); with no clip open (its decoder
  freed) the answer is the place alone and the lock shows the still.
- Held where it is seen, the lock plays nothing: on battery with `[live] pause` holding for
  it (the lock's own power reading, also while locked: unplugged mid-lock, the clip and its
  clock hold; plugged back, it plays on), or when the shell answers "held" (paused by hand,
  game mode). The desktop's held picture is then the lock's wallpaper. Before (audit
  2026-12-03, finding 9) a lock on battery decoded the 4K clip for as long as it stayed locked.
- Unlock is one cut to the session, its wallpaper already on the lock's picture.
- Known, Hyprland's (source v0.57.2, `Pass.cpp`/`Renderer.cpp`): blur with `new_optimizations`
  uses a pre-blurred background that is not computed while the lock covers the windows, so a
  translucent window (kitty at 42 %) shows unblurred under an arriving lock's veil. Not
  reachable from a client.
- The idle manager (kestrel-idle) is not restarted by `make install` (it would drop apps'
  inhibitors): a change to what it asks of the lock takes effect on its next start.
- Seeing it: the rig records the transition (`wf-recorder -o KRIG`, frames tiled by ffmpeg:
  skill `kestrel-rig`); a rig lock needs a devtools build (else real PAM checks the typed
  "kestrel") and must be unlocked, not killed.
- What came in while locked shows under the music (a pick A, 2026-12-04): a glass card each,
  newest first (icon, title, a line, how long ago), three at most, then "N more". Read from
  the history file the shell saves on every change (`history::list`), again when its time
  changes (a stat a second); nothing new is exposed to other processes.
- The decoder runs in the lock process: a driver crash there ends the lock process, and the
  compositor keeps the session locked (`kestrel lock` again recovers it).

### Screens off under the lock (audit B20, 2026-12-15)

Nothing commits or spins once the compositor stops sending frame callbacks (wayle#359: a
shell and Hyprland at one core with the screens off under a lock). Read from the code:

- A live wallpaper's thread (`kestrel_scene::live`, the lock's and the desktop's alike, the
  desktop's set up by `render/live.rs`) draws its next picture only after the last one's frame
  callback, with no "draw anyway" timeout; it draws once without one only when what it shows
  changes. Its swaps never block (swap interval 0). The lock surface is touched after each of
  its pictures (`live::View::above`), so that is paced by the same callbacks.
- The lock's render threads draw only when the view changed (the clock, once a minute; a key)
  and wait at most `FRAME_WAIT` (1 s) for a callback, then draw anyway: at most a frame a
  second, only while something changes.
- The lock's one-second tick rebuilds the view (only differences reach the render thread) and
  stats the notification history.

Measured in the rig (headless output, a shader wallpaper live under the lock, a recorder asking
for frames), with the output's DPMS off: the lock process 1 tick in 10 s, the nested Hyprland 0,
the rig shell 1. Not measured: a real panel switched off under a real lock (the development machine only).

### Never blocking; nothing outside on the password's path

- PAM runs on a blocking thread (`tokio::task::spawn_blocking`): pam_unix waits about 2 s after
  a wrong password (its fail delay).
- The wallpaper is read on another blocking thread; a live wallpaper's clip is opened on a
  third, and its pictures are drawn by a thread of their own.
- The status line and the music come from the shell's own readers (UPower, NetworkManager,
  MPRIS; covers decoded off the UI thread), all in the background: each may fail, stall or vanish without touching the password, which needs
  only the compositor and PAM.
- The clock ticks once a second; a surface is redrawn only when something visible changed
  (`redraw_key`: once a minute when idle).
- Before locking it reads two small files (config, state.toml) and the password database
  entry, the same as the prompt process at start.
- No network: nothing on the password's path but the compositor, PAM and those files. (PAM's modules are the
  system's own.)

### The password in memory

- Kept in `Secret`: a buffer whose 511 bytes (Linux-PAM's `PAM_MAX_RESP_SIZE` less the NUL)
  are reserved once, so it is never reallocated (a reallocation would leave a copy behind).
  Deleting a character wipes its bytes; Enter moves the password into the check and wipes the
  field; the check's copy is wiped when it drops (`zeroize`).
- PAM gets one `calloc`'d copy, which Linux-PAM overwrites before freeing (`_pam_drop_reply`).
  The conversation answers the first password prompt once; any later prompt is refused, so a
  module that asks again cannot loop (swaylock guards the same way for pam_systemd_home).
- Never logged: `Secret`, the key messages and the lock state all print as `..`.
- Not covered (known): the compositor and libxkbcommon see every key; the runtime's key
  event carries the character briefly (a small inline string, not wiped). The password's own
  page is `mlock`ed (`secret.rs`, as swaylock's `password-buffer.c`), so it is never swapped
  out; the rest of the process is not (a key event's copy could be).

## PAM service

`kestrel lock` uses the existing **`login`** service. No file is created or needed.

- hyprlock's own `/etc/pam.d/hyprlock` (from its package) is the single line
  `auth include login`; swaylock's is the same. So `login` is exactly their check.
- A service name with no file in /etc/pam.d falls back to `/etc/pam.d/other`, which on Arch is
  `pam_deny`: **a lock that can never be unlocked**. That is why it is not a new name.
- Calls: `pam_authenticate`, then on success `pam_setcred(PAM_REFRESH_CRED)` (as swaylock). No
  `pam_acct_mgmt` (neither swaylock nor hyprlock calls it), no session.
- pam_faillock (in Arch's system-auth), with its default faillock.conf: after 3 wrong passwords in 15 minutes the account is refused
  for 10 minutes, **everywhere** (sudo, TTY login too). PAM's message is shown. This is the same
  for hyprlock today. From root, `faillock --user <name> --reset` clears it.

A dedicated service, if you ever want one (say, to add pam_fprintd only for the lock):
create `/etc/pam.d/kestrel-lock` containing

```
auth include login
```

(root-owned, 0644), then change `pam::SERVICE` to `"kestrel-lock"` in the same commit. The
file must exist before a build using that name is installed. Not done: it is a change to
/etc/pam.d, your call.

## Testing it safely (nested rig only)

Everything below locks **only the nested test compositor**. Never run `kestrel lock` on the
desktop until all of it passes. If anything goes wrong, `tools/rig/rig.sh stop` ends the
nested compositor and the lock with it; the real desktop is never locked.

1. Build with the test tools: `cargo build --release --features devtools`. In this build the
   rig's lock takes the password **`kestrel`** instead of PAM (`KESTREL_PREVIEW=lock`), so no
   real password is typed and no failure counts against the account.
2. `tools/rig/rig.sh start` (if not up), then `tools/rig/rig.sh lock`. It refuses if there is
   no nested display, or if the display it found is the desktop's. Log: `~/.cache/kestrel-rig/lock.log`
   (expect "session locked").
3. Look: `tools/rig/rig.sh shot /tmp/lock.png`. The rig's HOME has no wallpaper set, so the
   background is plain `base`; set `wallpaper = "…"` in `~/.cache/kestrel-rig/home/.config/kestrel/config.toml` to see it (a clip to see it play on).
4. Keys (the rig's virtual keyboard; if Hyprland does not pass virtual keys to a lock surface,
   show the rig with `hyprctl dispatch togglespecialworkspace rig` and type on the
   keyboard into it):
   - `rig.sh type abc`, shot: three dots. `rig.sh type -k BackSpace`: two. `-k Escape`: none.
   - `rig.sh type wrong`, `-k Return`: "Checking…", then "Wrong password" (red edge). Type
     again: the message goes.
   - `-k Caps_Lock`: the Caps Lock line appears; again: it goes.
   - `rig.sh type kestrel`, `-k Return`: the lock ends, the process exits (log: "unlocked"),
     the rig's desktop is back.
5. Crash while locked: `rig.sh lock`, then `kill -9 $(cat ~/.cache/kestrel-rig/lock.pid)`. The
   rig must stay locked (Hyprland's blank lockdead screen). Then `rig.sh lock` again: the rig's
   config has `allow_session_lock_restore = true`, so the new lock takes over; unlock with
   `kestrel`.
6. A second lock: with one running, `rig.sh lock` again: the second exits at once ("a lock
   screen is already running"); the first keeps working.
7. Outputs: while locked, `rig.sh hypr output create headless KRIG2`: a lock surface appears on
   it (shot both). `rig.sh hypr output remove KRIG2`: no error in lock.log.
8. Timing: `KESTREL_TRACE=1 tools/rig/rig.sh lock`: the trace shows "session lock requested",
   the first "present" of each lock surface and "session locked"; time between them.
9. Real PAM, once the above passes, and only then: `KESTREL_LOCK_PAM=1 tools/rig/rig.sh lock`
   (or a build without devtools). **Every wrong password counts towards pam_faillock's 3**
   (a 10-minute lockout of your account everywhere), so type it right, once.

## How hypridle would start it

(kestrel's own idle manager, `kestrel idle`, replaces hypridle once switched to: it starts the
lock as the transient unit `kestrel-lock.service` on logind's `Lock`, holds sleep until the
lock shows and sets `LockedHint`; docs/IDLE.md.)

Not changed: hypridle's config is yours. When you decide to switch, in
`~/.config/hypr/hypridle.conf`:

```
general {
    lock_cmd = kestrel lock                 # was: pidof hyprlock || hyprlock
    before_sleep_cmd = loginctl lock-session
    after_sleep_cmd = hyprctl dispatch dpms on
}
```

- `loginctl lock-session` (what the power menu's Lock and the `before_sleep_cmd` do) makes
  logind emit `Lock`; hypridle answers by running `lock_cmd`. No `pidof` check is needed:
  `kestrel lock` is single-instance by itself (the `flock` above), and `pidof kestrel` would
  match the shell.
- Before sleep, hypridle holds logind's sleep delay inhibitor while `before_sleep_cmd` runs;
  the lock asks for the session lock first thing, before reading any file.
- Before relying on it, set `misc:allow_session_lock_restore = true` in your Hyprland config
  (the Lua config's `misc` table), so that if `kestrel lock` ever crashes, a new lock screen
  (kestrel's or hyprlock) can be started from a TTY to take over: Ctrl+Alt+F3, log in, then
  `WAYLAND_DISPLAY=wayland-1 XDG_RUNTIME_DIR=/run/user/$(id -u) hyprlock` (the display name as
  `ls /run/user/$(id -u)` shows). Without that option the only way out of a dead lock is
  ending the Hyprland session. Keep hyprlock installed as that recovery.

## Not done / open

- Never run on a compositor yet: everything above "Testing" is code and unit tests only.
- No avatar (optional; would read `~/.face` or AccountsService's icon).
- No fingerprint (pam_fprintd would need its own PAM service and a conversation that waits for
  a finger while also taking a password, as hyprlock's fingerprint path does).
- The clock ticks every second (redraws only once a minute); a timer aligned to the minute
  would wake less, but monotonic timers stop during suspend, so it would show the old time
  after resume.
- The greeter (replacing ly, Phase 14's other half) is not started.
