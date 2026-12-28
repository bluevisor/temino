//! Settings ▸ Wall Display: what it shows, and what its controls do.

use super::*;

impl App {
    /// A Settings field's value: the wall display's address stays there to
    /// see while it's off.
    pub(super) fn field_setting(field: Field) -> String {
        #[cfg(target_os = "macos")]
        if field == Field::Display {
            return crate::display::address();
        }
        crate::setting(&field.key()).unwrap_or_default()
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn wall_values(&self) -> Option<settings::Wall> {
        None
    }

    #[cfg(target_os = "macos")]
    pub(super) fn wall_values(&self) -> Option<settings::Wall> {
        let on = crate::display::on();
        let address = crate::display::address();
        let host = host_of(&address);
        let found = self.settings.displays_shown.iter().map(|place| settings::Found {
            name: place.name.clone(),
            address: place.address.clone(),
            current: on && place.hosts.iter().any(|known| known.eq_ignore_ascii_case(host)),
        });
        Some(settings::Wall {
            on,
            status: crate::display::status(),
            wifi: crate::display::wifi::on(),
            wifi_status: crate::display::wifi::status(),
            found: found.collect(),
            trouble: self.settings.displays.trouble.clone(),
        })
    }

    /// Looks for displays while `show`ing them, and not after.
    #[cfg(target_os = "macos")]
    pub(super) fn find_displays(&mut self, show: bool) {
        self.settings.displays_shown.clone_from(&self.settings.displays.places);
        if !show {
            self.settings.finder = None;
        } else if self.settings.finder.is_none() {
            let sender = self.ctx.sender.clone();
            self.settings.finder = Some(crate::display::Finder::start(move |finding| {
                let _ = sender.send(Msg::Displays(finding));
            }));
        }
    }

    /// On again goes to the last address; with none yet, it asks for one.
    pub(super) fn set_wall(&mut self, on: bool) {
        self.finish_field();
        #[cfg(target_os = "macos")]
        {
            let address = crate::display::address();
            if on && address.is_empty() {
                self.settings_action(Action::Edit(Field::Display));
            } else {
                crate::display::choose(if on { &address } else { "" });
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = on;
    }

    pub(super) fn set_wall_wifi(&mut self, on: bool) {
        #[cfg(target_os = "macos")]
        crate::display::wifi::turn(on);
        #[cfg(not(target_os = "macos"))]
        let _ = on;
    }

    pub(super) fn use_display(&mut self, index: usize) {
        self.finish_field();
        #[cfg(target_os = "macos")]
        if let Some(place) = self.settings.displays_shown.get(index) {
            crate::display::pick(&place.address);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = index;
    }

    /// An address typed in turns it on; one only looked at changes nothing.
    pub(super) fn finish_address(&mut self, text: &str) {
        self.dirty = true;
        #[cfg(target_os = "macos")]
        if text.trim() != crate::display::address() {
            crate::display::choose(text);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = text;
    }
}

/// The host in `user@host` or `ssh://user@host:port`.
#[cfg(target_os = "macos")]
fn host_of(address: &str) -> &str {
    let (url, rest) = match address.strip_prefix("ssh://") {
        Some(rest) => (true, rest),
        None => (false, address),
    };
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    match host.rsplit_once(':') {
        Some((host, _)) if url => host,
        _ => host,
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::host_of;

    #[test]
    fn a_host_is_known_however_its_address_is_written() {
        assert_eq!(host_of("me@pi.local"), "pi.local");
        assert_eq!(host_of("ssh://me@pi.local:2222"), "pi.local");
        assert_eq!((host_of("pi"), host_of("me@fe80::1")), ("pi", "fe80::1"));
    }
}
