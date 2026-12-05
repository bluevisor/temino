//! The themes there are to pick from, and the one in use.
//!
//! The list is read from the themes folder again whenever it's looked at
//! (another window, or you, may have added or removed a file), and each
//! reading can put a theme at another place in it. So the theme in use is
//! found again by its name at every reading, here and nowhere else: a
//! place kept from before a reading would name whatever theme sits there
//! now, and the editor would change or delete that one.

use super::{library, Palette};

pub struct Themes {
    dir: String,
    /// Never empty: the built-in themes are always in it.
    list: Vec<Palette>,
    /// The place of the theme in use in `list`, as last read.
    current: usize,
}

impl Themes {
    /// The themes in `dir` and the built-in ones, with the one called
    /// `name` in use (the first when there's none by that name).
    pub fn load(dir: &str, name: Option<&str>) -> Themes {
        let list = library(dir);
        let current = name.and_then(|name| list.iter().position(|t| t.name == name)).unwrap_or(0);
        Themes { dir: dir.to_owned(), list, current }
    }

    /// Reads the folder again. False when the theme in use is gone from
    /// it: the first theme is in use instead.
    pub fn reload(&mut self) -> bool {
        let name = std::mem::take(&mut self.list[self.current].name);
        self.list = library(&self.dir);
        let found = self.list.iter().position(|t| t.name == name);
        self.current = found.unwrap_or(0);
        found.is_some()
    }

    /// Reads the folder again and puts the theme called `name` in use.
    /// False when there's none: the one in use stays.
    pub fn select(&mut self, name: &str) -> bool {
        self.reload();
        let found = self.list.iter().position(|t| t.name == name);
        self.current = found.unwrap_or(self.current);
        found.is_some()
    }

    /// Reads the folder again and puts the theme `step` places along from
    /// the one in use in use, round the ends.
    pub fn step(&mut self, step: i32) {
        self.reload();
        let count = self.list.len() as i32;
        self.current = (self.current as i32 + step).rem_euclid(count) as usize;
    }

    pub fn current(&self) -> &Palette {
        &self.list[self.current]
    }

    pub fn current_mut(&mut self) -> &mut Palette {
        &mut self.list[self.current]
    }

    /// The place of the theme in use among `all`, for marking it there.
    pub fn index(&self) -> usize {
        self.current
    }

    /// Every theme, as last read.
    pub fn all(&self) -> &[Palette] {
        &self.list
    }

    /// The name of the theme listed before the one in use (its own when
    /// it's the first): where to go when the one in use is deleted.
    pub fn name_before(&self) -> String {
        self.list[self.current.saturating_sub(1)].name.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(test: &str) -> String {
        let dir = std::env::temp_dir().join(format!("temino-themes-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().into_owned()
    }

    fn write(dir: &str, name: &str) {
        std::fs::write(format!("{dir}/{name}.conf"), "background = #101010\nforeground = #f0f0f0\n").unwrap();
    }

    #[test]
    fn the_theme_in_use_is_the_same_one_after_a_file_is_added_before_it() {
        let dir = temp("added");
        write(&dir, "Mine");
        let mut themes = Themes::load(&dir, Some("Mine"));
        let place = themes.index();
        assert_eq!(themes.current().name, "Mine");
        // Another window saves a theme that sorts before it.
        write(&dir, "Earlier");
        assert!(themes.reload());
        assert_eq!(themes.current().name, "Mine");
        assert_eq!(themes.index(), place + 1);
        // Stepping goes from where it is now, not from where it was.
        themes.step(-1);
        assert_eq!(themes.current().name, "Earlier");
        themes.step(1);
        assert_eq!(themes.current().name, "Mine");
    }

    #[test]
    fn a_theme_whose_file_is_gone_gives_way_to_the_first() {
        let dir = temp("gone");
        write(&dir, "Mine");
        write(&dir, "Other");
        let mut themes = Themes::load(&dir, Some("Mine"));
        std::fs::remove_file(format!("{dir}/Mine.conf")).unwrap();
        assert!(!themes.reload());
        assert_eq!(themes.index(), 0);
        assert!(themes.current().file.is_none());
        // A name that isn't there leaves the one in use alone.
        assert!(themes.select("Other"));
        assert!(!themes.select("Mine"));
        assert_eq!(themes.current().name, "Other");
    }

    #[test]
    fn a_name_thats_not_a_themes_starts_on_the_first_and_stepping_wraps() {
        let dir = temp("wrap");
        let mut themes = Themes::load(&dir, Some("No Such Theme"));
        assert_eq!(themes.index(), 0);
        assert_eq!(themes.name_before(), themes.current().name);
        let count = themes.all().len();
        themes.step(-1);
        assert_eq!(themes.index(), count - 1);
        themes.step(1);
        assert_eq!(themes.index(), 0);
        assert_eq!(Themes::load(&dir, None).index(), 0);
    }
}
