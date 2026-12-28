use super::*;
use crate::resume::Kind;

impl App {
    /// Reopens the tabs open at the last quit, each with its panes in their
    /// directories, its name and its color; or one new tab.
    pub(super) fn restore_tabs(&mut self) -> Result<(), String> {
        let saved = std::fs::read_to_string(tabs_path()).unwrap_or_default();
        let mut active = 0;
        // The panes that came back under the key they were saved with.
        let mut keyed: Vec<PaneId> = Vec::new();
        for line in saved.lines() {
            // active?, color, panes, name, mark, panes' names — separated
            // by tabs.
            let mut fields = line.splitn(6, '\t');
            let (Some(current), Some(color), Some(layout), name, mark, names) =
                (fields.next(), fields.next(), fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let mut focus = None;
            let root = self.restore_node(&mut layout.split(LAYOUT_SEPARATOR), &mut focus, &mut keyed)?;
            let mut leaves = Vec::new();
            root.leaves(&mut leaves);
            let mut tab = self.tabs.tab_of_tree(root, focus.unwrap_or(leaves[0]));
            tab.name = name.filter(|n| !n.is_empty()).map(str::to_owned);
            tab.color = color.parse().ok().filter(|&c: &usize| c < TAB_COLORS.len());
            tab.mark = mark.and_then(Mark::from_code);
            for (key, name) in read_names(names.unwrap_or_default()) {
                let pane = self.panes.iter_mut().find(|pane| pane.key == key && leaves.contains(&pane.id));
                if let Some(pane) = pane {
                    pane.name = Some(name);
                }
            }
            let index = self.tabs.add(tab);
            if current == "*" {
                active = index;
            }
        }
        if self.tabs.is_empty() {
            return self.new_tab();
        }
        let restore_output = crate::setting("restore_output").as_deref() != Some("off");
        let saved = self.saved_names(&keyed);
        for (id, name) in &saved {
            if let Some(pane) = self.pane(*id) {
                if restore_output {
                    pane.session.restore_blocks(&format!("{}/{name}", sessions_dir()));
                }
                pane.restore_history(&format!("{}/{name}", pane_history_dir()));
            }
        }
        // Read once: a crash before the next quit mustn't run these again
        // in panes that by then hold something else.
        let resumes = std::fs::read_to_string(resume_path()).unwrap_or_default();
        let _ = std::fs::remove_file(resume_path());
        for (name, kind, line) in read_resumes(&resumes) {
            let pane = saved.iter().find(|(_, saved)| *saved == name).map(|&(id, _)| id);
            if let Some(pane) = pane.filter(|_| kind.enabled()).and_then(|id| self.pane(id)) {
                pane.run_when_ready(line);
            }
        }
        self.switch_tab(active);
        Ok(())
    }
    /// Every shell pane, tab by tab, in the order the tabs file lists them:
    /// viewers and tabs of viewers alone left out, as `save_tabs` leaves
    /// them out, so the numbers match the panes they reopen as.
    pub(super) fn saved_panes(&self) -> Vec<PaneId> {
        self.tabs.saved_panes()
    }
    /// What each saved pane's own files are called: its key (see
    /// `key_name`), which no other pane has and which it keeps when panes
    /// before it close or tabs are reordered. A pane restored from a tabs
    /// file that has no keys yet (an older build's; `keyed` lists the panes
    /// that did come back with one) goes by its number among the saved
    /// panes, as those files did.
    fn saved_names(&self, keyed: &[PaneId]) -> Vec<(PaneId, String)> {
        let key = |id: PaneId| self.panes.iter().find(|pane| pane.id == id).map(|pane| pane.key);
        self.saved_panes()
            .into_iter()
            .enumerate()
            .filter_map(|(index, id)| {
                let name = if keyed.contains(&id) { key_name(key(id)?) } else { index.to_string() };
                Some((id, name))
            })
            .collect()
    }
    /// Every saved pane with its key's name, for writing its files.
    fn keyed_names(&self) -> Vec<(PaneId, String)> {
        let all = self.saved_panes();
        self.saved_names(&all)
    }
    /// Each pane's finished blocks and own history, for `restore_tabs` to
    /// bring back. The history is kept even with output restore off: it's
    /// what you typed, not what programs printed.
    pub(super) fn save_sessions(&mut self) {
        if !self.primary {
            return;
        }
        let history = pane_history_dir();
        let _ = std::fs::remove_dir_all(&history);
        crate::create_private_dir(&crate::settings_dir());
        crate::create_private_dir(&history);
        let names = self.keyed_names();
        for (id, name) in &names {
            if let Some(pane) = self.pane(*id) {
                pane.save_history(&format!("{history}/{name}"));
            }
        }
        let resumes: Vec<(String, Kind, String)> = names
            .iter()
            .filter_map(|(id, name)| {
                let (kind, line) = self.pane(*id)?.resume().filter(|(kind, _)| kind.enabled())?;
                Some((name.clone(), kind, line))
            })
            .collect();
        if resumes.is_empty() {
            let _ = std::fs::remove_file(resume_path());
        } else {
            crate::write_private(&resume_path(), write_resumes(&resumes));
        }
        let dir = sessions_dir();
        let _ = std::fs::remove_dir_all(&dir);
        if crate::setting("restore_output").as_deref() == Some("off") {
            return;
        }
        crate::create_private_dir(&crate::settings_dir());
        crate::create_private_dir(&dir);
        for (id, name) in &names {
            if let Some(pane) = self.pane(*id) {
                pane.session.save_blocks(&format!("{dir}/{name}"));
            }
        }
    }
    /// Rebuilds one node written by `save_node`, opening its panes.
    pub(super) fn restore_node<'a>(
        &mut self,
        tokens: &mut impl Iterator<Item = &'a str>,
        focus: &mut Option<PaneId>,
        keyed: &mut Vec<PaneId>,
    ) -> Result<Node, String> {
        read_node(tokens, focus, &mut |cwd, key| {
            let id = self.make_pane_in(cwd)?;
            // Its key comes back with it, unless another pane already has
            // that key (a tabs file changed by hand): then it's a new pane.
            let taken = |key: u64| self.panes.iter().any(|pane| pane.id != id && pane.key == key);
            if let Some(key) = key.filter(|&key| !taken(key)) {
                if let Some(pane) = self.pane(id) {
                    pane.key = key;
                }
                keyed.push(id);
            }
            Ok(id)
        })
    }
    /// Writes the tabs down for `restore_tabs`.
    pub(super) fn save_tabs(&self) {
        if !self.primary {
            return;
        }
        let lines: String = self
            .tabs
            .iter()
            .enumerate()
            // The Settings tab isn't reopened, nor viewers.
            .filter(|&(index, _)| self.tabs.is_saved(index))
            .map(|(index, tab)| {
                let mut layout = Vec::new();
                self.save_node(&tab.root, tab.focus, &mut layout);
                let layout = layout.join(&LAYOUT_SEPARATOR.to_string());
                let current = if index == self.tabs.active() { "*" } else { "" };
                let color = tab.color.map(|c| c.to_string()).unwrap_or_default();
                let name = tab.name.as_deref().unwrap_or("");
                let mark = tab.mark.map_or("", Mark::code);
                let mut leaves = Vec::new();
                tab.root.leaves(&mut leaves);
                let panes = self.panes.iter().filter(|pane| leaves.contains(&pane.id));
                let names = write_names(panes.filter_map(|pane| Some((pane.key, pane.name.as_deref()?))));
                format!("{current}\t{color}\t{layout}\t{name}\t{mark}\t{names}\n")
            })
            .collect();
        crate::create_private_dir(&crate::settings_dir());
        crate::write_private(&tabs_path(), lines);
    }
    /// Writes one node down for `restore_node`, see `write_node`.
    pub(super) fn save_node(&self, node: &Node, focus: PaneId, out: &mut Vec<String>) {
        let cwd = |id: PaneId| self.panes.iter().find(|p| p.id == id).map_or("", |p| p.session.cwd.as_str());
        let key = |id: PaneId| self.panes.iter().find(|p| p.id == id).map(|p| p.key);
        write_node(node, focus, &|id| self.is_viewer(id), &cwd, &key, out);
    }
    pub(super) fn is_viewer(&self, id: PaneId) -> bool {
        self.tabs.is_viewer(id)
    }
    /// Whether anything in a viewer is unsaved, warning about it the first
    /// time it's asked, so that the second Quit goes ahead.
    pub(super) fn unsaved_blocks_quit(&mut self) -> bool {
        let unsaved: Vec<&mut Viewer> = self.viewers.iter_mut().filter(|v| v.dirty && !v.close_armed).collect();
        if unsaved.is_empty() {
            return false;
        }
        let names: Vec<String> = unsaved.iter().map(|v| v.title.clone()).collect();
        for viewer in unsaved {
            viewer.close_armed = true;
        }
        let message = format!("Unsaved: {}. Quit again to discard.", names.join(", "));
        self.ctx.toast = Some((message, Instant::now() + Duration::from_secs(5)));
        self.dirty = true;
        true
    }
}

