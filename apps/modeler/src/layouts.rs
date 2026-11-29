//! The layout of the 3D views: one, two, three or four of them.
//!
//! The four `<viewport-3d>` widgets always exist, each with its own camera.
//! A layout only says which of them are shown and in which place (a
//! slot). The markup puts them in a CSS grid: the grid has a class
//! (`layout-four`...) and each view has a class `slot-N`. A view that is not
//! shown has the class `hidden` (`display: none`): it costs nothing per
//! frame, and it keeps its camera for the next time.

use renderfi::{NodeId, Ui};
use rf_widgets::select;

/// The ids of the views, in their first order: top left, top right,
/// bottom left, bottom right.
pub const VIEW_IDS: [&str; 4] = ["view-top", "view-front", "view-right", "view-persp"];
/// The names of the view types (the values of the type dropdown).
pub const VIEW_TYPES: [&str; 4] = ["top", "front", "right", "persp"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    /// One view.
    Single,
    /// Two views side by side.
    TwoSideBySide,
    /// Two views, one above the other.
    TwoStacked,
    /// One big view on the left, two small ones on the right.
    Three,
    /// Four views in a 2x2 grid.
    Four,
}

impl Layout {
    pub const ALL: [Layout; 5] = [Layout::Single, Layout::TwoSideBySide, Layout::TwoStacked, Layout::Three, Layout::Four];

    /// The name in markup: the dropdown value, the CSS class (`layout-NAME`)
    /// and the end of the menu action (`view.layout.NAME`).
    pub fn name(self) -> &'static str {
        match self {
            Layout::Single => "single",
            Layout::TwoSideBySide => "two-h",
            Layout::TwoStacked => "two-v",
            Layout::Three => "three",
            Layout::Four => "four",
        }
    }

    pub fn from_name(name: &str) -> Option<Layout> {
        Layout::ALL.into_iter().find(|l| l.name() == name)
    }

    /// How many views are shown.
    pub fn count(self) -> usize {
        match self {
            Layout::Single => 1,
            Layout::TwoSideBySide | Layout::TwoStacked => 2,
            Layout::Three => 3,
            Layout::Four => 4,
        }
    }
}

/// Which views are shown, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layouts {
    pub layout: Layout,
    /// The layout that Ctrl+Space goes back to from `Single`.
    pub previous: Layout,
    /// The view (index into [`VIEW_IDS`]) in each place. The first
    /// `layout.count()` places are shown.
    pub slots: [usize; 4],
    /// The view that `Single` shows.
    pub single: usize,
}

impl Default for Layouts {
    fn default() -> Layouts {
        Layouts { layout: Layout::Four, previous: Layout::Four, slots: [0, 1, 2, 3], single: 3 }
    }
}

impl Layouts {
    /// The views on show, in the order of their places.
    pub fn shown(&self) -> Vec<usize> {
        match self.layout {
            Layout::Single => vec![self.single],
            l => self.slots[..l.count()].to_vec(),
        }
    }

    /// The place (0 based) of a view, or None while it is hidden.
    pub fn place(&self, view: usize) -> Option<usize> {
        self.shown().iter().position(|&v| v == view)
    }

    /// Change the layout. `Single` shows `active`. With fewer places the
    /// first ones stay, the others are hidden (and keep their cameras).
    pub fn set(&mut self, layout: Layout, active: usize) {
        if layout == self.layout {
            return;
        }
        if self.layout != Layout::Single {
            self.previous = self.layout;
        }
        if layout == Layout::Single {
            self.single = active;
        }
        self.layout = layout;
    }

    /// Ctrl+Space: `view` fills the area, or the layout from before comes back.
    pub fn toggle_maximize(&mut self, view: usize) {
        if self.layout == Layout::Single {
            let back = self.previous;
            self.set(back, view);
        } else {
            self.set(Layout::Single, view);
        }
    }

    /// The type dropdown of a place was set to `wanted`: that view takes
    /// the place. A view that is shown elsewhere swaps places with it.
    pub fn pick(&mut self, from: usize, wanted: usize) {
        if self.layout == Layout::Single {
            self.single = wanted;
            return;
        }
        let (Some(a), Some(b)) = (self.slots.iter().position(|&v| v == from), self.slots.iter().position(|&v| v == wanted)) else { return };
        self.slots.swap(a, b);
    }
}

/// Show `layouts` in the UI: the grid class, the slot and hidden classes of
/// the views, and the layout dropdown. Returns the views on show.
pub fn apply(ui: &mut Ui, layouts: &Layouts) -> Vec<NodeId> {
    if let Some(grid) = ui.find("views-grid") {
        for l in Layout::ALL {
            let _ = ui.set_class(grid, &format!("layout-{}", l.name()), l == layouts.layout);
        }
    }
    let mut shown = Vec::new();
    for (i, id) in VIEW_IDS.iter().enumerate() {
        let Some(node) = ui.find(id) else { continue };
        let place = layouts.place(i);
        let _ = ui.set_class(node, "hidden", place.is_none());
        for n in 0..4 {
            let _ = ui.set_class(node, &format!("slot-{}", n + 1), place == Some(n));
        }
        if place.is_some() {
            shown.push(node);
        }
    }
    if let Some(sel) = ui.find("layout-select")
        && select::value(ui, sel) != layouts.layout.name()
    {
        let _ = select::set_value(ui, sel, layouts.layout.name());
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_and_toggling() {
        let mut l = Layouts::default();
        assert_eq!(l.shown(), vec![0, 1, 2, 3]);
        l.set(Layout::Three, 3);
        assert_eq!(l.shown(), vec![0, 1, 2]);
        // the maximize goes to the view and back to the layout from before
        l.toggle_maximize(1);
        assert_eq!((l.layout, l.shown()), (Layout::Single, vec![1]));
        l.toggle_maximize(1);
        assert_eq!((l.layout, l.shown()), (Layout::Three, vec![0, 1, 2]));
        // a hidden view takes the place of a shown one
        l.pick(2, 3);
        assert_eq!(l.shown(), vec![0, 1, 3]);
        // a shown view swaps with another shown view
        l.pick(0, 1);
        assert_eq!(l.shown(), vec![1, 0, 3]);
        l.set(Layout::Single, 0);
        l.pick(0, 2);
        assert_eq!(l.shown(), vec![2]);
        // from Single by the menu to another layout: Ctrl+Space then maximizes again
        l.set(Layout::TwoStacked, 2);
        l.toggle_maximize(0);
        l.toggle_maximize(0);
        assert_eq!(l.layout, Layout::TwoStacked);
    }
}
