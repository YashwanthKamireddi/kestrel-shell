//! kestrel's design kit (docs/DESIGN.md): `theme`, the tokens, scheme and type every surface
//! draws with, and `ui`, the views built from them. Below the surfaces: it never names the
//! shell's types, and its views are generic over the message a surface sends (`ui::core::View`).

pub mod theme;
pub mod ui;

use kestrel_services as services;
