-- kestrel test rig: a plain nested Hyprland on a fixed 1920x1080 headless output.
hl.config({
    animations = { enabled = false },
    -- allow_session_lock_restore: a lock screen tried here (`rig.sh lock`) that crashes can be
    -- started again over the dead lock (docs/LOCK.md). session_lock_xray: the session drawn under
    -- the lock, as on the live desktop (the lock dissolves into it on unlock).
    misc = { disable_hyprland_logo = true, disable_splash_rendering = true,
             allow_session_lock_restore = true, session_lock_xray = true },
    -- This compositor runs on the session bus with the rig's HOME: syncing its cursor to gsettings
    -- wrote the rig's cursor theme into the real settings (2026-11-14). Never.
    cursor = { sync_gsettings_theme = false },
    general = { gaps_in = 4, gaps_out = 8, border_size = 0 },
    -- No X server: the rig shows only Wayland clients, and its Xwayland aborted each time the
    -- rig stopped (seven cores, 12-15..17), which the live kestrel now tells as crashes.
    xwayland = { enabled = false },
    -- Blur as on the desktop (conf/look.lua), so windows look as they do there.
    decoration = {
        rounding = 12,
        blur = { enabled = true, size = 10, passes = 3, noise = 0.05, contrast = 0.89,
                 vibrancy = 0.2, vibrancy_darkness = 0.2 },
    },
})
hl.monitor({ output = "KRIG", mode = "1920x1080@60", position = "0x0", scale = 1 })
