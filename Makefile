# kestrel quality gate and install. Builds run at full speed (design call 2026-11-14: never low priority).
SCOPE =
# What `make install` installs: `fast` (Cargo.toml; design call 2026-11-21: the test build is fine
# for daily use, and saves the release build's ~2 minutes) or `make install PROFILE=release`.
PROFILE ?= fast
# The packages kept for a rollback (the newest two): a fixed folder, never a variable path.
KEPT = $(HOME)/.cache/kestrel/packages

.PHONY: check gate-clippy gate-build build fast install restart dev

CRATES = -p kestrel -p kestrel-surfaces -p kestrel-api -p kestrel-lua -p kestrel-config -p kestrel-guard -p kestrel-kit -p kestrel-services -p kestrel-scene -p kestrel-ui -p kestrel-runtime -p kestrel-video -p kestrel-icons

# The gate, its slow steps side by side (measured 2026-12-15 after a one-file change: clippy
# 142 s, the test build 110 s, the program 128 s, one after another: ~6 min). The `kestrel`
# crate is one 100k-line unit whose compile is one core's work, so the three compiles now run at
# once on the 12 cores: clippy in its own target dir (two cargos can't share one), the tests and
# the program in one cargo (`--all-targets`). Then the tests run from what was built.
check:
	cargo fmt --all -- --check
	tools/lint/tokens.sh
	$(MAKE) --no-print-directory -j2 gate-clippy gate-build
	$(SCOPE) cargo test --profile fast $(CRATES)

# kestrel's own crates, by name (a vendored path dependency would be a workspace member too,
# checked with features the installed program does not have). The fast profile (Cargo.toml):
# the same code, without the release build's link-time optimisation.
gate-clippy:
	CARGO_TARGET_DIR=target/clippy $(SCOPE) cargo clippy --profile fast $(CRATES) --all-targets -- -D warnings

gate-build:
	$(SCOPE) cargo build --profile fast $(CRATES) --all-targets

build:
	$(SCOPE) cargo build --release

# A quick build for the rig: `BIN=target/fast/kestrel tools/rig/rig.sh run`.
fast:
	$(SCOPE) cargo build --profile fast

