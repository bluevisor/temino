//! A frame the GPU couldn't draw. The picture is lost and nothing else:
//! the tabs, their shells and all they printed live on this side of it.
//! So the window stays open, notes the loss in temino.log, starts the GPU
//! afresh and draws the frame again. While that keeps failing it waits
//! longer before each try, and it never gives up: a window with no picture
//! still runs what is in it, and a closed one ends it all.
//!
//! It used to quit. On 2026-12-27 another program hung the Mac's GPU
//! twice, the system restarted the GPU, the frame in flight came back as
//! an error, and both times every session running in Temino went with it.

use super::*;

/// The wait before the first new try, and the longest between two.
const FIRST_WAIT: Duration = Duration::from_millis(100);
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// The frames lost since the last one shown, and when the next try is due.
#[derive(Default)]
pub struct Lost {
    pub in_a_row: u32,
    pub retry_at: Option<Instant>,
}

/// How long to wait after `in_a_row` lost frames before trying again:
/// twice as long each time, up to the longest.
pub(super) fn wait_after(in_a_row: u32) -> Duration {
    let doublings = in_a_row.saturating_sub(1).min(16);
    (FIRST_WAIT * (1 << doublings)).min(LONGEST_WAIT)
}

/// Whether the loss numbered `in_a_row` gets a line in temino.log: the
/// first, the second, the fourth, the eighth… so a GPU that stays down for
/// a day leaves a dozen lines and not a line every five seconds.
pub(super) fn worth_a_line(in_a_row: u32) -> bool {
    in_a_row.is_power_of_two()
}

impl App {
    /// The frame wasn't drawn, or the GPU couldn't be started again: the
    /// next try is set (`Timer::Redraw`), later the more have failed.
    pub(super) fn frame_lost(&mut self, error: &str) {
        let lost = &mut self.view.lost;
        lost.in_a_row = lost.in_a_row.saturating_add(1);
        let wait = wait_after(lost.in_a_row);
        lost.retry_at = Some(Instant::now() + wait);
        if worth_a_line(lost.in_a_row) {
            crate::store::log(&format!(
                "a frame was lost ({} in a row), trying again in {} ms: {error}",
                lost.in_a_row,
                wait.as_millis()
            ));
        }
    }

    /// A frame was drawn: whatever was lost before it is over.
    pub(super) fn frame_shown(&mut self) {
        let lost = std::mem::take(&mut self.view.lost.in_a_row);
        if lost > 0 {
            crate::store::log(&format!("drawing again after {lost} lost frame(s)"));
        }
    }

    /// `Timer::Redraw` came due. After a lost frame nothing the GPU held
    /// is trusted: the old one goes (first, so two never hold the screen
    /// at once), a new one is made and the frame is drawn with it.
    pub(super) fn try_again(&mut self) {
        self.gpu = None;
        self.restart_gpu(Gpu::new());
    }

    /// Takes the GPU just made and has the frame drawn with it; when none
    /// could be made, that is one more loss and one more, later, try.
    pub(super) fn restart_gpu(&mut self, made: Result<Gpu, String>) {
        self.view.lost.retry_at = None;
        match made {
            Ok(gpu) => {
                self.gpu = Some(gpu);
                // Its textures are new and empty.
                self.ctx.text.atlas.resend();
                self.ctx.text.color_atlas.resend();
                self.dirty = true;
            }
            Err(error) => self.frame_lost(&format!("starting the GPU again: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_try_waits_twice_as_long_up_to_the_longest() {
        assert_eq!(wait_after(1), FIRST_WAIT);
        assert_eq!(wait_after(2), FIRST_WAIT * 2);
        assert_eq!(wait_after(3), FIRST_WAIT * 4);
        for n in 1..200 {
            assert!(wait_after(n + 1) >= wait_after(n), "try {n}");
            assert!(wait_after(n) <= LONGEST_WAIT, "try {n}");
        }
        assert_eq!(wait_after(u32::MAX), LONGEST_WAIT);
        // No loss yet waits like the first.
        assert_eq!(wait_after(0), FIRST_WAIT);
    }

    #[test]
    fn a_gpu_down_for_a_day_leaves_few_lines() {
        let tries_in_a_day = 24 * 60 * 60 / LONGEST_WAIT.as_secs() as u32;
        let lines = (1..=tries_in_a_day).filter(|&n| worth_a_line(n)).count();
        assert!(worth_a_line(1), "the first loss is always noted");
        assert!(lines < 20, "{lines} lines");
    }
}
