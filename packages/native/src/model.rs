//! UI-only state shared between views.

/// Top-level views the sidebar swaps into the main pane (`NavView` in `TabBar.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavView {
    Overview,
    Board,
    Automations,
    Agent,
    Archived,
    Sessions,
}
