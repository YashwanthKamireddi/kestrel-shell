//! Every message to the shell, routed to the part that handles it.

use super::*;

mod agents;
mod config;
mod outputs;
mod panels;
mod services;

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
        | Message::KeyboardLight(..)
        | Message::Media { .. }
        | Message::MediaReady { .. }
        | Message::Camera { .. }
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
        | Message::Meters { .. }
        | Message::Copied { .. }
        | Message::Hypr { .. }
        | Message::HyprRead { .. }
        | Message::MediaFetched { .. }
        | Message::HyprReady { .. }
        | Message::Entries
        | Message::EntriesReady
        | Message::Notification { .. }
        | Message::NotificationReady { .. }
        | Message::PictureSaved { .. }
        | Message::VolumeStep { .. }
        | Message::Level { .. }) => services::handle(app, m),
        m @ (Message::Polkit { .. }
        | Message::WifiAsk { .. }
        | Message::BtAsk { .. }
        | Message::KeyringAsk { .. }
        | Message::OpenWith { .. }
        | Message::FileRequest { .. }
        | Message::FileGone { .. }
        | Message::WindowClosed { .. }) => agents::handle(app, m),
        m @ (Message::Output { .. }
        | Message::Second
        | Message::Minute
        | Message::WallpaperLoaded { .. }
        | Message::Recoloured { .. }
        | Message::Configured
        | Message::PanelGone { .. }
        | Message::CoreInput { .. }
        | Message::Breathe
        | Message::FontsReady
        | Message::Expire { .. }
        | Message::Plugged(_)
        | Message::Ports(_)
        | Message::Containers(_)
        | Message::NetRate(_)
        | Message::Away(_)
        | Message::CaffeineHeld(_)
        | Message::Pressure
        | Message::OpenDrive(..)
        | Message::IslandHover(_)
        | Message::CardHover(_)
        | Message::ExpandOsd
        | Message::Clock(_)
        | Message::ClockCard(_)
        | Message::ClocksDue
        | Message::ReloadWallpaper
        | Message::Live(_)
        | Message::WallpaperFade
        | Message::WifiLight
        | Message::Key(_)
        | Message::KeysTick) => outputs::handle(app, m),
        m @ (Message::Toggle { .. }
        | Message::BarKey { .. }
        | Message::ControlAt { .. }
        | Message::SettingsAt { .. }
        | Message::RuleFor { .. }
        | Message::Close
        | Message::TrayExpand
        | Message::TrayMenu { .. }
        | Message::Panel { .. }
        | Message::Ipc { .. }
        | Message::Dispatch { .. }
        | Message::DeviceDone { .. }
        | Message::Change { .. }
        | Message::NetDone { .. }
        | Message::StopRecording
        | Message::Shot { .. }
        | Message::Picked(_)
        | Message::ShareReady(_)
        | Message::ShootArea(..)
        | Message::ReadArea(..)
        | Message::TextRead(_)
        | Message::PickAt(_)
        | Message::ColourSample(_)
        | Message::CopyColour(..)
        | Message::Batch { .. }) => panels::handle(app, m),
        Message::Alive => {
            crate::watchdog::notify("WATCHDOG=1");
            // Nothing on screen changed: every surface's view was built again every 10 s.
            app.touched = Touched::NONE;
            Task::none()
        }
        m @ (Message::ConfigFile { .. }
        | Message::ConfigRead { .. }
        | Message::Lua { .. }
        | Message::LuaClick { .. }) => config::handle(app, m),
    }
}
