//! Finding wall displays on the network: a display announces itself with
//! Bonjour as `_temino-display._tcp`, and says in its record's `user=` who to
//! sign in as. Only looked for while Settings shows them.
//!
//! What comes back was written by some machine on the network, so a name is
//! cut to plain text and an address that isn't one is dropped.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::net::ToSocketAddrs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const KIND: &CStr = c"_temino-display._tcp";
const LOOK: Duration = Duration::from_millis(500);
/// How long a found display has to say where it is, and when to ask again.
const ANSWER: Duration = Duration::from_secs(3);
const AGAIN: Duration = Duration::from_secs(5);
/// More than this many is somebody's joke.
const MOST: usize = 20;

/// A display on the network.
#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub name: String,
    /// What `display=` takes: `user@host`.
    pub address: String,
    /// Its host's name and addresses, to know it by any of them.
    pub hosts: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Finding {
    pub places: Vec<Place>,
    pub trouble: Option<String>,
}

/// Looks for as long as it's kept.
pub struct Finder(Arc<AtomicBool>);

impl Finder {
    /// `tell` hears what there is, each time it or the status changes.
    pub fn start(tell: impl Fn(Finding) + Send + 'static) -> Finder {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let _ = std::thread::Builder::new().name("find displays".into()).spawn(move || {
            let mut told = None;
            let mut tell = |finding: &Finding| {
                let now = Some((finding.clone(), (super::status(), super::wifi::status())));
                if told != now {
                    tell(finding.clone());
                    told = now;
                }
            };
            while !stopped.load(Ordering::Acquire) {
                let error = look(&stopped, &mut tell);
                tell(&Finding { places: vec![], trouble: Some(trouble(error)) });
                let since = Instant::now();
                while since.elapsed() < AGAIN && !stopped.load(Ordering::Acquire) {
                    std::thread::sleep(LOOK);
                }
            }
        });
        Finder(stop)
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn trouble(error: i32) -> String {
    match error {
        POLICY_DENIED => "Allow Temino in System Settings ▸ Privacy & Security ▸ Local Network".to_owned(),
        _ => format!("Can't look on this network ({error})"),
    }
}

/// One display heard of, on one network interface.
struct Heard {
    name: CString,
    interface: u32,
    place: Option<Place>,
    ask_at: Instant,
}

/// Until stopped (0) or macOS's Bonjour service fails (its error).
fn look(stop: &AtomicBool, tell: &mut impl FnMut(&Finding)) -> i32 {
    let mut news: Vec<(bool, CString, u32)> = Vec::new();
    let mut raw = std::ptr::null_mut();
    // SAFETY: `news` outlives the service (declared before it, so dropped
    // after), and is only written inside `answer`, on this thread.
    let error = unsafe {
        DNSServiceBrowse(&mut raw, 0, 0, KIND.as_ptr(), c"local.".as_ptr(), on_browse, (&raw mut news).cast())
    };
    if error != 0 {
        return error;
    }
    let browse = Service(raw);
    let mut heard: Vec<Heard> = Vec::new();
    while !stop.load(Ordering::Acquire) {
        if let Err(error) = browse.answer(LOOK) {
            return error;
        }
        for (there, name, interface) in news.drain(..) {
            heard.retain(|h| h.name != name || h.interface != interface);
            if there && heard.len() < MOST {
                heard.push(Heard { name, interface, place: None, ask_at: Instant::now() });
            }
        }
        for h in heard.iter_mut().filter(|h| h.place.is_none() && h.ask_at <= Instant::now()) {
            h.place = resolve(&h.name, h.interface);
            h.ask_at = Instant::now() + AGAIN;
        }
        // In the order they were found: one that turns up doesn't push the
        // others from under the pointer.
        let mut places: Vec<Place> = Vec::new();
        for place in heard.iter().filter_map(|h| h.place.as_ref()) {
            // One on Wi-Fi and on a cable is one display.
            if !places.iter().any(|p| p.address == place.address) {
                places.push(place.clone());
            }
        }
        tell(&Finding { places, trouble: None });
    }
    0
}

#[derive(Default)]
struct Resolved {
    host: String,
    port: u16,
    record: Vec<u8>,
}

fn resolve(name: &CStr, interface: u32) -> Option<Place> {
    let mut found: Option<Resolved> = None;
    let mut raw = std::ptr::null_mut();
    // SAFETY: as in `look`: `found` outlives the service and only `answer` writes it.
    let error = unsafe {
        DNSServiceResolve(
            &mut raw,
            0,
            interface,
            name.as_ptr(),
            KIND.as_ptr(),
            c"local.".as_ptr(),
            on_resolve,
            (&raw mut found).cast(),
        )
    };
    if error != 0 {
        return None;
    }
    let service = Service(raw);
    service.answer(ANSWER).ok()?;
    drop(service);
    let found = found?;
    let mut place = place(&name.to_string_lossy(), &found.host, found.port, &found.record)?;
    let host = place.hosts[0].clone();
    if let Ok(addresses) = (host.as_str(), found.port).to_socket_addrs() {
        place.hosts.extend(addresses.map(|a| a.ip().to_string()));
    }
    Some(place)
}