/// A pane's key as its files are named and its token starts: sixteen hex
/// digits, so it can't be taken for a pane's number or a directory.
pub(super) fn key_name(key: u64) -> String {
    format!("{key:016x}")
}

/// A pane token's key and directory: `00c0ffee00c0ffee:/home/you`. A
/// token with no key (an older build's) is all directory.
fn split_key(token: &str) -> (Option<u64>, &str) {
    match token.split_once(':') {
        Some((key, cwd)) if key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit()) => {
            (u64::from_str_radix(key, 16).ok(), cwd)
        }
        _ => (None, token),
    }
}

/// The names you gave a tab's panes, each after its pane's key.
fn write_names<'a>(names: impl Iterator<Item = (u64, &'a str)>) -> String {
    let names: Vec<String> = names.map(|(key, name)| format!("{}:{name}", key_name(key))).collect();
    names.join(&LAYOUT_SEPARATOR.to_string())
}

fn read_names(field: &str) -> Vec<(u64, String)> {
    let names = field.split(LAYOUT_SEPARATOR).map(split_key);
    names.filter_map(|(key, name)| Some((key?, name.to_owned()))).filter(|(_, name)| !name.is_empty()).collect()
}

/// Rebuilds one node written by `write_node`, opening each pane with
/// `open` in its directory (None when that's gone) under its key (None
/// when it was saved without one). A bare directory (the
/// older format, one pane a tab) is a focused pane.
pub(super) fn read_node<'a>(
    tokens: &mut impl Iterator<Item = &'a str>,
    focus: &mut Option<PaneId>,
    open: &mut impl FnMut(Option<String>, Option<u64>) -> Result<PaneId, String>,
) -> Result<Node, String> {
    let token = tokens.next().unwrap_or("");
    let axis = match token.get(..1) {
        Some("R") => Some(Axis::Row),
        Some("C") => Some(Axis::Column),
        _ => None,
    };
    if let (Some(axis), Ok(ratio)) = (axis, token.get(1..).unwrap_or("").parse::<f32>()) {
        let first = Box::new(read_node(tokens, focus, open)?);
        let second = Box::new(read_node(tokens, focus, open)?);
        return Ok(Node::Split { axis, ratio: ratio.clamp(0.05, 0.95), first, second });
    }
    let (focused, cwd) = match token.get(..1) {
        Some("F") => (true, token.get(1..).unwrap_or("")),
        Some("P") => (false, token.get(1..).unwrap_or("")),
        _ => (true, token),
    };
    let (key, cwd) = split_key(cwd);
    let cwd = Some(cwd.to_owned()).filter(|d| std::path::Path::new(d).is_dir());
    let id = open(cwd, key)?;
    if focused && focus.is_none() {
        *focus = Some(id);
    }
    Ok(Node::Leaf(id))
}

