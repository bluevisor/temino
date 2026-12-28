//! The Wi-Fi network's name, when Settings ▸ Wall Display says to show it
//! (`display_wifi=on`). Read by Temino itself, which has the permission, and
//! handed to `temino display-feed` on its stdin.

use std::ffi::{c_char, c_int, CStr};

extern "C" {
    fn temino_wifi_ask();
    fn temino_wifi_name(out: *mut c_char, size: usize) -> c_int;
}

/// What macOS says of the network.
#[derive(Clone, PartialEq, Debug)]
pub enum Wifi {
    Off,
    None,
    Withheld,
    Named(String),
}

pub fn on() -> bool {
    crate::setting("display_wifi").as_deref() == Some("on")
}

/// Asks for the permission if it's on and macOS never asked.
pub fn ask() {
    if on() {
        // SAFETY: takes nothing, and does its work on the main thread.
        unsafe { temino_wifi_ask() }
    }
}

pub fn turn(on: bool) {
    crate::save_setting("display_wifi", if on { "on" } else { "off" });
    ask();
}

pub fn look() -> Wifi {
    if !on() {
        return Wifi::Off;
    }
    // A name is 32 bytes at most.
    let mut name = [0 as c_char; 128];
    // SAFETY: `name` is as long as it says, and ends in a zero when it's 1.
    match unsafe { temino_wifi_name(name.as_mut_ptr(), name.len()) } {
        1 => Wifi::Named(clean(&unsafe { CStr::from_ptr(name.as_ptr()) }.to_string_lossy())),
        0 => Wifi::None,
        _ => Wifi::Withheld,
    }
}

/// A network can be called anything: one line of plain text of it.
pub fn clean(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(40).collect::<String>().trim().to_owned()
}

/// The same in words, for Settings.
pub fn status() -> String {
    match look() {
        Wifi::Off => "macOS will ask for Location permission, which network names need".to_owned(),
        Wifi::None => "Not on Wi-Fi now".to_owned(),
        Wifi::Withheld => "Allow Temino in System Settings ▸ Privacy & Security ▸ Location Services".to_owned(),
        Wifi::Named(name) => name,
    }
}
