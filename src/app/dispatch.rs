//! Every message to the shell, routed to the part that handles it.

use super::*;

mod agents;
mod config;
mod outputs;
pub(super) mod panels;
mod services;

impl App {
    /// systemd hears the shell is ready (READY=1, kestrel.service's `Type=notify`) once every
    /// output's bar has lit, not at exec: `systemd-analyze` then shows its real start, and the
    /// journal says when the screens first showed it ("first light +N ms"). A screen turned
    /// off (DPMS) has nothing to light: Hyprland answers its presentation feedback only at
    /// its next page flip, and a shell restarted while the screens sleep would otherwise never
    /// be ready (and systemd would end it at its start timeout, again and again).
    pub(crate) fn first_light_check(&mut self) {
        let Some(lit) = self.first_light.as_ref() else {
            return;
        };
        let off = &self.hypr.screens_off;
        let waiting = self
            .outputs
            .iter()
            .filter(|o| !off.contains(&o.name))
            .any(|o| !lit.contains_key(&crate::latency::tag(o.id)));
        if self.outputs.is_empty() || waiting {
            return;
        }
        let shown = self
            .outputs
            .iter()
            .filter(|o| !off.contains(&o.name))
            .count();
        match lit.values().max() {
            Some(last) if shown > 0 => log::info!(
                "first light +{:.0} ms ({shown} screen{}{})",
                crate::latency::since_start(*last).as_secs_f64() * 1e3,
                if shown == 1 { "" } else { "s" },
                if off.is_empty() {
                    ""
                } else {
                    "; the others off"
                }
            ),
            _ => log::info!("ready: every screen is off; nothing to light"),
        }
        crate::watchdog::notify("READY=1");
        self.first_light = None;
    }
}

