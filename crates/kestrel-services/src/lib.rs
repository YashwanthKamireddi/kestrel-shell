//! kestrel-services: everything kestrel reads from or tells the system, with no UI code.
//!
//! Each service talks to its source directly (sockets, D-Bus, sysfs) and exposes a `stream()` of
//! full state snapshots plus async commands. None spawns helper processes for data, except where
//! a module documents it (clipboard history, update checks, night light), and only on demand.

pub mod about;
pub mod airpods;
pub mod appchooser;
pub mod apps;
pub mod audio;
pub mod autostart;
pub mod away;
pub mod bluetooth;
pub mod browser_host;
pub mod camera;
pub mod clipboard;
pub mod clips;
pub mod clock;
pub mod compositor;
pub mod containers;
pub mod dbus;
pub mod ddc;
pub mod defaults;
pub mod disks;
pub mod displays;
pub mod filechooser;
pub mod files;
pub mod gsettings;
pub mod health;
pub mod housekeeping;
pub mod hyprland;
pub mod icons;
pub mod idle;
pub mod idle_notify;
pub mod keyring;
pub mod keys;
pub mod level;
pub mod logind;
pub mod lyrics;
pub mod meters;
pub mod mpris;
pub mod netspeed;
pub mod network;
pub mod notifications;
pub mod ocr;
pub mod open;
pub mod pacman;
pub mod pipewire;
pub mod polkit;
pub mod portal;
pub mod ports;
pub mod power;
pub mod pressure;
pub mod previews;
pub mod rates;
pub mod recent;
pub mod region;
pub mod rtkit;
pub mod screensaver;
pub mod screenshot;
pub mod search;
pub mod session;
pub mod sounds;
pub mod stale;
pub mod stream;
pub mod system;
pub mod systemd;
pub mod thumbnails;
pub mod timedate;
pub mod toggles;
pub mod trash;
pub mod tray;
pub mod updates;
pub mod vpn;
pub mod wallpapers;
pub mod web;
pub mod xdg;

#[cfg(test)]
mod sim;