/// A node in prefix order: `R`/`C` and the ratio for a split, then its
/// two sides; `F` (focused) or `P`, the pane's key and `:` when it has
/// one, and the directory (`cwd`) for a pane.
/// Viewers aren't written; a split with one on a side is its other side.
pub(super) fn write_node<'a>(
    node: &Node,
    focus: PaneId,
    is_viewer: &impl Fn(PaneId) -> bool,
    cwd: &impl Fn(PaneId) -> &'a str,
    key: &impl Fn(PaneId) -> Option<u64>,
    out: &mut Vec<String>,
) {
    match node {
        Node::Leaf(id) => {
            let key = key(*id).map(|key| key_name(key) + ":").unwrap_or_default();
            out.push(format!("{}{key}{}", if *id == focus { 'F' } else { 'P' }, cwd(*id)));
        }
        Node::Split { first, second, .. } if !node_has_shell(first, is_viewer) => {
            write_node(second, focus, is_viewer, cwd, key, out)
        }
        Node::Split { first, second, .. } if !node_has_shell(second, is_viewer) => {
            write_node(first, focus, is_viewer, cwd, key, out)
        }
        Node::Split { axis, ratio, first, second } => {
            out.push(format!("{}{ratio}", if *axis == Axis::Row { 'R' } else { 'C' }));
            write_node(first, focus, is_viewer, cwd, key, out);
            write_node(second, focus, is_viewer, cwd, key, out);
        }
    }
}

