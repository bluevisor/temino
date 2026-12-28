//! The Wall Display tab: whether your Claude Code sessions go to a screen on
//! the wall, how that goes, and the screens found on this network.

use super::*;

/// The wall display's settings, and what was found; macOS only.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Default)]
pub struct Wall {
    pub on: bool,
    /// How sending goes, in words.
    pub status: String,
    pub found: Vec<Found>,
    /// Why this network can't be looked at.
    pub trouble: Option<String>,
}

/// A display on this network, and whether it's the one sent to.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone)]
pub struct Found {
    pub name: String,
    pub address: String,
    pub current: bool,
}

impl Ui<'_> {
    pub(super) fn wall(&mut self, x: f32, y: f32, width: f32, values: &Values) -> f32 {
        let Some(wall) = &values.wall else { return y };
        let rows = [Row::Wall, Row::Field(Field::Display)];
        let y = self.section(x, y, width, "Wall Display", &rows, values);
        let found: Vec<Row> = match wall.found.len() {
            0 => vec![Row::Looking],
            found => (0..found).map(Row::Found).collect(),
        };
        self.section(x, y, width, "Found on Your Network", &found, values)
    }

    pub(super) fn wall_label<'v>(&self, row: Row, values: &'v Values) -> (&'v str, String) {
        let Some(wall) = &values.wall else { return ("", String::new()) };
        match row {
            Row::Wall => ("Show Claude Code sessions on a wall display", wall.status.clone()),
            Row::Found(index) => {
                let found = &wall.found[index];
                let now = if found.current { "In use · " } else { "" };
                (&found.name, format!("{now}{}", found.address))
            }
            _ => match &wall.trouble {
                Some(why) => ("Can't look for displays", why.clone()),
                None => ("Looking…", "Displays that announce themselves show up here".to_owned()),
            },
        }
    }

    pub(super) fn wall_control(&mut self, rect: Rect, row: Row, values: &Values, right: f32, control_y: f32) {
        let Some(wall) = &values.wall else { return };
        match row {
            Row::Wall => self.toggle(right, rect.y, wall.on, Action::Wall(!wall.on)),
            Row::Found(index) if !wall.found[index].current => {
                self.button(right, control_y, "Use", Action::UseDisplay(index))
            }
            _ => {}
        }
    }
}
