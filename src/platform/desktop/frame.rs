//! Where a window is, kept for the next launch and for cascading new
//! windows. winit places a new window (`with_position`) by its content's
//! top left on macOS and by its frame's elsewhere, and reports both; saving
//! the other one makes a restored window creep up a title bar's height
//! every launch. `Placement` is only ever the one winit places by.

use winit::dpi::{LogicalPosition, LogicalSize};
use winit::window::{Window, WindowAttributes};

/// Where `with_position` puts a window and its content's size, in the
/// screen's points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Placement {
    /// Where `window` is now (`scale`: its physical pixels per point).
    pub(super) fn of(window: &Window, scale: f64) -> Option<Placement> {
        let position = if cfg!(target_os = "macos") { window.inner_position() } else { window.outer_position() };
        let position = position.ok()?.to_logical::<f64>(scale);
        let size = window.inner_size().to_logical::<f64>(scale);
        Some(Placement { x: position.x, y: position.y, width: size.width, height: size.height })
    }

    /// The same size, `by` points down and right.
    pub(super) fn cascade(self, by: f64) -> Placement {
        Placement { x: self.x + by, y: self.y + by, ..self }
    }

    /// A new window's attributes, placed here.
    pub(super) fn apply(self, attributes: WindowAttributes) -> WindowAttributes {
        attributes
            .with_position(LogicalPosition::new(self.x, self.y))
            .with_inner_size(LogicalSize::new(self.width, self.height))
    }

    /// As the settings file keeps it: "x,y,width,height".
    pub(super) fn to_setting(self) -> String {
        format!("{:.0},{:.0},{:.0},{:.0}", self.x, self.y, self.width, self.height)
    }

    /// Read back from the settings file; None for anything too small to use.
    pub(super) fn from_setting(setting: &str) -> Option<Placement> {
        let parts: Vec<f64> = setting.split(',').filter_map(|part| part.parse().ok()).collect();
        match parts[..] {
            [x, y, width, height] if width >= 200.0 && height >= 120.0 => Some(Placement { x, y, width, height }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placement_survives_the_settings_file() {
        let placement = Placement { x: -40.0, y: 136.0, width: 900.0, height: 600.0 };
        assert_eq!(Placement::from_setting(&placement.to_setting()), Some(placement));
        assert_eq!(placement.cascade(26.0).to_setting(), "-14,162,900,600");
        assert_eq!(Placement::from_setting("10,10,100,600"), None, "too narrow");
        assert_eq!(Placement::from_setting("10,10,900"), None);
    }
}