# Package, install and restart the running shell. Refuses to install if the checks fail.
# The binary is built once, here, in the same environment as the checks (makepkg reuses it), and
# the tests are not run a second time (--nocheck: `check` just ran them).
# An order 2026-12-15: no test runs. Install builds the program and installs it; `make check`
# (fmt, lint, clippy, tests) stays for when the user asks for it, and is not run here.
install:
	$(SCOPE) cargo build --profile $(PROFILE)
	# The package is kept (the newest two, in KEPT) so a build that can't stay up is rolled back
	# to the one before it (below), as serpantinum does (LINUX-SHELLS-DEEP §8): a build that
	# panicked at start crash-looped 76 times on 2026-11-15 before anyone saw.
	# The text reader's models (PKGBUILD's sources) fetched and checked when missing: --noextract
	# below would leave a fresh clone without them (hashing them each time cost 2.2 s).
	cd packaging/arch && { test -f text-detection.onnx && test -f text-recognition.onnx || makepkg --verifysource --noconfirm >/dev/null; }
	cd packaging/arch && KESTREL_PROFILE=$(PROFILE) $(SCOPE) makepkg -f --noconfirm --nocheck --noextract >/dev/null && mkdir -p "$(KEPT)" && mv kestrel-shell-*.pkg.tar.zst "$(KEPT)/" && sudo pacman -U --noconfirm "$$(ls -t "$(KEPT)"/kestrel-shell-*.pkg.tar.zst | head -1)" >/dev/null && rm -rf pkg src
	ls -t "$(KEPT)"/kestrel-shell-*.pkg.tar.zst | tail -n +3 | xargs -r rm -f --
	# rustc keeps the last session of every crate build it made, and never removes those a crate
	# hash or feature set left behind (target/fast/incremental reached 44 GB by 2026-12-16).
	# Those no build has touched in three days go; the ones in use are touched at every build.
	find target/*/incremental target/clippy/*/incremental -mindepth 1 -maxdepth 1 -type d -mtime +3 -exec rm -rf {} + 2>/dev/null || true
	# makepkg stamps the version into PKGBUILD; put the committed line back (only that line).
	sed -i "s/^pkgver=.*/$$(git show HEAD:packaging/arch/PKGBUILD | grep '^pkgver=')/" packaging/arch/PKGBUILD
	# The shell and the prompts run the new binary (the prompt process is its own unit,
	# src/prompt.rs). The tray's watcher is started if it is not running and never restarted:
	# while it is gone, apps in the tray show their windows (kestrel-tray.service). Started
	# first, it queues behind any watcher still running and takes the name with no gap.
	# The idle manager (kestrel-idle.service) is never started or restarted here: enabling it
	# is the switch from hypridle, and a restart drops apps' screensaver inhibitors
	# (docs/IDLE.md: `systemctl --user restart kestrel-idle` runs a new build).
	systemctl --user daemon-reload
	systemctl --user start kestrel-tray
	systemctl --user restart kestrel kestrel-prompt
	# The lock's standby runs the new binary too (it kept the old one until the next login),
	# never while the session is locked: any display's marker (`src/lock`) in the session's runtime
	# dir. Read from make's own WAYLAND_DISPLAY, a make run without it (a script, an agent) never
	# saw the session locked and restarted the lock screen under the user.
	@run=$${XDG_RUNTIME_DIR:-/run/user/$$(id -u)}; \
	if ls "$$run"/kestrel-locked-* >/dev/null 2>&1; then \
		echo "install: the session is locked; the lock keeps the old binary until it next starts"; \
	else systemctl --user try-restart kestrel-lockd; fi
	# Still up 6 s later with no restart, every unit restarted above that runs (the shell, the
	# prompts, the lock's standby): kept. Else the package before it goes back on and the install
	# fails, saying so: the desktop is never left without a shell, nor without its lock (a build
	# that broke only the lock installed cleanly, and the next lock ran it).
	@units="kestrel kestrel-prompt kestrel-lockd"; watched=""; \
	for u in $$units; do systemctl --user is-active --quiet $$u && watched="$$watched $$u:$$(systemctl --user show $$u -p NRestarts --value)"; done; \
	sleep 6; failed=""; \
	for w in $$watched; do u=$${w%%:*}; n=$${w##*:}; \
		if ! systemctl --user is-active --quiet $$u || [ "$$(systemctl --user show $$u -p NRestarts --value)" != "$$n" ]; then failed="$$failed $$u"; fi; \
	done; \
	if [ -z "$$failed" ]; then exit 0; fi; \
	prev=$$(ls -t "$(KEPT)"/kestrel-shell-*.pkg.tar.zst | sed -n 2p); \
	echo "install: did not stay up:$$failed; rolling back to $$prev" >&2; \
	if [ -n "$$prev" ]; then sudo pacman -U --noconfirm "$$prev" >/dev/null && systemctl --user restart kestrel kestrel-prompt && systemctl --user try-restart kestrel-lockd; fi; \
	exit 1

# Dev mode: the shell runs from this tree and restarts on every save that builds. A failing
# build keeps the running shell; Ctrl+C hands the desktop back to the installed kestrel.
dev:
	@systemctl --user stop kestrel; pid=; \
	trap 'kill $$pid 2>/dev/null; systemctl --user start kestrel; exit 0' INT TERM; \
	while true; do \
		stamp=$$(mktemp); \
		if $(SCOPE) cargo build --release 2>&1 | grep -E '^(error|warning)' -A6; then \
			echo "dev: build has problems; the running shell is kept"; \
		fi; \
		if [ target/release/kestrel -nt $$stamp ] || [ -z "$$pid" ]; then \
			kill $$pid 2>/dev/null; wait $$pid 2>/dev/null; \
			target/release/kestrel & pid=$$!; echo "dev: kestrel restarted ($$pid)"; \
		fi; \
		until [ -n "$$(find src crates vendor assets Cargo.toml -newer $$stamp -type f 2>/dev/null | head -1)" ]; do sleep 1; done; \
		rm -f $$stamp; \
	done
