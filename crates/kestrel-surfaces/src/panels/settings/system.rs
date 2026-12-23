//! Settings › System: one sidebar entry for what is set once or only looked at, each its own
//! page behind a › row (macOS's General pane: About, Software Update, Storage, Date & Time and
//! Login Items are one entry; the QA audit of 2026-12-15's cut list).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::ui::core::View;

/// The page: one › row a page under it, in `Page::under`'s order.
pub(super) fn system_core(cx: &Cx<'_>) -> Vec<View> {
    let s = cx.scheme;
    super::kit::group(
        s,
        Some("This computer"),
        Page::System
            .under()
            .iter()
            .map(|p| super::kit::page_link(s, *p))
            .collect(),
    )
    .into_iter()
    .collect()
}
