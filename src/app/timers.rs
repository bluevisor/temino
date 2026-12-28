//! What the window does on its own, at a time: the toast going away, the
//! next animation frame, the state built again for remotes, the hourly
//! look at the daily checks. One list says when each is due; the loop
//! sleeps until the soonest and `tick` fires those that have come.

use super::*;

/// What the window does on its own, at a time: see `App::timer_at` for
/// when each is due and `App::fire` for what it does. Listed in the order
/// they fire when several are due at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Timer {
    /// The hourly look at whether the daily update check and usage ping
    /// are due (the window that keeps the tabs only).
    Daily,
    /// The toast on screen goes away.
    Toast,
    /// The frame on screen goes stale on its own (spinner, blink, slide).
    Animation,
    /// A frame the GPU couldn't draw is tried again (lost_frame.rs).
    Redraw,
    /// The window's state is built again for the remotes watching it.
    Remote,
    /// The `TEMINO_*_TEST` hooks, for screenshots.
    OpenTest,
    TypeTest,
    AskTest,
    RecapTest,
}

impl Timer {
    /// The timer after this one. Every timer is in the chain from the
    /// first, and a new one doesn't compile until it's given a place.
    fn next(self) -> Option<Timer> {
        match self {
            Timer::Daily => Some(Timer::Toast),
            Timer::Toast => Some(Timer::Animation),
            Timer::Animation => Some(Timer::Redraw),
            Timer::Redraw => Some(Timer::Remote),
            Timer::Remote => Some(Timer::OpenTest),
            Timer::OpenTest => Some(Timer::TypeTest),
            Timer::TypeTest => Some(Timer::AskTest),
            Timer::AskTest => Some(Timer::RecapTest),
            Timer::RecapTest => None,
        }
    }

    /// Every timer, in the order they fire.
    pub(super) fn all() -> impl Iterator<Item = Timer> {
        std::iter::successors(Some(Timer::Daily), |timer| timer.next())
    }
}

impl App {
    pub(super) fn tick(&mut self) {
        let now = Instant::now();
        // A whole minute of the window in use (analytics' gauge; the
        // primary window only, and bump itself checks consent). Not a
        // timer on purpose: it counts minutes the loop was awake for
        // something, so waking for it would count idle ones too.
        if self.primary && now.duration_since(self.active_at) >= Duration::from_secs(60) {
            self.active_at = now;
            crate::analytics::bump(crate::analytics::Counter::ActiveMinutes);
        }
        for pane in &mut self.panes {
            if pane.tick(now) {
                self.dirty = true;
            }
        }
        for timer in Timer::all() {
            if self.timer_at(timer).is_some_and(|at| now >= at) {
                self.fire(timer, now);
            }
        }
    }

    /// When `timer` is next due, if it's running. The one place that
    /// says: the loop sleeps until the soonest (`next_wakeup`) and `tick`
    /// fires those that have come due, so a timer can't be acted on but
    /// never woken for.
    pub(super) fn timer_at(&self, timer: Timer) -> Option<Instant> {
        match timer {
            Timer::Daily => self.primary.then_some(self.daily_at),
            Timer::Toast => self.ctx.toast.as_ref().map(|(_, at)| *at),
            Timer::Animation => self.view.animation_at,
            Timer::Redraw => self.view.lost.retry_at,
            Timer::Remote => remote::watched().then_some(self.remote_at),
            Timer::OpenTest => self.demos.open.as_ref().map(|(at, _)| *at),
            Timer::TypeTest => self.demos.typing.as_ref().map(|(at, _)| *at),
            Timer::AskTest => self.demos.ask.as_ref().map(|(at, _)| *at),
            Timer::RecapTest => self.demos.recap,
        }
    }