pub(crate) fn update_inner(app: &mut App, msg: Message) -> Task<Message> {
    match msg {
        m @ (Message::Audio { .. }
        | Message::AudioReady { .. }
        | Message::Net { .. }
        | Message::Bt { .. }
        | Message::Pods { .. }
        | Message::Power { .. }
        | Message::LowSpace(..)
        | Message::FailedUnits(..)
        | Message::RestartNeeded(..)
        | Message::KeyboardLight(..)
        | Message::Backlight(..)
        | Message::Media { .. }
        | Message::MediaReady { .. }
        | Message::Camera { .. }
        | Message::Dictation(_)
        | Message::ScreenShared(_)
        | Message::Ddc { .. }
        | Message::DdcLevel { .. }
        | Message::ArtSettled { .. }
        | Message::Tray { .. }
        | Message::TrayReady { .. }
        | Message::Weather { .. }
        | Message::Updates { .. }
        | Message::System { .. }
        | Message::Locks { .. }
        | Message::Vpn { .. }
        | Message::Effects { .. }
        | Message::Meters { .. }
        | Message::Copied { .. }
        | Message::HistoryKey(_)
        | Message::HistoryRead(_)
        | Message::Hypr { .. }
        | Message::HyprRead { .. }
        | Message::MediaFetched { .. }
        | Message::Entries
        | Message::EntriesReady
        | Message::Notification { .. }
        | Message::NotificationReady { .. }
        | Message::PictureSaved { .. }
        | Message::VolumeStep { .. }
        | Message::Level) => services::handle(app, m),
        m @ (Message::Polkit { .. }
        | Message::WifiAsk { .. }
        | Message::BtAsk { .. }
        | Message::KeyringAsk { .. }
        | Message::OpenWith { .. }
        | Message::FileRequest { .. }
        | Message::FileGone { .. }
        | Message::ScreenshotAsk { .. }
        | Message::WindowClosed { .. }) => agents::handle(app, m),
        m @ (Message::Output { .. }
        | Message::Second
        | Message::Minute
        | Message::WallpaperLoaded { .. }
        | Message::Recoloured { .. }
        | Message::Configured
        | Message::PanelGone { .. }
        | Message::PanelReady(_)
        | Message::CoreInput { .. }
        | Message::Tick
        | Message::FontsReady
        | Message::Expire { .. }
        | Message::Ports(_)
        | Message::Containers(_)
        | Message::Agents(_)
        | Message::Ci(_)
        | Message::FocusAgent(_)
        | Message::NetRate(_)
        | Message::Away(_)
        | Message::CaffeineHeld(_)
        | Message::TintDone(..)
        | Message::Pressure
        | Message::IslandHover(_)
        | Message::CardHover(_)
        | Message::ExpandOsd
        | Message::Clock(_)
        | Message::ClockCard(_)
        | Message::ClocksDue
        | Message::ReloadWallpaper
        | Message::NextWallpaper(_)
        | Message::Live(_)
        | Message::Key(_)
        | Message::KeysTick) => outputs::handle(app, m),
        m @ (Message::Open { .. }
        | Message::BarKey { .. }
        | Message::RuleFor { .. }
        | Message::Close
        | Message::TrayMenu { .. }
        | Message::Panel { .. }
        | Message::Ipc { .. }
        | Message::Command { .. }
        | Message::Asked { .. }
        | Message::Subscribe { .. }
        | Message::Dispatch { .. }
        | Message::Switched(_)
        | Message::WorkspaceScroll { .. }
        | Message::DeviceDone { .. }
        | Message::Change { .. }
        | Message::NetDone { .. }
        | Message::StopRecording
        | Message::CancelDictation
        | Message::RecordWith(..)
        | Message::Shot { .. }
        | Message::Picked(_)
        | Message::ShareReady(_)
        | Message::EditPicture(_)
        | Message::MarkupReady(_)
        | Message::MarkupMade(_)
        | Message::ShootArea(..)
        | Message::ReadArea(..)
        | Message::TextRead(_)
        | Message::QrRead(_)
        | Message::JoinCode(_)
        | Message::PickAt(_)
        | Message::ColourSample(_)
        | Message::CopyColour(..)
        | Message::Break(_)
        | Message::Batch { .. }
        | Message::Failed { .. }
        | Message::Refused(..)
        | Message::AppKilled(..)
        | Message::AppCrashed(..)
        | Message::Session(_)
        | Message::Paste(..)
        | Message::Pasted(..)
        | Message::PasteQueue(_)
        | Message::PasteDone(_)
        | Message::Selected(..)
        | Message::RunningRead(_)
        | Message::MachineRead(..)) => panels::handle(app, m),
        Message::Say(s) => {
            app.say(*s);
            Task::none()
        }
        Message::DigestRead => {
            app.digest_read();
            Task::none()
        }
        Message::SleepTold => {
            app.sleep_told = app.power.slept.as_ref().map(|s| s.woke);
            Task::none()
        }
        Message::Alive => {
            // Held back while a render thread is stuck: a frozen bar or panel restarts the
            // shell as a frozen update loop does.
            crate::watchdog::alive(true);
            // Nothing on screen changed: every surface's view was built again at each ping.
            app.touched = Touched::NONE;
            Task::none()
        }
        Message::TellWhen(ask) => app.tell_when(ask),
        Message::Undo => app.undo(),
        Message::Undone(r) => app.undone(r),
        Message::Told(w) => app.told(w),
        // Its time was read by `update_measured` (`input_time`): a command as any other.
        Message::Sent(_, c) => update_inner(app, Message::Command(c)),
        Message::FirstLit(tag, at) => {
            if let Some(lit) = app.first_light.as_mut() {
                lit.insert(tag, at);
                app.first_light_check();
            }
            app.touched = Touched::NONE;
            Task::none()
        }
        m @ (Message::ConfigFile { .. }
        | Message::ConfigRead { .. }
        | Message::Lua { .. }
        | Message::LuaClick { .. }) => config::handle(app, m),
    }
}
