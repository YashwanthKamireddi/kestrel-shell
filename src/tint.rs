//! `kestrel tint <kelvin> <percent>`: the screen's tint (night light's warmth, 0 for none, and
//! the brightness of screens without a backlight, 100 for full) as Hyprland's colour matrix
//! (`services::ctm`), held until this process ends. The shell starts it as a transient unit of
//! its own (kestrel-tint.service, `services::toggles`), never as its child: Hyprland puts
//! identity back when the client holding the matrix goes, so a shell restart must not end it.
//!
//! New values come on the session bus (`dev.kestrel.Tint`, `Set(kelvin, percent)`); taking that
//! name tells systemd this unit is ready (`Type=dbus`). Nothing runs between changes: the
//! Wayland thread sleeps in its read and this one in the bus.

use crate::services::{self, ctm, toggles};

struct Api {
    ctm: ctm::Ctm,
}

#[zbus::interface(name = "dev.kestrel.Tint")]
impl Api {
    /// Night light's warmth in kelvin (0: none) and the brightness in percent (100: full).
    fn set(&self, kelvin: u32, percent: u32) {
        log::info!("tint {kelvin} K, {percent} %");
        self.ctm.set(matrix(kelvin, percent));
    }
}

fn matrix(kelvin: u32, percent: u32) -> ctm::Matrix {
    ctm::matrix((kelvin > 0).then_some(kelvin), percent)
}

pub fn main(args: &[String]) -> anyhow::Result<()> {
    let arg = |i: usize| args.get(i).and_then(|a| a.parse::<u32>().ok());
    let (Some(kelvin), Some(percent)) = (arg(0), arg(1)) else {
        eprintln!("kestrel tint <kelvin, 0 for none> <brightness in percent>");
        eprintln!("(the shell runs it as kestrel-tint.service; night light and dim use it)");
        std::process::exit(2);
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(run(kelvin, percent))
}

async fn run(kelvin: u32, percent: u32) -> anyhow::Result<()> {
    let (ctm, closed) = match ctm::Ctm::connect(matrix(kelvin, percent)) {
        Ok(c) => c,
        Err(e @ (ctm::Error::Blocked | ctm::Error::Unsupported)) => {
            // Not restarted (RestartPreventExitStatus): trying again changes nothing.
            log::error!("{e}");
            std::process::exit(toggles::TINT_CANT);
        }
        Err(e) => return Err(e.into()),
    };
    log::info!("tint {kelvin} K, {percent} %");
    let ses = services::dbus::connect(services::dbus::Bus::Session).await?;
    ses.object_server()
        .at(toggles::TINT_OBJECT, Api { ctm })
        .await?;
    let r = ses
        .request_name_with_flags(
            toggles::TINT_BUS,
            zbus::fdo::RequestNameFlags::DoNotQueue.into(),
        )
        .await;
    if !matches!(r, Ok(zbus::fdo::RequestNameReply::PrimaryOwner)) {
        log::error!("{} is held by another kestrel tint", toggles::TINT_BUS);
        std::process::exit(toggles::TINT_CANT);
    }
    let mut closed = std::pin::pin!(closed);
    let mut bus = std::pin::pin!(ses.closed());
    // systemd's watchdog (the unit's `WatchdogUSec`, `services::systemd::run_bus_service`),
    // pinged from the loop that serves the bus.
    let mut beat = crate::watchdog::ticks();
    loop {
        tokio::select! {
            _ = &mut closed => anyhow::bail!("the compositor closed the connection"),
            () = &mut bus => anyhow::bail!("the session bus closed"),
            () = crate::watchdog::beat(&mut beat) => crate::watchdog::notify("WATCHDOG=1"),
        }
    }
}
