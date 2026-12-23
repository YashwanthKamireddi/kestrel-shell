# Customising kestrel

Most of this can be done from Settings; this is for doing it by hand, scripting it, or
extending kestrel. A few keys have no row in Settings and are set here only: design and
developer knobs, and things set once (`frame`, `gpu`, `[live] pause` and `fps`, `[look]
radius`, `icons` and `mono_size`, most of `[hyprland]`), each marked *by hand* below. Settings
keeps to what is changed often enough to need a place (the QA audit of 2026-12-15 cut it from 302
rows to about 215). Files live in `~/.config/kestrel/`. Saving any of them applies at once.

## config.toml

The one source of truth for every choice made in Settings (Settings writes it; editing it by
hand is the same as using Settings). Copying it to another machine is the export.

Settings writes only real choices: a key set back to its default goes from the file (so a later
change of the default reaches it), and every table left empty goes with the write, unless a
comment sits on it. Keys and tables like that already in the file stay until Settings next
writes it; nothing rewrites the file on its own.

Its JSON Schema is installed at `/usr/share/kestrel/config.schema.json` (`kestrel config schema`
prints it): every key with its description and default. An editor with a TOML language server
(Taplo, or one built on it) completes and checks keys as they are typed when the file's first
line names it, as a config.toml made by Settings does:

```toml
#:schema /usr/share/kestrel/config.schema.json
```

A wrong value (`style = "pils"`) is said with its line in one notification, "Config partly
applied": that key keeps the value it last had (an array, such as `[[snippets]]` or `left`, as a
whole), and everything else in the save applies. A file that is not TOML at all applies nothing
until it is fixed.

Keys kestrel does not know are allowed at the top (a newer kestrel's file still reads in an
older one) and said once in the journal; inside a known table the schema marks them.

`kestrel config check [file]` checks config.toml (or another file, before copying it in)
without the shell: every mistake on standard error, each with its line, and exit status 1 when
there is one; keys kestrel does not know are listed too but are no mistake. A clean file prints
`config.toml: no mistakes`. It needs no running shell (it is not a socket command).