    /// What `timer` does when it comes due. Each stops or sets itself
    /// again here, or (the animation) at the next frame.
    fn fire(&mut self, timer: Timer, now: Instant) {
        match timer {
            Timer::Daily => {
                self.daily_at = now + DAILY_CHECK_EVERY;
                crate::update::check(self.ctx.sender.clone(), false);
                crate::analytics::ping();
            }
            Timer::Toast => {
                self.ctx.toast = None;
                self.dirty = true;
            }
            Timer::Animation => self.dirty = true,
            Timer::Redraw => self.try_again(),
            Timer::Remote => {
                self.remote_at = now + REMOTE_EVERY;
                let (state, lines) = self.remote_state();
                remote::publish(platform::window_no(), state, lines);
            }
            Timer::OpenTest => {
                if let Some((_, link)) = self.demos.open.take() {
                    if let Some(id) = self.focused_id() {
                        self.open_link(id, link);
                    }
                }
                self.dirty = true;
            }
            Timer::TypeTest => {
                if let Some((_, mut commands)) = self.demos.typing.take() {
                    if let Some(command) = commands.pop() {
                        self.type_text(command.as_bytes());
                        if !commands.is_empty() {
                            self.type_text(b"\r");
                            self.demos.typing = Some((now + Duration::from_secs(1), commands));
                        }
                    }
                }
                self.dirty = true;
            }
            Timer::AskTest => {
                if let Some((_, request)) = self.demos.ask.take() {
                    let id = self.focused_id();
                    if let Some(pane) = self.panes.iter_mut().find(|p| Some(p.id) == id) {
                        pane.ask_test(&mut self.ctx, &request);
                    }
                }
                self.dirty = true;
            }
            Timer::RecapTest => {
                self.demos.recap = None;
                self.fire_recap_test(now);
            }
        }
    }

    /// `TEMINO_RECAP_TEST` came due (see `recap_test`).
    fn fire_recap_test(&mut self, now: Instant) {
        // With TEMINO_MENU_TEST=account, the account menu instead; with
        // tab or pane, that menu; with settings or settings-wall, the
        // Settings tab (on Wall Display).
        let menu = std::env::var("TEMINO_MENU_TEST").unwrap_or_default();
        let kind = match menu.as_str() {
            "account" if self.view.hits.account_hit.w > 0.0 => {
                let (x, y) = self.account_menu_at();
                Some((MenuKind::Account, x, y))
            }
            "tab" => self.view.hits.tab_hits.first().map(|(row, _)| (MenuKind::Tab, row.x + 40.0, row.bottom() - 6.0)),
            "pane" => Some((MenuKind::Pane, self.size.width * 0.5, self.size.height * 0.3)),
            _ => None,
        };
        if let Some((kind, x, y)) = kind {
            self.open_modal(Modal::Menu(TabMenu { tab: self.tabs.active_id(), x, y, kind, opened: now }));
            self.dirty = true;
            return;
        }
        if menu == "settings" || menu == "settings-wall" {
            self.open_settings();
            if menu == "settings-wall" {
                self.settings_action(Action::Section(settings::Section::Wall));
            }
            self.dirty = true;
            return;
        }
        if let Some(id) = self.focused_id() {
            // With TEMINO_FIND_TEST=<query>, the search bar instead.
            let find = std::env::var("TEMINO_FIND_TEST").ok();
            let note = self.mark_note(id, now);
            if let Some(pane) = self.pane(id) {
                match find {
                    Some(query) => pane.find_test(&query),
                    None => pane.focus_gained(now, None, note),
                }
            }
        }
        self.dirty = true;
    }

    pub(super) fn next_wakeup(&self) -> Option<Instant> {
        let panes = self.panes.iter().filter_map(Pane::next_wakeup);
        let timers = Timer::all().filter_map(|timer| self.timer_at(timer));
        panes.chain(timers).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_timer_is_in_the_list_once() {
        let all: Vec<Timer> = Timer::all().collect();
        assert_eq!(all.len(), 9);
        for (index, timer) in all.iter().enumerate() {
            assert!(!all[..index].contains(timer), "{timer:?} twice");
        }
        assert_eq!(all.first(), Some(&Timer::Daily));
        assert_eq!(all.last(), Some(&Timer::RecapTest));
    }
}