/// Whether a part of a tab has a shell pane in it, not only viewers.
pub(super) fn node_has_shell(node: &Node, is_viewer: &impl Fn(PaneId) -> bool) -> bool {
    let mut leaves = Vec::new();
    node.leaves(&mut leaves);
    leaves.iter().any(|&id| !is_viewer(id))
}

/// What each pane was running at the last quit, for `restore_tabs`.
pub(super) fn resume_path() -> String {
    format!("{}/resume", crate::settings_dir())
}

/// A line a pane: its files' name (see `saved_names`), the setting that
/// brings it back (`Kind::code`), then the command line.
pub(super) fn write_resumes(resumes: &[(String, Kind, String)]) -> String {
    resumes.iter().map(|(name, kind, line)| format!("{name}\t{}\t{line}\n", kind.code())).collect()
}

pub(super) fn read_resumes(text: &str) -> Vec<(String, Kind, String)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            // A key's name, or a number from before panes had keys.
            let name = fields.next().filter(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_hexdigit()))?;
            let kind = Kind::from_code(fields.next()?)?;
            let line = fields.next().filter(|line| !line.trim().is_empty())?;
            Some((name.to_owned(), kind, line.to_owned()))
        })
        .collect()
}

/// Where each pane's output is kept between launches.
pub(super) fn sessions_dir() -> String {
    format!("{}/sessions", crate::settings_dir())
}

/// Where each pane's own Up/Down history is kept between launches.
pub(super) fn pane_history_dir() -> String {
    format!("{}/pane_history", crate::settings_dir())
}

