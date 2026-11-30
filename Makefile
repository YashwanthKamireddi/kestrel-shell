# kestrel quality gate and install. Builds run at full speed (design call 2026-11-14: never low priority).
SCOPE =
# What `make install` installs: `fast` (Cargo.toml; design call 2026-11-21: the test build is fine
# for daily use, and saves the release build's ~2 minutes) or `make install PROFILE=release`.
PROFILE ?= fast

.PHONY: check build fast install restart dev

check:
	cargo fmt --all -- --check
	tools/lint/tokens.sh
	# kestrel's own crates, by name (a vendored path dependency would be a workspace member
	# too, checked with features the installed program does not have).
	# The fast profile (Cargo.toml): the same code checked, without the release build's
	# link-time optimisation, which only the installed binary needs.
	$(SCOPE) cargo clippy --profile fast -p kestrel -p kestrel-services -p kestrel-scene -p kestrel-ui -p kestrel-runtime -p kestrel-video --all-targets -- -D warnings
	$(SCOPE) cargo test --profile fast -p kestrel -p kestrel-services -p kestrel-scene -p kestrel-ui -p kestrel-runtime -p kestrel-video

build:
	$(SCOPE) cargo build --release

# A quick build for the rig: `BIN=target/fast/kestrel tools/rig/rig.sh run`.
fast:
	$(SCOPE) cargo build --profile fast

# Package, install and restart the running shell. Refuses to install if the checks fail.
# The binary is built once, here, in the same environment as the checks (makepkg reuses it), and
# the tests are not run a second time (--nocheck: `check` just ran them).
install: check
	$(SCOPE) cargo build --profile $(PROFILE)
	cd packaging/arch && KESTREL_PROFILE=$(PROFILE) $(SCOPE) makepkg -f --noconfirm --nocheck --noextract >/dev/null && sudo pacman -U --noconfirm kestrel-shell-*.pkg.tar.zst >/dev/null && rm -rf kestrel-shell-*.pkg.tar.zst pkg src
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