| Table / key | What |
|---|---|
| `wallpaper`, `wallpaper_dir` | the wallpaper and the folder the picker shows (everything in it kestrel can set: pictures, clips, GIFs, shaders); a video (MP4, MOV, MKV, WebM), an animated GIF (both told by their first bytes) or a Shadertoy shader (`.frag`, `.glsl`) is a live wallpaper (docs/LIVE-WALLPAPER.md). A wallpaper file that is not there (deleted, on a drive not mounted) leaves the last wallpaper on screen and says so |
| `wallpaper_every` | minutes until the wallpaper changes to the next one in `wallpaper_dir` (its order, round again from the first; counted again from any wallpaper set); `0`, the default: never. Settings › Appearance › Change wallpaper |
| `[live]` | *by hand*: live wallpapers: `pause` (when it holds still, its last picture on screen: any of `"fullscreen"`, `"maximized"`, `"battery"`, `"locked"`, `"game"`; default all but `"maximized"`), `fps` (pictures per second at most; `0`, the default: the clip's own, shaders 30), `release_after` (seconds held on every screen before the decoder and its buffers are freed, to go on from the same picture when it plays again; default 30, `0` never), `render_node` (`"auto"`: the first `/dev/dri/renderD*`) |
| `material` | `"black"` or `"frosted"` |
| `accent` | absent: the wallpaper's own colour; `"wallpaper:N"`: its Nth colour (1-4, as Settings › Appearance offers them, following the wallpaper); `"#rrggbb"`: any colour |
| `theme_apps` | write kestrel's colours into GTK, Qt, kitty, hyprlock, starship, btop, Discord (Vesktop), Neovim (`colorscheme kestrel`) and lazygit; apps on the terminal's sixteen colours (fish, git) follow kitty |
| `workspaces` | how many workspace slots the bar shows |
| `editor` | `$EDITOR` / `$VISUAL` for the session |
| `weather_city`, `weather_units` | `"celsius"` / `"fahrenheit"` |
| `night_light_temperature`, `night_light_schedule` | kelvin (1000 to 20000); sunset to sunrise. Held by `kestrel tint` (kestrel-tint.service) as Hyprland's colour matrix; Hyprland's `render:ctm_animation` decides whether a change fades |
| `cursor_size` | pointer size |
| `gpu` | *by hand*: draw on the GPU (default `true`); `false` draws on the CPU |
| `[frame]` | *by hand*: the screen frame round the full bar: `thickness` (px, default 4; `0` none), `radius` (px, the screen's corners inside it, default 20) |
| `[bar]` | `style` (`"full"` / `"bubbles"`), `left`, `center`, `right` (module ids in order), `groups` (bubble style: modules that share a bubble), `visualiser`, `battery_percent` |
| `[bar.screens."NAME"]` | One screen's own `left`, `center`, `right`, by its name as `hyprctl monitors` gives it ("DP-1"): each given takes the place of `[bar]`'s on that screen, each left out is `[bar]`'s. `[bar.screens."DP-1"] right = ["battery", "power"]` |
| `[clock]` | `format` (`"24h"` / `"12h"`), `date`, `seconds`, `week_starts_sunday` |
| `[sound]` | `step`, `max` (volume keys), `alerts` (alert volume %), `feedback`, `screenshot` |
| `[notifications]` | `muted`, `quiet`, `silent` (app lists), `sound`, `banner` (seconds), `through` (apps let through Do not disturb and a focus session by name; kestrel's own urgent ones and an agent waiting on approval always come: the sender's urgency never decides), `quiet_while_sharing` (default `true`: while the screen is shared, recorded or mirrored, banners wait in the list without a sound; urgent ones still show), `health` (default `true`: a notice when `/` or the home folder is nearly full, by GNOME's rule of at most 5 % and 1 GB free, when one of your systemd user units fails (units already failed when kestrel starts are not told), and once a boot when a package upgrade replaced the running kernel (its modules in `/usr/lib/modules/$(uname -r)` gone), with Restart opening the power menu with Restart asking) (no pop-up kinds to turn off: only a key whose result shows nowhere else pops up, the volume, brightness, the microphone, Caps and Num Lock and the layout; `pop_ups_off` is removed from the file) |
| `[power]` | power by source (Settings › Power): `plugged_in`, `on_battery` (the power mode set when the charger is plugged in or out: `"power-saver"` / `"balanced"` / `"performance"`; default `"performance"` / `"balanced"`), `plugged_in_brightness`, `on_battery_brightness` (percent; absent: brightness is left alone), `saver_at` (percent: power saver turns on by itself on battery at this charge, off again with the charger; `0`, the default: never). Only a change of source (or the charge crossing `saver_at`) acts; whatever was in use on the source being left is kept here for it |
| `[screentime]` | break reminders (Settings › Privacy › Screen time): `break_after_minutes` (minutes of use without a break before the island says "Time for a break" with Snooze 10 min and Done; unanswered it asks again ten minutes later; `0`, the default: off; the switch sets 50), `break_minutes` (default 5: a pause this long, away from the computer or with it asleep, is the break and the count starts again). Nothing shows during game mode, while the screen is shared or recorded, or while a fullscreen window plays a video; it waits until that ends |
| `[look]` | `font`, `font_size` (both fonts' size: Settings › Appearance › Size), `mono`, `cursor`; *by hand*: `mono_size` (the monospace font's own size; unset, `font_size`), `icons` (the icon theme GTK and Qt apps use; kestrel's own surfaces look icons up in hicolor, Adwaita and breeze whatever it says), `radius` (below) |
| `[hyprland]` | any Hyprland option, nested as `hl.config` nests it (written to `hypr/conf/settings.lua`); open: kestrel does not check Hyprland's option names, Hyprland does. Settings offers the everyday ones (keyboard, mouse and touchpad, gaps, rounding, focus, zoom, colour filters); the rest are *by hand* (borders, blur, shadows, dimming, snapping, swipe tuning, Num Lock at start). Window animations are not offered: kestrel keeps them off |
| `[[window_rules]]` | `class` (needed), `float`, `size` (`"small"`/`"medium"`/`"large"`), `center`, `workspace`, `opacity`, `pin` |
| `[[devices]]` | `name` (needed), `sensitivity` (per pointing device) |
| `[[shortcuts]]` | `keys` and `command` (both needed), `name` |
| `[modules.<id>]` | mouse actions added to a bar module: `right`, `middle`, `scroll_up`, `scroll_down`, each a program to run or `kestrel:<command>` (one of the Commands below, e.g. `"kestrel:toggle control"`). They fill buttons the module does not use. A `kestrel:` line that is not a command is a config mistake, reported with its line |
| `[plugins.<id>]` | `enabled`, and the plugin's own settings |
| `[agents]` | what AI agents may read through `kestrel q` and `kestrel mcp` (below): `allow_notifications` (the latest notifications' app and summary), `allow_clipboard` (the latest copied text); both default `false`; and how each kind of agent news is told, `waiting`, `failed`, `done`: `"banner"` (a banner with its own sound: window-question, dialog-error, complete), `"island"` (the island only, with the sound: a wait is its attention slot, a failure or a finished turn a flash there) or `"silent"`; defaults banner, banner, island. Also set in Settings › Coding agents and from the Desk's Agents rows' Ctrl+K menu. A waiting agent is also the island's attention slot until it is answered, and its notice is never also a row in the Desk's Notifications |

Bar module ids: `workspaces app island clock media weather airpods tray system updates
privacy network bluetooth volume battery notifications power` (docs/BAR.md says what each
does). An older `status` is read as `network bluetooth volume battery` plus the bell.

Older keys are read in today's terms by migrations (`crates/kestrel-config/src/config/migrate.rs`, dated, oldest
first): `material = "glass"` is `"frosted"`, the bar's `status` is its separate buttons, and
`[motion]` goes. They run in memory on every read; the file itself takes today's form the next
time Settings writes it, never by a rewrite of its own.

### Shape

*By hand* (no row in Settings: the design's corners are its own).

```toml
[look]
radius = 1.0     # every corner radius token times this: 0.5 half as round, 0 square
```

- `radius` scales the radius tokens (`R_PANEL` 24, `R_CARD` 12, `R_ROW` 10, `R_CONTROL` 8,
  `R_JOIN` 4). Pills stay pills, the bar's concave join (`JOIN`) and the screen frame's own
  `[frame] radius` are not scaled. Unset or 1.0 is the design as drawn.
- It applies in one place (`theme::apply`, read through the `tok::R_*` functions), on start and
  whenever config.toml is saved.
- kestrel has no motion to tune (a call 2026-12-14: every change is drawn at once); an old
  `[motion]` section is dropped (a migration, below). Apps are told
  "reduced motion: reduce" through kestrel's portal (`org.freedesktop.appearance`), so GTK 4,
  libadwaita and browsers draw without motion too.

### Snippets and the Desk's tiles

```toml
[[snippets]]
name = "addr"
text = "221B Baker Street"

[[snippets]]
name = "sig"
text = "Thanks, {argument name=who default=all},\n\nSam — {date format=\"%-d %B\"}"

[desk]
tiles = ["wifi", "bluetooth", "dnd", "caffeine", "night-light"]
```

- In the launcher, `;` and a name (or words of the text) lists the snippets; Enter types it
  into the app in front. `;sig John` puts the one named `sig` first, with "John" as its
  argument.
- Placeholders, filled in when it is pasted (shared with quicklinks below):
  - `{clipboard}`; `{selection}` (the text selected in the app in front); `{uuid}` (a new
    random one);
  - `{date}` and `{time}` (2026-12-14, 14:05), with `offset="+2d"` (`+`/`-`, a number and `y`,
    `M` months, `w`, `d`, `h`, `m` minutes or `s`; several: `"+1d -2h"`) and `format="%d %b"`
    (strftime);
  - `{argument name=who default=all}`: what is typed after the snippet's name. Several with
    different names take the words in order, the last one the rest; `"two words"` in quotes
    are one;
  - modifiers after any of them, left to right: `{clipboard | trim | upper}` (`trim`, `upper`,
    `lower`, `urlencode`, `json`).
  A `{` that starts no placeholder is text (code and JSON stay as written); a placeholder
  written wrong is reported with its line. `{selection}` is read when the snippet or link is
  used and never kept; it is refused while the session is locked or the screen shared.
- `[desk] tiles` chooses the tiles of the Desk's Quick table (Super+A, `kestrel toggle desk`)
  and their order (Settings › Desk writes it, editing the list in place); unset means every
  tile, `[]` none. The tiles: `wifi`, `bluetooth`, `dnd`, `night-light`, `caffeine`,
  `airplane`, `mic`, `warp`, `tailscale`, `game`, `present`, `effects` (the microphone with
  one, the VPNs and EasyEffects only where they are installed, Mirror screens with two
  screens). The power mode is no tile: it is the Desk's Power line, so a `power` left in
  the list is passed over. `[control]`, its name before 2026-12-15, is read as `[desk]`.

### Quicklinks

```toml
[[quicklinks]]
key = "gh"
name = "GitHub"
url = "https://github.com/search?q={query}&type=code"

[[quicklinks]]
key = "aw"
name = "Arch Wiki"
url = "https://wiki.archlinux.org"
```

- In the launcher, the key and words (`gh serde`) put that link first; Enter opens it with
  the words in place of `{query}`. The key alone opens it with nothing there. A link without
  `{query}` is a bookmark: its key alone opens it.
- Its name finds it too (`github`), as an app is found.
- `{query}` is an argument (`{query default="rust"}`); every placeholder of snippets works
  here, and every value is URL-encoded as it goes in.
- None are there unless written; `?` stays the web search.

### The Command surface's rows

```toml
[command]
fallbacks = ["web", "run", "files"]
```

(`[launcher]`, its name before 2026-12-14, is still read as `[command]`.)

- `fallbacks`: the rows offered under every search of two letters or more, in this order:
  `run` (what was typed, as a command, when its first word is a program), `web` (a web
  search), `files` (the home folder's files by name, as `/`). Unset: `["run", "web"]`; `[]`:
  none.
- Alt+1 … Alt+9 runs the row of that number, highlighted or not. A row whose thing has a
  Hyprland bind of yours (a `kestrel-msg` command, an app's program, a window dispatcher)
  shows that bind instead.
- Scopes: eight chips after All, Apps, Windows, Clipboard (`:`), Files (`/`), Agents,
  Running (`!`: the ports listened on, the containers and your processes), Settings and Emoji
  (`.`); Tab and Shift+Tab step through them. Five prefixes narrow without a chip: `=` sums,
  `;` snippets, `@` developer sources, `?` the web, `>` a command line; All answers a sum
  inline, finds a snippet or a project by name and offers the web and the command line as its
  last rows. `kestrel open command/<scope>` opens one (`command/running`; `processes`, `ports`
  and `containers` open Running), as `toggle clipboard` and `toggle emoji` do.
- What the query is comes first, with what Enter does to it (the same for a selection opened
  with `open command --selection` and a clip's Ctrl+K): `src/main.rs:42` (rustc's, ripgrep's
  `path:line:col` too) opens in `editor` at that line, looked for in the folders of the window
  in front, then your projects; a commit's hash in one of your repositories shows it on its
  forge (or `git show` in a terminal); `#123` opens that issue or pull request of the repository
  in front, `owner/repo#123` GitHub's; a link opens; `:5173` or `localhost:3000` opens in the
  browser (Ctrl+K: Show in Running); `#4c8df6` copies it (Ctrl+K: as `rgb()` or `hsl()`); an
  email address writes to it; `5 km` or `300MiB` copies it in another unit. A commit and `#123`
  need their repository, so they are read in the query only.
- Matching is on the starts of words: "vsc" finds Visual Studio Code, "ki" kitty, never a
  word's middle in an app's keywords. All leaves out developer tools (CMake and the like) and
  the apps you hid (an app's Ctrl+K: Hide from Command); the Apps chip lists every app.
- Enter does a row's default; its other actions have fixed keys, shown beside them:
  Ctrl+Enter (an app's new window, a project's terminal), Ctrl+N (a new Claude session),
  Ctrl+C (a file's path), Ctrl+O (its folder), Shift+Enter (copy a clip or an emoji without
  pasting), Ctrl+S and Ctrl+P (a clip's paste stack and pin), Ctrl+D (a clip deleted, a
  window closed, a port's program or a container stopped; on a live thing it asks first, and
  Ctrl+D again or Enter does it). Ctrl+K lists them all. Delete and Ctrl+X stay the field's.
- Shift+↓ and Shift+↑ mark windows, files, processes or clips; while rows are marked, Ctrl+K,
  a right click, the chords and the detail act on all of them with what they share: "Close 4
  windows" and "End 2 processes" (asked once for all), "Copy 3 paths", "Send 3 files to" an
  agent, "Delete 3 clips" (at once, with Undo). A new query keeps the marks it still finds;
  Esc clears them.
- With nothing typed: a selection made since it last opened, "Back to" the window a jump
  left (`kestrel back`), the paste stack, the last things done, the pinned clips; nothing
  more.
- A clip's row says the app it was copied in; its Ctrl+K goes back to that window.
- `kestrel app firefox.desktop` goes to the app's window, or starts it.

### The launcher's calculator

`=` and a sum, or the sum typed bare (it starts with a number, a bracket or a function):

- `+ - * / % ^`, brackets, `n!`; `sqrt cbrt abs sin cos tan asin acos atan ln log log2 exp
  floor ceil round` (`sqrt 2` or `sqrt(2)`); `pi` (`π`) and `e`.
- Angles are degrees (`sin 30` is 0.5; `asin 1` is 90); `rad` reads what comes before it in
  its brackets as radians: `sin(pi/2 rad)`.
- `0xFF`, `0b1010`, `0o17`; `&`, `|`, `xor`, `<<`, `>>`; `255 in hex` (`bin`, `oct`, `dec`).
  Whole numbers are exact up to 128 bits.
- `1734190000 in date` (13 digits: milliseconds), `now in unix`, `2026-12-25 10:30 in unix`.
- `base64 text`, `unbase64 …`, `urlencode text`, `urldecode …`.
- Enter copies the answer. A sum with no answer (a division by zero, a number too big, text
  that is not base64) shows no row.

### Coding agents

kestrel shows and routes the coding agents already in use; it never calls a model itself.
The sessions are tracked whatever the bar shows (the Desk, `kestrel agent next`, `kestrel q
agents`, MCP and the notices read them); put `"agents"` in a bar lane (`[bar]
left/center/right`) to see them in the bar too.

```toml
[bar]
right = ["agents", "tray", "network", "volume", "battery", "notifications"]

[agents]
projects_dir = "~/Projects"   # the default
```

- **Sessions.** Claude Code's own `<folder>/sessions/<pid>.json` files are watched with
  inotify in every Claude Code folder (each `~/.claude*` folder and `$CLAUDE_CONFIG_DIR`: one
  per login), and each session's process with a pidfd (a session leaves the bar the moment its
  process ends). A session's time is its own (its file's), and its title and activity come
  from its own folder's transcripts. A folder made later is seen when it is made. No polling.
- **Every agent in herdr.** While herdr's server runs, kestrel follows its socket's events
  (`events.subscribe`: panes coming and going, and each pane's agent state), reading
  `agent.list` again on each, so any agent herdr knows (Codex, OpenCode, Claude Code under
  another login…) is a session with its state: working, waiting (herdr's `blocked`) or done
  (`idle`, `done`). One that a Claude Code session already shows (it runs in that pane, or told
  herdr its session id) is not shown twice; kestrel's own reading of it stays, as it has times
  and more states. When herdr says events were lost, kestrel subscribes again and reads the
  list again, as herdr's API asks. With herdr not running, its socket's folder is watched until
  the socket appears.
- **Bar.** One bubble for all sessions, a circle the size of the music's: at work, Claude's
  mark in the accent over an accent halo; waiting for you, the mark plain; failed, red; all
  done, dim, gone after three minutes. With several sessions their count stands beside the
  circle (the waiting ones' while any waits). A click opens the Desk's Agents (`kestrel open
  desk/agents`; `toggle agents` too).
- **The Desk's Agents.** Each account's plan limits (5 hours and 7 days, how much is used and
  when it resets), then a row per session, the one waiting for you first and lit (Enter goes
  to it): its title (the one its terminal shows), project, state and for how long, what it
  asks or is doing now ("Bash: make install · 1m 12s", its last tool call, read from the end
  of its transcript `<folder>/projects/<project>/<session>.jsonl`), its context used, what its
  last finished turn said, and its own background agents under it (`<session>/subagents/`,
  while they work). A press goes to the session's terminal window: the window titled as the
  session (every kitty window is one process, so the process alone cannot tell them apart)
  among its parents' windows, else the window of its nearest parent; a session inside herdr
  has its pane focused through herdr's socket and then herdr's window. After that jump a
  "Back to …" row (and the island's Back, `kestrel back`) returns to where you were. Approving
  a tool call stays on the approval card.
- **Checks.** Under the sessions, each project under `projects_dir` with GitHub workflows shows
  its last GitHub Actions run (a pull request's checks among them): passed, failed or running,
  its workflow and branch, and how long ago; a press opens it in the browser. They are read as
  gh is signed in (its `hosts.yml`, or the keyring item gh keeps), only after a push (the
  repository's remote-tracking refs and HEAD's reflog are watched), then every 30 s while a
  run is under way; a failure to read says why (not signed in, refused, rate limited,
  offline). A failed run on your own branch is the island's attention item until you open
  it (Super+Enter or a press opens the run).
- **Needs you.** The one waiting longest for you is the island's attention item
  (`App::attention`, the same one `kestrel agent next` goes to). How each state is told is
  `[agents] waiting`, `failed` and `done` (table above): a banner is one notification keyed by
  the session (a new state replaces it, it goes as soon as the session works again, ends or
  is gone), never also a row in the Desk's Notifications. Nothing is told when that session's
  terminal is already the focused window; Do not disturb keeps a banner in the list. What a
  turn ended with is kept: the Stop hook (`kestrel agent event done`, below) carries Claude
  Code's `last_assistant_message`, and its first 200 characters stay on the session (`kestrel
  q agents`, `summary`) until it works again.
- **Launcher.** Typing a project's name (a folder with a `.git` under `projects_dir`) offers
  "New Claude session" and "Resume …" for its two latest sessions (from
  `~/.claude/projects/<folder>/*.jsonl`). With herdr's server running
  (`~/.config/herdr/herdr.sock`) it opens a tab in the herdr workspace named after the project
  (made when missing) and focuses herdr's window; otherwise the default terminal
  (`xdg-terminals.list`) opens in the project running `claude` or `claude --resume <id>`.
- **Developer sources.** `@` in the launcher lists SSH hosts, Zed's recent projects, herdr's
  workspaces and the git projects under `projects_dir`; `@ssh`, `@zed`, `@herdr` or `@git`
  lists one kind, and the best two also show among a plain query's results. Enter on a host
  opens the default terminal running `ssh <host>` (hosts from `~/.ssh/config` and what it
  `Include`s; wildcard patterns and `Match` blocks name none); on a Zed project, `zed <path>`
  (Zed's own `zed/db/0-<channel>/db.sqlite`, read without SQLite); on a herdr workspace, that
  workspace and herdr's window; on a git project, Zed (Ctrl+K: "Open terminal here", "New
  Claude session"). The SSH config and Zed's database are read again only after inotify saw
  them change; herdr is asked each time the launcher opens.

`kestrel agent event` tells kestrel what a session is doing, from the agent's hooks. Two forms:

```sh
# A Claude Code hook: its JSON on standard input, the kind as the argument
# (working, waiting, done, failed, ended). The session's pid is found among the parents.
kestrel agent event waiting

# Any agent: one JSON object.
kestrel agent event '{"session":"abc","pid":1234,"cwd":"/home/me/Projects/app","kind":"waiting","message":"Needs approval","tool":"Bash","agent":"codex"}'
```

The newer of the session file's status and the last event wins; `ended` removes the session.
`agent` names the agent (Claude Code's hooks say `claude`); a `done` event may carry `summary`
(what the turn ended with: the Stop hook's `last_assistant_message` is read as it).
The command never fails a hook: with kestrel not running it exits quietly within 2 s.

Claude Code hooks for `~/.claude/settings.json` (merge into an existing `hooks` table):

```json
{
  "hooks": {
    "SessionStart": [{ "hooks": [{ "type": "command", "command": "kestrel agent event working" }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "kestrel agent event working" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "kestrel agent event waiting" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "kestrel agent event done" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "kestrel agent event ended" }] }]
  }
}
```

Permission requests are a separate command (`kestrel agent approve`) and not part of this
snippet.

**Plan limits and context.** Claude Code pushes each session's context used and its plan
limits (the 5-hour and 7-day windows of a Pro, Max or Ultra plan: how much is used and when it
resets) to its status line command on every answer
([statusline docs](https://code.claude.com/docs/en/statusline)). Make that command
`kestrel agent status` and kestrel gets them with no polling and no other request:

```json
{
  "statusLine": { "type": "command", "command": "kestrel agent status" }
}
```

in `~/.claude/settings.json` (and in each other Claude Code folder you log in with, such as one
set by `CLAUDE_CONFIG_DIR`: each folder is its own account, and their limits are never mixed).
Claude Code shows nothing for a status line command that prints nothing, so `kestrel agent
status` prints the line itself: model, effort, `ctx 42%`, `5h 63% → 14:20`, `week 41%`, the
folder (what the JSON has of them). It then sends the figures to the shell as one line and exits
within 1 s, kestrel running or not. A limit's window leaves at its reset, as Claude Code drops
it.

To keep your own status line, run it through kestrel: `kestrel agent status --then '<your
command>'` runs your command with the same JSON on its input and prints its output unchanged
(its exit status too), and kestrel reads the figures on the way. `kestrel agent setup` (and
Settings › Coding agents' Connect) does this for you: it adds kestrel's hooks, passes your own
status line through kestrel (every other field, `refreshInterval` included, stays as written),
keeps the keys in your order, writes a linked settings.json's real file once, and keeps the
original beside it the first time as `settings.json.before-kestrel` (never overwritten after).

They are in `kestrel q agents` (context, account, five_hour, five_hour_resets, seven_day,
seven_day_resets; each session shows its account's newest figures), and one notification comes
when an account's 5-hour window reaches 80 % used and one at 95 %, each with the time it
resets, the second replacing the first; once per window, a restart of kestrel included (what was
told is kept in state.toml).

## init.lua

Runs on its own thread, so a slow or broken script never stalls the shell. init.lua and
each plugin run in a Lua state of their own, so one script can never take another down:

- Every call into a script may use 50 ms of processor time (250 ms to load). Time spent
  waiting (`kestrel.read`, `kestrel.query`) or with the machine busy elsewhere does not count.
- Each script's state may hold 64 MiB.
- A mistake in a script shows as a notification, once for each distinct error, and the
  script goes on (it may work the next time).
- A script that goes over its budget (time or memory) 3 times in a row, or 5 times in a
  minute, is turned off until it is saved again. A notification says why, and so do its row
  in Settings › Plugins (marked as a warning) and `kestrel health`. Its widgets show as
  unavailable, and its handlers, timers and watched commands stop.
- `kestrel health` lists init.lua, each plugin and each watched command with its state, its
  restarts and its last error.
- Two scripts can't have a widget of the same name: the second is refused, with the name of
  the script that has it.
- Every number of seconds a script gives (`interval`, `after`, `every`) is kept between 10 ms
  and a day (`interval` and `every` at least 0.5 s); a value that is not a number is an
  error.

Saving a script reloads them all with a fresh state; only `kestrel.state` is kept.

```lua
-- Bar sections set here replace config.toml's.
kestrel.bar { style = "bubbles", right = { "disk", "network", "volume", "battery", "power" } }

-- A widget: a name you can put in the bar layout.
kestrel.widget("disk", {
  interval = 60,                        -- seconds between updates (default 10)
  update = function()                   -- { text =, icon = } / a string / nil hides it
    return { icon = "hard-drive", text = kestrel.read("df --output=pcent / | tail -1") }
  end,
  click = "kitty -e btop",              -- a command, or a function
})

kestrel.on("device", function(e)
  if e.connected then kestrel.island{ icon = "headphones", title = e.name, detail = "Ready" } end
end)
```

- `kestrel.exec(cmd)` starts a program; `kestrel.read(cmd)` runs one with `sh -c` and returns
  its output, trimmed (at most 2 s and 1 MiB; past 2 s its processes are killed and it returns
  ""); `kestrel.notify(title, body)`; `kestrel.island{ icon, title, detail }`.
- `kestrel.call(command)` does a kestrel command (the Commands below), as `kestrel <command>`
  does, with no process started: `kestrel.call("toggle launcher")`, its words one by one
  (`kestrel.call("volume", "+5")`), or its verb and its arguments by name as `kestrel
  --api-info` names them (`kestrel.call("toggle", { panel = "launcher" })`; a flag is `true`).
  It returns `true` once the shell has it, or `nil` and why (`unknown panel "x" (one of …)`).
  Reads are `kestrel.query`.
- Timers: `kestrel.after(seconds, fn)` runs `fn` once, `kestrel.every(seconds, fn)` every
  `seconds` (at least 0.5). Each returns a handle; `handle:stop()` ends it. With nothing due
  the script's thread sleeps.
- `kestrel.watch(cmd, fn)` runs `cmd` (with `sh -c`, in a process group of its own) for as long
  as the script runs, and calls `fn(line)` for each line it prints. A burst is held, the newest
  256 lines. When it ends it is started again after 1 s, doubling to 30 s while it keeps
  ending (back to 1 s after it ran a minute); the first end is said, then nothing until it
  prints again. `handle:stop()` ends it (SIGTERM to its group, SIGKILL 2 s later if it is
  still there), as a reload and the shell stopping do. One long-lived process instead of one
  per poll.
- `kestrel.widget.set(name, chip)` shows a chip (`{ text, icon }`, a string, or nil to hide)
  on a widget of the same script now. A widget defined without `update`
  (`kestrel.widget("vpn", {})`) only shows what is set, and never wakes the thread.
- `kestrel.state` is a table the script keeps across reloads and restarts (init.lua's in
  `$XDG_STATE_HOME/kestrel/lua/init.toml`, a plugin's in `…/lua/plugins/<id>.toml`): words,
  numbers, true/false, lists and tables of them, at most 1 MiB written out. A change is
  written at most once a second, and when the scripts reload or the shell stops, always
  before the next load reads it. A state that can't be kept (a function in it, over 1 MiB,
  `kestrel.state` set to something other than a table) is said once and the file keeps what
  it last held; an empty table removes the file. A state file that can't be read is said,
  left as it is, and the script starts with an empty table.
- Events for `kestrel.on`: every event of the registry (`kestrel --api-info` lists them with
  their fields): `workspace {id}`, `window {class, title}`,
  `notification {app, summary, body}`, `media {title, artist, playing}`,
  `device {name, connected}`, `power {charging, percent}`, `battery {percent}`,
  `wallpaper {state, reason, path}` (sent when it changes; `state` is `playing`, `paused`,
  `failed` or `still` for a picture; `reason` says why it is paused or failed, or which screens
  hold it while others play), `session {what}` (`lock`, `unlock`, `sleep`, `wake`,
  `lid-closed`, `lid-opened`; API level 4. Nothing holds the sleep for a handler, so a `sleep`
  handler may run once the machine is awake again), and `<read>-rows {rows}` for every read below
  (`windows-rows`, `monitors-rows`, `theme-rows`, …: all of its rows again whenever they
  change). An unknown name is an error that lists them. An event is only made while a handler
  (or a subscriber, below) listens to it.
- `kestrel.query(what, n)` returns a read's rows (the reads of `kestrel q`, below), each a table
  by field name: `for _, w in ipairs(kestrel.query("windows")) do … w.title … end`. Your own
  script, so `[agents]` does not apply to it.
- The live wallpaper: `kestrel.wallpaper.pause()` (or `pause(true)`) holds it until
  `kestrel.wallpaper.play()` (or `pause(false)`); `kestrel.wallpaper.toggle()`;
  `kestrel.wallpaper.status()` returns `{ state, reason, path }` as the event has them. The
  same as `kestrel wallpaper pause|play|toggle|status`.

```lua
-- Hold the wallpaper while a game's window has focus.
kestrel.on("window", function(e)
  kestrel.wallpaper.pause(e.class == "steam_app_default")
end)
kestrel.on("wallpaper", function(e)
  if e.state == "failed" then kestrel.notify("Wallpaper", e.reason) end
end)
```
- Icons: a name from kestrel's set (`crates/kestrel-icons`), an icon theme name, or a file path.

```lua
-- A widget pushed from what kestrel already knows: no process, no polling.
kestrel.widget("app", {})
kestrel.on("window", function(e) kestrel.widget.set("app", { icon = "app-window", text = e.class }) end)

-- Count the days this machine was used, kept across restarts.
kestrel.every(3600, function()
  local today = os.date("%Y-%m-%d")
  if kestrel.state.last ~= today then
    kestrel.state.last, kestrel.state.days = today, (kestrel.state.days or 0) + 1
  end
end)
```

**Editor help.** `kestrel --api-info --lua` prints the whole `kestrel` table as
lua-language-server definitions, made from the shell itself (every event, read and verb, with
the API level each came in; `kestrel --api-info` lists the same under `lua`). The package
installs it as `/usr/share/kestrel/lua/kestrel.d.lua`. When Settings › Developer makes a new
init.lua, it also writes a `.luarc.json` beside it that points lua-language-server there. An
existing `.luarc.json` is never touched.

## Plugins

`~/.config/kestrel/plugins/<id>/`, listed and switched on or off in Settings › Plugins.

```toml
# plugin.toml
name = "Disk"
description = "Free space on a drive"
main = "main.lua"        # default
api = 3                  # the API level it needs (`kestrel --api-info`); optional

[settings.path]          # a typed setting: Settings › Plugins shows it as a row
type = "path"
label = "Drive"
description = "Whose free space the bar shows"
default = "/"

[settings.every]
type = "number"
default = 30
min = 5
max = 600
step = 5

[settings.show]
type = "choice"
options = [{ value = "used", label = "Used" }, { value = "free", label = "Free" }]
```

- The script has the same `kestrel` API as init.lua, with its own `kestrel.state`. It has its
  own globals, so plugins never collide, and its settings as the global `config`
  (`config.path`). `plugin_dir` is its folder.
- Each setting's type picks its row in Settings › Plugins, under the plugin's name:
  - `switch`: true or false;
  - `choice`: one of `options`, each `{ value, label }` or a word; shown as segments, or as a
    list when there are more than six;
  - `number`: between `min` and `max` in steps of `step` (default 1); whole numbers when all
    of them are;
  - `string`: words;
  - `path`: words, where a leading `~/` is the home folder when the script reads it;
  - `colour`: `"#rrggbb"`.
- `label` is the row's name (else the key as words) and `description` the line under it.
  `default` is used while config.toml does not set the key. A switch defaults to false, a
  choice to its first option and a number to `min` (or 0).
- Settings writes the value as one key of `[plugins.<id>]`, in place. Setting it back to the
  default removes the key.
- A value in config.toml that its setting can't take (`every = "often"`) is said when the
  plugin loads, and the plugin gets the default meanwhile. Its row says what is wrong, offers
  "Open config.toml", and is not written over, so what was meant is never lost.
- The older form `[settings] path = "/"` (a key and its default, untyped) keeps working. A
  true/false shows as a switch, words as a field and a whole number as a stepper. Anything
  else is passed on as written and not shown.
- A plugin whose plugin.toml is wrong, or that needs a newer API level than this kestrel has,
  is not loaded. Its row in Settings › Plugins says why, and so does a notification. It is
  never half-loaded. A notice like these is given once: not again on each reload, only when
  the mistake changes or comes back after it was fixed.

## Theme templates

`~/.config/kestrel/templates/*.toml` theme any app with kestrel's colours:

```toml
input = "foot.ini"                     # beside this file, or a full path
output = "~/.config/foot/kestrel.ini"  # where the filled-in copy goes
hook = "pkill -USR1 foot"              # optional: run when the output changed
```

Placeholders (`#rrggbb`, or `r, g, b` with `.rgb`): `{{base}} {{surface}} {{surface_high}}
{{line}} {{ink}} {{ink_dim}} {{ink_faint}} {{accent}} {{on_accent}} {{accent_soft}} {{good}}
{{warn}} {{bad}} {{info}}`, plus `{{accent_hover}}`, `{{accent_tint}}` and `{{wallpaper}}`.

## Commands

`kestrel <command>` (what keybinds call):
`toggle <panel>` (every name is in `kestrel --api-info`; each Desk page has one: `wifi`,
`bluetooth`, `sound`, `night-light`, `dnd`, `caffeine`, `battery`, `warp`, `tailscale`,
`easyeffects`, `media`, `calendar`, `privacy`…; `open desk/<page>` opens one without closing it),
`close`, `wifi|bluetooth|airplane|night-light|warp|tailscale|present on|off|toggle`,
`dnd|caffeine on|off|toggle|<length>` (`dnd 1h`), `power-mode power-saver|balanced|performance`,
`session sleep|log-out|restart|shut-down` (restart and shut down are refused while packages
install), `volume up|down|mute|+N|-N`, `volume mute-app|unmute-app|toggle-mute-app`
(the focused window's app only: the sound streams its process, or a process it started such as
a browser's audio service, plays, found by each stream's `application.process.id`; the island
says the app's name and shows its icon, or that it is not playing any sound; no key is bound
to it), `mic mute`, `brightness +N|-N`,
`media play-pause|play|pause|next|previous|stop` (the media keys: on the player the island
shows, over MPRIS; `next` on a player with no next track, such as a single video in a browser,
goes to the end of this one),
`osd caps|num`, `game-mode`, `screenshot screen|region|window [copy]` (region and window are
chosen on the screen as it was at the key press, so a menu or a video frame is in it as it
was; R takes the part of that screen chosen last time again; `copy` skips saving to
Pictures/Screenshots), `record
screen|region|window [sound|mic|both]` (again to stop; `both`: the computer's sound and the microphone, mixed in a source made for the recording), `pick colour` (a colour off the focused
screen, live: a loupe beside a ring at the pointer, the arrows move one pixel and Shift+arrows
ten, a click or Enter copies it as `#RRGGBB`, Esc cancels; the island's card copies it as RGB,
HSL or OKLCH too), `pick text` (drag over text on the screen: it is read on this computer and
copied; also the capture panel's Text mode), `pick qr` (drag over a QR code on the screen: it
is read on this computer and its text copied; the island's card opens a link with its default
app, or joins a Wi-Fi network's code through NetworkManager; also the capture panel's QR mode;
the other way, a Wi-Fi network's details in the Desk have Share, a code a phone's
camera joins with, its password asked of NetworkManager and never saved), `keys` (the shortcuts pressed shown at the bottom of the screen, or no longer: a
helper started through pkexec reads the keyboards while it is on and passes on only shortcuts,
never plain typing; also a switch in the capture panel's Record mode), `lock`, `open-default <kind> [path]`, `settings <page>` (Settings on a
page: `sound`, `shortcuts`, `mouse-touchpad`, `date-time`…, a page's first word, or a word for what it holds: `weather` is Date and time, `startup` Apps),
`timer 25m|1h30|90s|pause|resume|cancel`, `stopwatch [pause|resume|lap|cancel]`, `alarm
7:30|6:45pm|cancel` (the island shows them; the launcher takes the same words), `focus
50m|1h30|stop` (a focus session: one countdown in the island, as the timer's; until it ends the
notifications are held as in Do not disturb, an agent's "needs you" still coming through, and
the bar's badges (the bell's unread mark and count, updates) are hidden; it ends with the break
card. Its end is its own: a Do not disturb set before is left as it was. Kept in state.toml with
the timer, so it outlives a restart; `stop` ends it, as its card's ✕ does; the launcher takes
the same words), `open desk[/<page>]` (the Desk, opened and never closed as `toggle` would,
on one of its pages: sound, wifi, network, bluetooth, mixer, notifications, media, calendar,
weather, agents, airpods), `open command[/<scope>] [--selection]` (the Command surface,
in a scope; with `--selection`
the text selected in the app in front is its query, read from the primary selection at that
moment and never kept or logged, refused while the session is locked or the screen shared, as
`kestrel q` is: what fits it comes first, open it as a link or a path, its sum or conversion,
every quicklink that takes an argument filled with it, it copied as pretty JSON; then what it
finds as any query), `paste plain|markdown|json|path [entry]` (with no number, the
copy on the clipboard now, read from its app at that moment (a password manager's copy is
refused with why, never swapped for an older entry); or a history entry by its number, pasted into the
window in front: as plain text only, its HTML written as Markdown (a page's copy, while it is
still the clipboard and its app open: the history keeps only text), JSON laid out with
two-space indents (its keys and numbers as written), or a picture saved in `$XDG_RUNTIME_DIR/kestrel/pasted` and pasted as its path; nothing is
spawned), `paste queue [entry]` (an entry on the paste stack, again to take it off; in the
Command surface's Clipboard scope, Ctrl+S), `paste next` (the stack's
next entry pasted, in the order queued; the island says "Pasted 2 of 5"; after the last the
stack is empty), `paste clear`. A clipboard row's Ctrl+K in the Command surface lists the same
pastes, `notification
act|dismiss|restore` (as makoctl's invoke, dismiss and restore: `act` does what a press on
the banner showing (or one gone in the last 8 s) does, its app's default action or its app
brought forward; `dismiss` takes that banner off the screen, kept in the list; with no banner
either says "No banner" and touches nothing in the list; `restore` shows the newest
notification with no banner as a banner again), `wallpaper
play|pause|toggle|status` (the live wallpaper: `pause` holds it until `play`; `status` says
whether it plays, on which screens it is held and why, or why it failed), `agent event
<kind | json>` (a coding agent's state, from its hooks: see Coding agents above), `agent next`
and `agent answer` (the agent waiting longest, and the approval card's keyboard: see Approving
an AI agent's tool calls below), `agent status` (Claude Code's status line command: see Coding
agents above), `switch next|previous|done` (the window switcher held from a key: `next` on
Alt+Tab starts it on the window used before this one and steps on, `previous` on
Alt+Shift+Tab from the other end, `done` on letting go of Alt, a release bind, goes there; let go
within 100 ms and it goes with nothing drawn), `subscribe
<topic…> [--json]` (below). Panels: `launcher overview
control calendar media notifications power capture monitor wallpaper keys island clipboard emoji
weather airpods tray privacy ports containers agents settings` (`control` is the Desk, also
`desk`; `wifi`, `bluetooth`, `sound` open it on that page; `calendar`, `weather` and `island`
on Today, `media` on Now; `ports` and `containers` open Command on them).

`kestrel --help` lists them from the registry, and `kestrel --api-info` prints the whole
registry as JSON: the API level, every command with its arguments and their words, every read
with its fields in order, every event with its fields. What a level has is never taken away:
each level is saved in `tests/api/level_N.json`, and the build fails if a command, argument,
word, field (at its position) or event of a saved level goes or changes type. New things are
only added.

Every command is read in one place (`crates/kestrel-api`) before anything acts on it. The answer is `ok`
(printed as nothing) once the shell has the command, or `error: <why> (one of …)` on standard
error with exit status 1 for an unknown command, panel, Settings page or argument
(`error: unknown panel "launchr" (one of launcher, overview, …)`); exit status 2 when kestrel is
not running. `kestrel-msg <command>`, the small sender keybinds use, answers the same way. What
can only fail while it is done (a backlight that can't be read, a recording with no microphone)
is said on screen, as before.

`kestrel health` prints what every running service is doing: its name (`network`, `audio`,
`mpris`, …), its state, how often it was started again, and its last error with the time:

```
service     state       restarts  last error
audio       running            0
network     restarting         2  14:02:11 ended before its first reading
tray        failed             6  14:01:40 panicked: …
```

`running`: its stream is up. `restarting`: it ended or panicked and is made again after 1 s
(doubling to 30 s while it keeps failing). `failed`: it failed (panicked, or ended before its
first reading) more than 5 times in 60 s, so it is tried only once every 2 minutes until it
works again. A service whose module is switched off has no row.

**The bar from the keyboard.** `kestrel focus bar` gives the bar on the focused screen the
keyboard with its first button lit (the button's own pointer-over look; no ring). Left and Right
(also Up/Down, Tab and Shift+Tab) move along the buttons in screen order; Enter or Space presses
the lit one, and a panel opened that way takes the keyboard (Esc closes it). Esc, a click, the
same command again, or any panel opening gives the keyboard back to the app in use. It is
GNOME's Ctrl+Alt+Tab ("Switch system controls") and KDE's Meta+Alt+P ("Activate panel"): bind
it to one of those in Settings › Keyboard › Shortcuts, or in Hyprland's config to
`exec kestrel focus bar`. Inside panels, Tab and the arrows already move between controls; when
the control with the keyboard goes (a row's ✕ pressed with Enter), the next row takes the
keyboard, or the one before when it was the last (`ui::focus::keep`).

## Approving an AI agent's tool calls

Claude Code can ask kestrel instead of its terminal before a tool runs: its `PermissionRequest`
hook runs `kestrel agent approve`, the prompt process (`kestrel prompt`, the window no app can
cover) shows the agent's project and session (by its title or name, never its id), the tool,
the command or file path (a long command as its first lines and its last ones, with how much
is between: its end is never the part left out) with a short
summary of the change, and two buttons: **Allow once** and **Deny**. There is no "always
allow". The card never takes the keyboard while you type elsewhere: it is answered with the
pointer, or from the keyboard only once given it by `kestrel agent answer`. Several requests
queue, the newest shown with how many wait.

**From the keyboard.** Commands for keys you bind yourself (kestrel binds none):

- `kestrel attention` does what a press on the island's "needs you" item does: shows the agent
  waiting longest, opens Desk › Now on a timer about to end, the Desk on a battery nearly empty,
  or a Hyprland config mistake in its editor; with nothing there but Back after a jump, goes
  back. Its suggested key is **Super+Enter**: Settings › Keyboard › Shortcuts offers it under "Suggested",
  added with one press while Super+Enter is free (a key you already use keeps its one action).
- `kestrel agent next` shows the coding agent that has waited longest for you: its herdr pane
  (through herdr's socket) and herdr's window, or its terminal window, as its bar item does.
  The same command again, while you are still on the window it went to, goes back to the window
  you were in; once you have left that window, the way back is forgotten and the command goes to
  the agent waiting then. With nothing waiting, the island says so.
- `kestrel agent answer` gives the approval card the keyboard: **A** allows once, **D** denies,
  **S** allows for the session (on kestrel's own questions, the only ones that offer it),
  **Esc** gives the keyboard back and leaves the request on the card. The keys show on its two
  buttons. They work only 300 ms after the card got the keyboard, or after it began showing
  another request, so a key already on its way to the window you were in decides nothing.
  Enter and Space are never bound. The same command again gives the keyboard back, as does the
  card going, or 10 s passing (a grant forgotten never answers a later request); Hyprland
  returns it to the window that had it. It goes to the prompt process directly, never through
  the shell; with no tool call waiting it says so and exits 1.

```lua
-- ~/.config/hypr: two binds of your own, for example
hl.bind("SUPER + grave", hl.dsp.exec_cmd("kestrel agent next"))
hl.bind("SUPER + SHIFT + grave", hl.dsp.exec_cmd("kestrel agent answer"))
```

Dismissed, unanswered within the timeout (120 s, or `--timeout SECONDS`), or with no prompt
process running, `kestrel agent approve` prints nothing and exits 0, and Claude Code asks in its
terminal as usual. Give the hook a longer timeout than kestrel's so kestrel's ends first.

In `~/.claude/settings.json`:

```json
{
  "hooks": {
    "PermissionRequest": [
      {
        "matcher": "*",
        "hooks": [
          { "type": "command", "command": "kestrel agent approve --timeout 120", "timeout": 150 }
        ]
      }
    ]
  }
}
```

Every answer is one line in `$XDG_STATE_HOME/kestrel/agent-audit.log` (time, project, tool,
decision: `allow`, `deny` or `no-answer`, the command on one line, shortened); at 1 MB it moves
to `agent-audit.log.1` and a new one starts.

## Agents: `kestrel q` and `kestrel mcp`

Desktop state and a few reversible actions for AI agents (and scripts), answered by the running
shell from what it already holds. The shell holds the policy: every read and action is refused
while the session is locked or the screen is shared, recorded or mirrored; notifications and the
clipboard only when `[agents]` allows them; nothing a password manager marks secret is ever kept.
Every call is appended to `$XDG_STATE_HOME/kestrel/agent-audit.log` (time, tool, its arguments
shortened, `ok`/`denied`/`error`), moved aside to `agent-audit.log.1` past 1 MiB.

`kestrel q <what> [n] [--json] [--head]` prints one tab-separated line per item (`--head`: the
field names first; `--json`: a JSON array of objects). A refusal goes to standard error with
exit code 1; 2 when kestrel is not running; an unknown read or argument is refused before the
shell sees it (`error: unknown query "x" (one of …)`). `kestrel q` alone lists them.

The fields come in this order, and the order is part of the API (`kestrel --api-info`): a new
field is only ever added at the end, and none moves, goes or changes type within a level
(`make check` compares the registry with every saved level, `tests/api/level_N.json`), so
`cut -f3` keeps working.

| what | fields, in order | |
|---|---|---|
| `windows` | address, class, title, workspace, focused, pid | workspace: a number, or the special workspace's name |
| `workspaces` | id, monitor, windows, active, app | active: shown on its monitor; app: its last focused window's class |
| `monitors` | name, width, height, scale, workspace, focused | width and height are logical |
| `media` | player, status, title, artist | status: `playing` or `paused` |
| `health` | service, state, restarts, error | as `kestrel health` |
| `theme` | wallpaper, accent, on_accent, base, raised, ink, ink_dim, good, warn, bad, info | colours as `#rrggbb` |
| `notifications` | time, app, summary | newest first, `n` of them (default 10, at most 50). Needs `allow_notifications` |
| `clipboard` | time, text | the newest copied text, at most 4 KiB. Needs `allow_clipboard` |
| `devices` | name, kind, connected, battery | paired Bluetooth devices; kind: BlueZ's icon name; battery in %, or empty |
| `power` | battery, percent, charging, mode | battery: whether there is one; mode: `power-saver`, `balanced` or `performance` (empty without power-profiles-daemon) |
| `wallpaper` | state, reason, path | the live wallpaper: `playing`, `paused`, `failed` or `still` (a picture) |
| `agents` | id, project, cwd, title, status, since, message, tool, pid, pane, context, account, five_hour, five_hour_resets, seven_day, seven_day_resets, agent, summary | the coding agents' sessions (whatever the bar shows): status `working`, `waiting`, `done` or `failed` since `since` (Unix seconds); message: what its hook last said; pane: its herdr pane; context and the 5-hour and 7-day plan limits used, in whole %, with their resets (Unix seconds), from its statusline (`kestrel agent status`), else empty; agent: `claude`, or what herdr or a hook named (`codex`, …); summary: what its last finished turn said (the Stop hook's `last_assistant_message`, its first 200 characters on one line), until it works again |
| `network` | link, name, strength, wifi, online | link `wifi`, `wired` or `none`; name and strength (%): the Wi-Fi network; wifi: the radio on; online: the internet reached |
| `audio` | kind, name, volume, muted | the default `output` and `input` (microphone), volume in % |
| `switches` | name, on, until | wifi, bluetooth, airplane, dnd, night-light, caffeine, game-mode, present, and warp and tailscale where they run (the verbs of the same names turn them); until: when dnd or caffeine ends by itself (Unix seconds) |

### Listening: `kestrel subscribe`

`kestrel subscribe <topic…> [--json]` keeps a connection to the shell and prints a line for
everything that happens, until it is stopped. The topics are the reads above. For each topic
the first line is its rows, whole (the same rows as `kestrel q <topic> --json`), then one line
per change: the topic's events, and its rows again whenever they changed, so what you hold can
never drift from the shell. With `--json` each line is an object with `event`, `topic`,
`snapshot` (`true` for a topic's whole rows sent first or after a pause) and the event's fields:

```
$ kestrel subscribe windows workspaces --json
{"event":"windows-rows","rows":[…],"snapshot":true,"topic":"windows"}
{"event":"workspaces-rows","rows":[…],"snapshot":true,"topic":"workspaces"}
{"class":"kitty","event":"window","snapshot":false,"title":"vim","topic":"windows"}
{"event":"workspace","id":3,"snapshot":false,"topic":"workspaces"}
```

Without `--json` a line is the event's name and its fields, tab-separated, in the order
`kestrel --api-info` gives; rows come as `<topic>-rows<TAB><count>`, then the rows as
`kestrel q` prints them. The events of each topic:

| topic | events |
|---|---|
| `windows` | `window {class, title}`: another window has focus, or the focused one another title |
| `workspaces` | `workspace {id}`: the focused screen shows another workspace |
| `notifications` | `notification {app, summary, body}` |
| `media` | `media {title, artist, playing}`: the island's player |
| `devices` | `device {name, connected}` |
| `power` | `power {charging, percent}`, `battery {percent}` |
| `wallpaper` | `wallpaper {state, reason, path}` |
| `agents` | its rows only: every change of a session (its state, what it said, its limits) sends them again |

and every topic `<topic>-rows {rows}`. Bursts are coalesced: the focused window's title and a
topic's rows reach you at most once per 100 ms, the newest held until then (a terminal
retitling itself 100 times a second sends ten lines). Each subscriber has a queue of 256 lines:
one that stops reading is sent `{"event":"overflow"}` and disconnected; subscribe again for a
fresh start. The private topics (`notifications`, `clipboard`) need `[agents]` to allow them, as
for `kestrel q`, and while the session is locked or the screen is shared they send
`{"event":"paused","topic":…,"why":…}` and nothing more until it ends, then their rows whole
again. Closing the connection ends the subscription (closing only your writing side does not).
Nothing is made for an event nobody listens to.

On the socket the line is the same: `subscribe windows --json` on
`$XDG_RUNTIME_DIR/kestrel.sock`, then read lines. A wrong topic is answered
`error: unknown topic "x" (one of …)`.

`kestrel mcp` is a Model Context Protocol server on standard input and output (JSON-RPC 2.0,
revision 2026-07-28 and the `initialize` handshake of 2025-11-25 and earlier). It is an
unprivileged process of its own that holds nothing: each tool call goes to the shell over its
socket, and the shell knows its agent from the socket itself (the calling process, from the kernel, and the agent as its parent), never from what is written. The tools are the things an
agent may reach from the Thing → Actions table, each with the registry's effect: `query` (the
reads above, with a header line; the same rows as JSON objects in `structuredContent.rows`, as
its `outputSchema` says), `focus_window` (an address from `query windows`), `switch_workspace`
(1 to 100), `open` (an http(s) link, or an absolute path that is there and is not a program, in
its default app), `notify` (a notification from "agent"), `toggle_panel` (`launcher control
media calendar notifications monitor wallpaper keys overview weather command desk`, `launcher`
and `control` the released names of `command` and `desk`; never power, the clipboard or
prompts), `window` (an address; `action` `focus`, the default and the same as
`focus_window`, or `fullscreen`, `float`, `pin`, or `move` with a `workspace`, each only where
the window menu offers it for that window now) and `close_window` (a window asked to close).
Tool names and arguments are a public interface, kept as the API's saved levels are: agents'
permission lists name them (`mcp__kestrel__focus_window`), so a tool is only ever added after
the others, never renamed or removed, and its arguments only gain optional ones (a test holds
the released names and their arguments in place). The one exception: `toggle_panel`'s `keys`
is still a name it takes, but it is refused with why, because that panel shows every key you
press on screen. Reads and reversible actions are
done at once. `open` and `close_window` are consequential, and `toggle_panel` can take the
keyboard (Command, the overview, the Desk while it has a field), so these ask you first, on
kestrel's own approval card (below): **Allow once**, **Deny**, or, for `open` and
`toggle_panel`, **Allow for this session**, which allows that tool for that agent until its
process ends (kestrel forgets it on a restart). `close_window` is asked every time, and its
yes holds only for the window the card showed: if another window is at that address, or it
was retitled, nothing is closed and the agent is told why. A card goes as soon as the agent cancels the call or ends, and a yes for a call nobody waits for any more does nothing; an agent has at most one card waiting per tool (a second call meanwhile is refused with why). Text read
from the screen comes back as data in the result, never in the tool list. Each tool says what it
does through MCP's annotations: `query` only reads; only `close_window` can destroy anything;
only `open` reaches beyond the desktop (a web link). The tool list and server info are the same
for the life of the process (`ttlMs` one hour, `cacheScope` `private`), and every result names
the server in `_meta`.

Every read is also a resource, `kestrel://<read>` (`kestrel://windows`, `kestrel://media`…),
its rows as JSON, read under the same rules as `query` and never cached. An agent that waits
for something subscribes instead of asking again: `subscriptions/listen` with the addresses in
`resourceSubscriptions` (or `resources/subscribe` before 2026-07-28) relays `kestrel subscribe`,
and each change of a watched read is told as `notifications/resources/updated` with its address
and nothing else, so the agent reads it again under the rules. While the session is locked or the screen is shared, nothing is told at all, not even that something changed; the rows count as changed again when it ends. A subscription ends when the
agent cancels it, or when kestrel stops (then it is answered, and the agent may listen again).

Claude Code, for every project:

```
claude mcp add --scope user kestrel -- kestrel mcp
```

The same reads as a skill an agent loads only when needed: `packaging/skills/kestrel/SKILL.md`
(copy it to `~/.claude/skills/kestrel/`).