/// What a display said of itself, if it makes an address.
fn place(name: &str, host: &str, port: u16, record: &[u8]) -> Option<Place> {
    let host = host.trim_end_matches('.');
    let word = |text: &str, also: &str| {
        !text.is_empty()
            && text.len() <= 253
            && text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text.chars().all(|c| c.is_ascii_alphanumeric() || also.contains(c))
    };
    // Names on this network only: somewhere else has to be typed in.
    if !word(host, ".-") || !host.to_ascii_lowercase().ends_with(".local") || port == 0 {
        return None;
    }
    let at = match user(record) {
        Some(user) if word(&user, "._-") => format!("{user}@{host}"),
        Some(_) => return None,
        None => host.to_owned(),
    };
    let plain: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    Some(Place {
        name: if plain.trim().is_empty() { host.to_owned() } else { plain.trim().to_owned() },
        address: if port == 22 { at } else { format!("ssh://{at}:{port}") },
        hosts: vec![host.to_owned()],
    })
}

/// `user=` in a DNS TXT record: strings, each after its length.
fn user(mut record: &[u8]) -> Option<String> {
    while let Some((&length, rest)) = record.split_first() {
        let entry = rest.get(..length as usize)?;
        if let Some(user) = entry.strip_prefix(b"user=") {
            return Some(String::from_utf8_lossy(user).into_owned());
        }
        record = &rest[length as usize..];
    }
    None
}

// Bonjour's C API (dns_sd.h), part of the system library.

type Ref = *mut c_void;
type OnBrowse = extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type OnResolve = extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_char, u16, u16, *const u8, *mut c_void);

const FLAG_ADD: u32 = 0x2;
const POLICY_DENIED: i32 = -65570;

extern "C" {
    fn DNSServiceBrowse(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        kind: *const c_char,
        domain: *const c_char,
        call: OnBrowse,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceResolve(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: *const c_char,
        domain: *const c_char,
        call: OnResolve,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRefSockFD(service: Ref) -> c_int;
    fn DNSServiceProcessResult(service: Ref) -> i32;
    fn DNSServiceRefDeallocate(service: Ref);
}

struct Service(Ref);

impl Service {
    /// Waits this long at most for an answer, and hands it to the callback.
    fn answer(&self, wait: Duration) -> Result<(), i32> {
        // SAFETY: the service is open until dropped; `ready` is one pollfd.
        unsafe {
            let mut ready = libc::pollfd { fd: DNSServiceRefSockFD(self.0), events: libc::POLLIN, revents: 0 };
            if libc::poll(&mut ready, 1, wait.as_millis() as c_int) > 0 {
                let error = DNSServiceProcessResult(self.0);
                if error != 0 {
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: opened by the call that made this, and closed only here.
        unsafe { DNSServiceRefDeallocate(self.0) }
    }
}

extern "C" fn on_browse(
    _: Ref,
    flags: u32,
    interface: u32,
    error: i32,
    name: *const c_char,
    _: *const c_char,
    _: *const c_char,
    context: *mut c_void,
) {
    if error == 0 && !name.is_null() {
        // SAFETY: `context` is `look`'s list, and `name` a C string, for this call.
        let (news, name) = unsafe { (&mut *context.cast::<Vec<(bool, CString, u32)>>(), CStr::from_ptr(name)) };
        news.push((flags & FLAG_ADD != 0, name.to_owned(), interface));
    }
}

extern "C" fn on_resolve(
    _: Ref,
    _: u32,
    _: u32,
    error: i32,
    _: *const c_char,
    host: *const c_char,
    port: u16,
    length: u16,
    record: *const u8,
    context: *mut c_void,
) {
    if error == 0 && !host.is_null() {
        // SAFETY: `context` is `resolve`'s answer; `record` holds `length` bytes.
        unsafe {
            let record = if record.is_null() { &[] } else { std::slice::from_raw_parts(record, length as usize) };
            *context.cast::<Option<Resolved>>() = Some(Resolved {
                host: CStr::from_ptr(host).to_string_lossy().into_owned(),
                port: u16::from_be(port),
                record: record.to_vec(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_says_where_it_is() {
        let found = place("Wall display (pi)", "pi.local.", 22, b"\x03a=b\x07user=me").unwrap();
        assert_eq!((found.name.as_str(), found.address.as_str()), ("Wall display (pi)", "me@pi.local"));
        assert_eq!(place("x", "pi.local.", 2222, b"\x07user=me").unwrap().address, "ssh://me@pi.local:2222");
        assert_eq!(place("", "pi.local.", 22, b"").unwrap(), place("pi.local", "pi.local", 22, b"\0").unwrap());
    }

    #[test]
    fn a_bad_answer_makes_no_address() {
        for host in ["", "evil.example.com", "local", "-oProxyCommand=x", "a b.local", "a;b", "a\nb"] {
            assert_eq!(place("x", host, 22, b""), None, "{host}");
        }
        assert_eq!(place("x", "pi.local", 22, b"\x0auser=-oX=y"), None);
        assert_eq!(place("x", "pi.local", 22, b"\x09user=a b@"), None);
        assert_eq!(place("x", "pi.local", 0, b""), None);
        // A record cut short is no record.
        assert_eq!(user(b"\x20user=me"), None);
        let name = place("a\u{1b}[31m\nb", "pi.local", 22, b"").unwrap().name;
        assert_eq!(name, "a[31mb");
    }
}