pub(super) fn tabs_path() -> String {
    format!("{}/tabs", crate::settings_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(node: &Node) -> String {
        match node {
            Node::Leaf(id) => id.to_string(),
            Node::Split { axis, ratio, first, second } => {
                let axis = if *axis == Axis::Row { 'R' } else { 'C' };
                format!("{axis}{ratio}({},{})", shape(first), shape(second))
            }
        }
    }

    fn split(axis: Axis, ratio: f32, first: Node, second: Node) -> Node {
        Node::Split { axis, ratio, first: Box::new(first), second: Box::new(second) }
    }

    /// A tab's layout field as `save_tabs` writes it.
    fn save(node: &Node, focus: u64, viewers: &[u64], cwd: &dyn Fn(u64) -> String) -> String {
        let mut ids = Vec::new();
        node.leaves(&mut ids);
        let cwds: Vec<(PaneId, String)> = ids.into_iter().map(|id| (id, cwd(id.0))).collect();
        let lookup = |id: PaneId| cwds.iter().find(|(i, _)| *i == id).map_or("", |(_, d)| d.as_str());
        let mut out = Vec::new();
        write_node(node, PaneId(focus), &|id| viewers.contains(&id.0), &lookup, &|_| None, &mut out);
        out.join(&LAYOUT_SEPARATOR.to_string())
    }

    /// Reads a layout field back as `restore_tabs` does, numbering the new
    /// panes from 100 and noting the directory each was opened in.
    fn restore(layout: &str) -> (Result<Node, String>, Option<PaneId>, Vec<Option<String>>) {
        let mut opened = Vec::new();
        let mut focus = None;
        let node = read_node(&mut layout.split(LAYOUT_SEPARATOR), &mut focus, &mut |cwd, _| {
            opened.push(cwd);
            Ok(PaneId(99 + opened.len() as u64))
        });
        (node, focus, opened)
    }

    /// Real directories for panes to be in, under the temp dir.
    fn dirs(test: &str, count: usize) -> Vec<String> {
        let base = std::env::temp_dir().join(format!("temino-persist-{test}-{}", std::process::id()));
        (0..count)
            .map(|i| {
                let dir = base.join(format!("pane {i}"));
                std::fs::create_dir_all(&dir).unwrap();
                dir.to_str().unwrap().to_owned()
            })
            .collect()
    }

    #[test]
    fn panes_names_come_back_by_key() {
        let names = [(7, "api: logs"), (0xc0ffee, "tests")];
        let field = write_names(names.into_iter());
        assert_eq!(read_names(&field), [(7, "api: logs".to_owned()), (0xc0ffee, "tests".to_owned())]);
        // A tabs file from before panes had names.
        assert_eq!(read_names(""), []);
    }

    #[test]
    fn panes_are_written_in_prefix_order_with_ratios_and_focus() {
        let root = split(Axis::Row, 0.3, leaf(1), split(Axis::Column, 0.7, leaf(2), leaf(3)));
        let layout = save(&root, 2, &[], &|id| format!("/dir{id}"));
        assert_eq!(layout, "R0.3\u{1f}P/dir1\u{1f}C0.7\u{1f}F/dir2\u{1f}P/dir3");
        // A pane whose directory isn't known yet is still written.
        assert_eq!(save(&leaf(4), 4, &[], &|_| String::new()), "F");
    }

    #[test]
    fn a_split_tab_comes_back_with_its_layout_directories_and_focus() {
        let dirs = dirs("roundtrip", 4);
        // (1 over 2) | (3 | 4), focus on 3.
        let root =
            split(Axis::Row, 0.25, split(Axis::Column, 0.6, leaf(1), leaf(2)), split(Axis::Row, 0.5, leaf(3), leaf(4)));
        let layout = save(&root, 3, &[], &|id| dirs.get(id as usize - 1).cloned().unwrap_or_default());
        let (node, focus, opened) = restore(&layout);
        let node = node.unwrap();
        assert_eq!(shape(&node), "R0.25(C0.6(100,101),R0.5(102,103))");
        assert_eq!(focus, Some(PaneId(102)));
        assert_eq!(opened, dirs.iter().cloned().map(Some).collect::<Vec<_>>());
        // And it writes the same again.
        let again = save(&node, 102, &[], &|id| dirs.get(id.wrapping_sub(100) as usize).cloned().unwrap_or_default());
        assert_eq!(again, layout);
    }

    #[test]
    fn viewers_are_left_out_and_their_sibling_takes_the_split() {
        // 1 | (viewer 2 over (3 | viewer 4)): only panes 1 and 3 are shells.
        let root =
            split(Axis::Row, 0.4, leaf(1), split(Axis::Column, 0.5, leaf(2), split(Axis::Row, 0.5, leaf(3), leaf(4))));
        let layout = save(&root, 1, &[2, 4], &|id| format!("/d{id}"));
        assert_eq!(layout, "R0.4\u{1f}F/d1\u{1f}P/d3");
        // A branch of viewers alone drops out whole.
        let root = split(Axis::Column, 0.5, split(Axis::Row, 0.5, leaf(5), leaf(6)), leaf(7));
        assert_eq!(save(&root, 5, &[5, 6], &|id| format!("/d{id}")), "P/d7");
        let is_viewer = |id: PaneId| [5, 6].contains(&id.0);
        assert!(node_has_shell(&root, &is_viewer));
        assert!(!node_has_shell(&split(Axis::Row, 0.5, leaf(5), leaf(6)), &is_viewer));
    }

    #[test]
    fn a_pane_whose_directory_is_gone_opens_in_the_default_one() {
        let dirs = dirs("gone", 1);
        let missing = format!("{}/nope", dirs[0]);
        let (node, focus, opened) = restore(&format!("C0.5\u{1f}P{missing}\u{1f}F{}", dirs[0]));
        assert_eq!(shape(&node.unwrap()), "C0.5(100,101)");
        assert_eq!(opened, [None, Some(dirs[0].clone())]);
        assert_eq!(focus, Some(PaneId(101)));
        // So does a pane saved before its directory was known.
        let (_, _, opened) = restore("F");
        assert_eq!(opened, [None]);
    }

    #[test]
    fn a_tab_from_the_one_pane_format_is_a_focused_pane() {
        let dirs = dirs("old", 1);
        let (node, focus, opened) = restore(&dirs[0]);
        assert_eq!(shape(&node.unwrap()), "100");
        assert_eq!(focus, Some(PaneId(100)));
        assert_eq!(opened, [Some(dirs[0].clone())]);
    }

    #[test]
    fn focus_goes_to_the_first_focused_pane_or_none() {
        let (_, focus, _) = restore("R0.5\u{1f}P\u{1f}P");
        assert_eq!(focus, None);
        let (_, focus, _) = restore("R0.5\u{1f}P\u{1f}C0.5\u{1f}F\u{1f}F");
        assert_eq!(focus, Some(PaneId(101)));
    }

    #[test]
    fn ratios_out_of_range_are_brought_back_in() {
        let (node, _, _) = restore("R7\u{1f}P\u{1f}C-1\u{1f}P\u{1f}P");
        assert_eq!(shape(&node.unwrap()), "R0.95(100,C0.05(101,102))");
        // A split letter without a number is a pane in that directory.
        let (node, _, opened) = restore("Rx");
        assert_eq!(shape(&node.unwrap()), "100");
        assert_eq!(opened, [None]);
    }

    #[test]
    fn a_pane_that_cant_open_fails_the_restore() {
        let mut focus = None;
        let mut tokens = "R0.5\u{1f}F\u{1f}P".split(LAYOUT_SEPARATOR);
        let mut count = 0;
        let result = read_node(&mut tokens, &mut focus, &mut |_, _| {
            count += 1;
            if count == 2 {
                Err("no pty".to_owned())
            } else {
                Ok(PaneId(count))
            }
        });
        assert_eq!(result.err().as_deref(), Some("no pty"));
    }

    #[test]
    fn what_panes_ran_is_written_and_read_back() {
        let resumes = vec![
            (key_name(0xc0ffee), Kind::Program, "claude-max --resume 1234-abcd".to_owned()),
            (key_name(u64::MAX), Kind::Server, "npm run dev".to_owned()),
        ];
        let text = write_resumes(&resumes);
        assert_eq!(text, "0000000000c0ffee\tP\tclaude-max --resume 1234-abcd\nffffffffffffffff\tS\tnpm run dev\n");
        assert_eq!(read_resumes(&text), resumes);
        // Damaged or unknown lines are skipped, not run.
        let damaged = "x\tP\tls\n1\tZ\tls\n2\tP\t \nclaude\n4\tP\tvim a\tb\n";
        assert_eq!(read_resumes(damaged), [("4".to_owned(), Kind::Program, "vim a\tb".to_owned())]);
    }

    #[test]
    fn a_damaged_layout_opens_a_pane_instead_of_crashing() {
        // An empty layout field (`*\t\t\tname`), and a split cut off before its second side.
        let (node, _, _) = restore("");
        assert_eq!(shape(&node.unwrap()), "100");
        let (node, _, _) = restore("R0.5\u{1f}F");
        assert_eq!(shape(&node.unwrap()), "R0.5(100,101)");
    }

    #[test]
    fn a_panes_key_is_written_before_its_directory_and_read_back() {
        let dirs = dirs("keys", 2);
        let root = split(Axis::Row, 0.5, leaf(1), leaf(2));
        let cwd = |id: PaneId| dirs[id.0 as usize - 1].as_str();
        let key = |id: PaneId| Some([0xc0ffee, u64::MAX][id.0 as usize - 1]);
        let mut out = Vec::new();
        write_node(&root, PaneId(2), &|_| false, &cwd, &key, &mut out);
        let layout = out.join(&LAYOUT_SEPARATOR.to_string());
        assert_eq!(layout, format!("R0.5\u{1f}P0000000000c0ffee:{}\u{1f}Fffffffffffffffff:{}", dirs[0], dirs[1]));
        let mut opened = Vec::new();
        let mut focus = None;
        let node = read_node(&mut layout.split(LAYOUT_SEPARATOR), &mut focus, &mut |cwd, key| {
            opened.push((cwd, key));
            Ok(PaneId(opened.len() as u64))
        });
        assert_eq!(shape(&node.unwrap()), "R0.5(1,2)");
        assert_eq!(opened, [(Some(dirs[0].clone()), Some(0xc0ffee)), (Some(dirs[1].clone()), Some(u64::MAX))]);
        assert_eq!(focus, Some(PaneId(2)));
    }

    #[test]
    fn only_sixteen_hex_digits_and_a_colon_are_a_key() {
        assert_eq!(split_key("0000000000c0ffee:/home/you"), (Some(0xc0ffee), "/home/you"));
        // A pane saved before its directory was known.
        assert_eq!(split_key("0000000000c0ffee:"), (Some(0xc0ffee), ""));
        // An older build's token is all directory, colons and all.
        assert_eq!(split_key("/home/you"), (None, "/home/you"));
        assert_eq!(split_key("/home/you/a:b"), (None, "/home/you/a:b"));
        assert_eq!(split_key("c0ffee:/home/you"), (None, "c0ffee:/home/you"));
        assert_eq!(split_key("000000000000zzzz:/x"), (None, "000000000000zzzz:/x"));
        assert_eq!(split_key(""), (None, ""));
        // A key's name is never a pane's number among the saved ones.
        assert_eq!(key_name(7), "0000000000000007");
    }
}
