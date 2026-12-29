//! This Mac besides its processors and memory: how full its disk is, what goes
//! through the disk and the network, how hot the chip is and how fast the fans.
//!
//! The chip's temperatures and the fans have no public interface: these are the
//! calls the known monitoring tools make. Where they answer nothing, the
//! display shows nothing.

use super::{keep, time};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::time::{Duration, Instant};

const MINUTES: i64 = 60;

/// Bytes since the Mac started.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Moved {
    read: u64,
    write: u64,
    down: u64,
    up: u64,
}

/// What went through, minute by minute for an hour: the sum of the speeds (read,
/// write, down, up) and how many there are.
#[derive(Default)]
struct Hour(BTreeMap<i64, ([f64; 4], f64)>);

impl Hour {
    fn restore(&mut self, old: &Value) {
        for m in old.as_array().into_iter().flatten() {
            let all: [Option<f64>; 4] = std::array::from_fn(|i| m[i + 1].as_f64());
            if let (Some(at), [Some(a), Some(b), Some(c), Some(d)]) = (m[0].as_i64(), all) {
                self.0.insert(at, ([a, b, c, d], 1.0));
            }
        }
    }

    /// The minutes that are done, when a new one begins.
    fn add(&mut self, now: i64, s: Moved) -> Option<Value> {
        let at = now / 60_000;
        let new = !self.0.contains_key(&at);
        let (sum, n) = self.0.entry(at).or_default();
        for (sum, v) in sum.iter_mut().zip([s.read, s.write, s.down, s.up]) {
            *sum += v as f64;
        }
        *n += 1.0;
        if !new {
            return None;
        }
        self.0.retain(|k, _| *k > at - MINUTES);
        Some(self.0.range(..at).map(|(k, (s, n))| json!([k, s[0] / n, s[1] / n, s[2] / n, s[3] / n])).collect())
    }

    /// In KB a second, oldest first; -1 for a minute nobody measured.
    fn json(&self, now: i64) -> Value {
        let at = now / 60_000;
        let line = |i: usize| -> Vec<i64> {
            (at - MINUTES + 1..=at)
                .map(|k| self.0.get(&k).map_or(-1, |(sum, n)| (sum[i] / n / 1000.0).round() as i64))
                .collect()
        };
        json!({ "read": line(0), "write": line(1), "down": line(2), "up": line(3) })
    }
}

pub struct Mac {
    sensors: Option<Sensors>,
    fans: Option<Fans>,
    before: Option<(Instant, Moved)>,
    hour: Hour,
    now: Value,
}

impl Mac {
    pub fn new() -> Self {
        let mut hour = Hour::default();
        if let Some((old, _)) = keep::load("moved.json", Duration::from_secs(60 * 60)) {
            hour.restore(&old);
        }
        Mac { sensors: Sensors::open(), fans: Fans::open(), before: None, hour, now: Value::Null }
    }

    /// Call every couple of seconds: speeds are since the call before.
    pub fn sample(&mut self) {
        let at = Instant::now();
        let (read, write) = disk_moved();
        let (down, up) = net_moved();
        let moved = Moved { read, write, down, up };
        let before = self.before.replace((at, moved));
        let speed = before.map(|(then, old)| speed(old, moved, (at - then).as_secs_f64()));
        let now = time::now_ms();
        if let Some(done) = speed.and_then(|s| self.hour.add(now, s)) {
            keep::save("moved.json", &done);
        }
        let disk = storage(c"/System/Volumes/Data");
        self.now = json!({
            "name": computer_name(),
            "disk_used": disk.map(|(total, free)| ((1.0 - free as f64 / total as f64) * 100.0).round() as i64),
            "disk_free": disk.map(|(_, free)| free),
            "read": speed.map(|s| s.read), "write": speed.map(|s| s.write),
            "down": speed.map(|s| s.down), "up": speed.map(|s| s.up),
            "temp": self.sensors.as_ref().and_then(Sensors::chip).map(|t| t.round() as i64),
            "fans": self.fans.as_ref().map_or(vec![], Fans::speeds),
            "fan_max": self.fans.as_ref().and_then(Fans::fastest),
            "hour": self.hour.json(now),
        });
    }

    pub fn json(&self) -> Value {
        self.now.clone()
    }
}

/// The name in System Settings > General > About, read each time so that a new
/// one shows at once.
fn computer_name() -> Option<String> {
    // SAFETY: both arguments may be null; the copy is ours and released by Owned.
    unsafe {
        Owned::new(SCDynamicStoreCopyComputerName(std::ptr::null(), std::ptr::null_mut()))
            .and_then(|name| string(name.0))
    }
}

/// Bytes a second. A counter that went back (a disk or adapter unplugged) is
/// nothing moved.
fn speed(old: Moved, new: Moved, seconds: f64) -> Moved {
    let per = |old: u64, new: u64| (new.saturating_sub(old) as f64 / seconds.max(0.1)).round() as u64;
    Moved {
        read: per(old.read, new.read),
        write: per(old.write, new.write),
        down: per(old.down, new.down),
        up: per(old.up, new.up),
    }
}

/// A volume's size and what is free on it, in bytes.
fn storage(path: &CStr) -> Option<(u64, u64)> {
    // SAFETY: an all-zero statfs is a valid one, and the call fills it.
    let (ok, fs) = unsafe {
        let mut fs: libc::statfs = std::mem::zeroed();
        (libc::statfs(path.as_ptr(), &mut fs) == 0, fs)
    };
    let size = fs.f_bsize as u64;
    (ok && fs.f_blocks > 0).then(|| (fs.f_blocks * size, fs.f_bavail * size))
}

/// Received and sent by Wi-Fi and cables. Not a VPN's own interface: what goes
/// through it goes through these too.
fn net_moved() -> (u64, u64) {
    const IFLIST2: c_int = 6;
    const IFINFO2: u8 = 0x12;
    let mut name = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, IFLIST2, 0];
    let mut len = 0;
    // SAFETY: asked first how much room it takes, then given that much; a list
    // that grew in between is an error, and nothing is read.
    let list = unsafe {
        let null = std::ptr::null_mut();
        if libc::sysctl(name.as_mut_ptr(), 6, null, &mut len, null, 0) != 0 {
            return (0, 0);
        }
        let mut list = vec![0u8; len];
        if libc::sysctl(name.as_mut_ptr(), 6, list.as_mut_ptr().cast(), &mut len, null, 0) != 0 {
            return (0, 0);
        }
        list.truncate(len);
        list
    };
    let (mut down, mut up, mut rest) = (0, 0, &list[..]);
    // Each message starts with its length and kind.
    while rest.len() >= 4 {
        let size = u16::from_ne_bytes([rest[0], rest[1]]) as usize;
        if size < 4 || size > rest.len() {
            break;
        }
        if rest[3] == IFINFO2 && size >= std::mem::size_of::<libc::if_msghdr2>() {
            // SAFETY: the message is that long; read as bytes, whatever its alignment.
            let m: libc::if_msghdr2 = unsafe { std::ptr::read_unaligned(rest.as_ptr().cast()) };
            if interface(m.ifm_index as u32).is_some_and(|name| name.starts_with("en")) {
                down += m.ifm_data.ifi_ibytes;
                up += m.ifm_data.ifi_obytes;
            }
        }
        rest = &rest[size..];
    }
    (down, up)
}

fn interface(index: u32) -> Option<String> {
    let mut name = [0 as c_char; libc::IF_NAMESIZE];
    // SAFETY: `name` is as long as the call asks for, and ends in a zero after it.
    unsafe {
        (!libc::if_indextoname(index, name.as_mut_ptr()).is_null())
            .then(|| CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned())
    }
}

// CoreFoundation and IOKit.

type Cf = *const c_void;
type Port = u32;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFRelease(it: Cf);
    fn CFGetTypeID(it: Cf) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFStringCreateWithCString(alloc: Cf, text: *const c_char, encoding: u32) -> Cf;
    fn CFStringGetCString(it: Cf, out: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFNumberCreate(alloc: Cf, kind: isize, value: *const c_void) -> Cf;
    fn CFNumberGetValue(it: Cf, kind: isize, out: *mut c_void) -> u8;
    fn CFDictionaryCreate(
        alloc: Cf,
        keys: *const Cf,
        values: *const Cf,
        count: isize,
        key_calls: *const c_void,
        value_calls: *const c_void,
    ) -> Cf;
    fn CFDictionaryGetValue(it: Cf, key: Cf) -> Cf;
    fn CFArrayGetCount(it: Cf) -> isize;
    fn CFArrayGetValueAtIndex(it: Cf, index: isize) -> Cf;
}

#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCDynamicStoreCopyComputerName(store: Cf, encoding: *mut u32) -> Cf;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    static mach_task_self_: Port;
    fn IOServiceMatching(class: *const c_char) -> Cf;
    fn IOServiceGetMatchingService(main: Port, matching: Cf) -> Port;
    fn IOServiceGetMatchingServices(main: Port, matching: Cf, out: *mut Port) -> i32;
    fn IOIteratorNext(iterator: Port) -> Port;
    fn IOObjectRelease(it: Port) -> i32;
    fn IORegistryEntrySearchCFProperty(entry: Port, plane: *const c_char, key: Cf, alloc: Cf, options: u32) -> Cf;
    fn IOServiceOpen(service: Port, task: Port, kind: u32, out: *mut Port) -> i32;
    fn IOServiceClose(connection: Port) -> i32;
    fn IOConnectCallStructMethod(
        connection: Port,
        method: u32,
        input: *const c_void,
        input_size: usize,
        output: *mut c_void,
        output_size: *mut usize,
    ) -> i32;
    fn IOHIDEventSystemClientCreate(alloc: Cf) -> Cf;
    fn IOHIDEventSystemClientSetMatching(client: Cf, matching: Cf) -> i32;
    fn IOHIDEventSystemClientCopyServices(client: Cf) -> Cf;
    fn IOHIDServiceClientCopyProperty(service: Cf, key: Cf) -> Cf;
    fn IOHIDServiceClientCopyEvent(service: Cf, kind: i64, options: i32, time: i64) -> Cf;
    fn IOHIDEventGetFloatValue(event: Cf, field: i32) -> f64;
}

const UTF8: u32 = 0x0800_0100;
const SINT64: isize = 4;

/// Something CoreFoundation gave us to release; never null.
struct Owned(Cf);

impl Owned {
    fn new(it: Cf) -> Option<Owned> {
        (!it.is_null()).then(|| Owned(it))
    }

    fn text(text: &str) -> Option<Owned> {
        let text = CString::new(text).ok()?;
        // SAFETY: a C string, copied.
        Owned::new(unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8) })
    }

    fn number(value: i64) -> Option<Owned> {
        // SAFETY: reads one i64, as `SINT64` says.
        Owned::new(unsafe { CFNumberCreate(std::ptr::null(), SINT64, (&raw const value).cast()) })
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: ours, not null, released once.
        unsafe { CFRelease(self.0) }
    }
}

/// # Safety
/// `it` is null or a live CoreFoundation object.
unsafe fn string(it: Cf) -> Option<String> {
    if it.is_null() || CFGetTypeID(it) != CFStringGetTypeID() {
        return None;
    }
    let mut out = [0 as c_char; 128];
    (CFStringGetCString(it, out.as_mut_ptr(), out.len() as isize, UTF8) != 0)
        .then(|| CStr::from_ptr(out.as_ptr()).to_string_lossy().into_owned())
}

/// What `key` holds in a dictionary, which keeps it.
///
/// # Safety
/// `it` is null or a live CoreFoundation object.
unsafe fn entry(it: Cf, key: &str) -> Cf {
    match Owned::text(key) {
        Some(key) if !it.is_null() && CFGetTypeID(it) == CFDictionaryGetTypeID() => CFDictionaryGetValue(it, key.0),
        _ => std::ptr::null(),
    }
}

/// Read and written by every real disk; a mounted disk image isn't one, and
/// what it moves is moved on the disk it lies on too.
fn disk_moved() -> (u64, u64) {
    const UP_THE_TREE: u32 = 1 | 2;
    let (mut read, mut write, mut disks) = (0, 0, 0);
    // SAFETY: the matching dictionary is given away; each service and the
    // iterator are released once, and each property when `Owned` drops.
    unsafe {
        if IOServiceGetMatchingServices(0, IOServiceMatching(c"IOBlockStorageDriver".as_ptr()), &mut disks) != 0 {
            return (0, 0);
        }
        let property = |disk: Port, key: &str, options: u32| -> Option<Owned> {
            let key = Owned::text(key)?;
            Owned::new(IORegistryEntrySearchCFProperty(disk, c"IOService".as_ptr(), key.0, std::ptr::null(), options))
        };
        loop {
            let disk = IOIteratorNext(disks);
            if disk == 0 {
                break;
            }
            let kind = property(disk, "Protocol Characteristics", UP_THE_TREE);
            let kind = kind.and_then(|kind| string(entry(kind.0, "Physical Interconnect")));
            if kind.as_deref() != Some("Virtual Interface") {
                if let Some(counts) = property(disk, "Statistics", 0) {
                    let count = |key: &str| {
                        let (it, mut value) = (entry(counts.0, key), 0i64);
                        let number = !it.is_null() && CFGetTypeID(it) == CFNumberGetTypeID();
                        if number && CFNumberGetValue(it, SINT64, (&raw mut value).cast()) != 0 {
                            value.max(0) as u64
                        } else {
                            0
                        }
                    };
                    read += count("Bytes (Read)");
                    write += count("Bytes (Write)");
                }
            }
            IOObjectRelease(disk);
        }
        IOObjectRelease(disks);
    }
    (read, write)
}

/// The chip's own temperature sensors.
struct Sensors {
    /// Keeps the sensors alive.
    _client: Owned,
    services: Owned,
    /// Which of them are on the chip.
    chip: Vec<isize>,
}

impl Sensors {
    fn open() -> Option<Sensors> {
        const APPLE: i64 = 0xff00;
        const TEMPERATURE: i64 = 5;
        // SAFETY: every object is held by an `Owned` while it's used.
        unsafe {
            let client = Owned::new(IOHIDEventSystemClientCreate(std::ptr::null()))?;
            let keys = [Owned::text("PrimaryUsagePage")?, Owned::text("PrimaryUsage")?];
            let values = [Owned::number(APPLE)?, Owned::number(TEMPERATURE)?];
            let matching = Owned::new(CFDictionaryCreate(
                std::ptr::null(),
                [keys[0].0, keys[1].0].as_ptr(),
                [values[0].0, values[1].0].as_ptr(),
                2,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            ))?;
            IOHIDEventSystemClientSetMatching(client.0, matching.0);
            let services = Owned::new(IOHIDEventSystemClientCopyServices(client.0))?;
            let product = Owned::text("Product")?;
            let on_chip = |&index: &isize| {
                let name = IOHIDServiceClientCopyProperty(CFArrayGetValueAtIndex(services.0, index), product.0);
                Owned::new(name).and_then(|name| string(name.0)).is_some_and(|name| name.starts_with("PMU tdie"))
            };
            let chip: Vec<isize> = (0..CFArrayGetCount(services.0)).filter(on_chip).collect();
            (!chip.is_empty()).then(|| Sensors { _client: client, services, chip })
        }
    }

    /// The chip's average, in °C.
    fn chip(&self) -> Option<f64> {
        const KIND: i64 = 15;
        let read = |&index: &isize| {
            // SAFETY: `index` is within the list, and the event is ours to release.
            unsafe {
                let service = CFArrayGetValueAtIndex(self.services.0, index);
                let event = Owned::new(IOHIDServiceClientCopyEvent(service, KIND, 0, 0))?;
                Some(IOHIDEventGetFloatValue(event.0, (KIND as i32) << 16))
            }
        };
        average(self.chip.iter().filter_map(read))
    }
}

/// A sensor that is asleep answers something absurd: left out.
fn average(all: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = all.filter(|t| (1.0..150.0).contains(t)).fold((0.0, 0), |(sum, n), t| (sum + t, n + 1));
    (n > 0).then(|| sum / n as f64)
}

/// The fans, as the system management controller has them.
struct Fans(Port, u8);

impl Fans {
    fn open() -> Option<Fans> {
        // SAFETY: the matching dictionary is given away, the service released;
        // the connection is closed when dropped.
        let connection = unsafe {
            let service = IOServiceGetMatchingService(0, IOServiceMatching(c"AppleSMC".as_ptr()));
            let mut connection = 0;
            let error = IOServiceOpen(service, mach_task_self_, 0, &mut connection);
            IOObjectRelease(service);
            (error == 0).then_some(connection)?
        };
        let mut fans = Fans(connection, 0);
        fans.1 = fans.read(*b"FNum").map_or(0, |(_, bytes)| bytes[0].min(8));
        Some(fans)
    }

    /// Turns a minute; none on a Mac without fans.
    fn speeds(&self) -> Vec<i64> {
        (0..self.1).filter_map(|fan| self.turns([b'F', b'0' + fan, b'A', b'c'])).collect()
    }

    /// The most they are made for.
    fn fastest(&self) -> Option<i64> {
        (0..self.1).filter_map(|fan| self.turns([b'F', b'0' + fan, b'M', b'x'])).max().filter(|most| *most > 0)
    }

    fn turns(&self, key: [u8; 4]) -> Option<i64> {
        let (kind, b) = self.read(key)?;
        let turns = match &kind {
            b"flt " => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            // An Intel Mac's: big-endian, in quarters.
            b"fpe2" => u16::from_be_bytes([b[0], b[1]]) as f32 / 4.0,
            _ => return None,
        };
        (0.0..20_000.0).contains(&turns).then(|| turns.round() as i64)
    }

    /// A key's type and value.
    fn read(&self, key: [u8; 4]) -> Option<([u8; 4], [u8; 32])> {
        // struct SMCParamStruct, by where its fields lie.
        const SIZE: usize = 80;
        const LENGTH: usize = 28;
        const KIND: usize = 32;
        const RESULT: usize = 40;
        const COMMAND: usize = 42;
        const BYTES: usize = 48;
        const INFO: u8 = 9;
        const READ: u8 = 5;
        let ask = |ask: &[u8; SIZE]| -> Option<[u8; SIZE]> {
            let (mut answer, mut size) = ([0u8; SIZE], SIZE);
            // SAFETY: both are SIZE bytes, and only read from (method 2 also
            // writes, but not with these two commands).
            let error = unsafe {
                IOConnectCallStructMethod(self.0, 2, ask.as_ptr().cast(), SIZE, answer.as_mut_ptr().cast(), &mut size)
            };
            (error == 0 && answer[RESULT] == 0).then_some(answer)
        };
        let mut question = [0u8; SIZE];
        question[..4].copy_from_slice(&u32::from_be_bytes(key).to_ne_bytes());
        question[COMMAND] = INFO;
        let info = ask(&question)?;
        question[LENGTH..LENGTH + 4].copy_from_slice(&info[LENGTH..LENGTH + 4]);
        question[COMMAND] = READ;
        let answer = ask(&question)?;
        let kind = u32::from_ne_bytes(info[KIND..KIND + 4].try_into().ok()?).to_be_bytes();
        Some((kind, answer[BYTES..].try_into().ok()?))
    }
}

impl Drop for Fans {
    fn drop(&mut self) {
        // SAFETY: opened in `open`, closed only here.
        unsafe { IOServiceClose(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_are_per_second_and_never_negative() {
        let old = Moved { read: 100, write: 500, down: 0, up: 0 };
        let new = Moved { read: 300, write: 100, down: 50, up: 0 };
        assert_eq!(speed(old, new, 2.0), Moved { read: 100, write: 0, down: 25, up: 0 });
    }

    #[test]
    fn an_hour_of_what_went_through_with_gaps() {
        let mut h = Hour::default();
        h.restore(&json!([[940, 1, 1, 1, 1], [998, 5000.0, 0.0, 2000.0, 0.0], [999, "?"]]));
        let speed = |read| Moved { read, up: 3000, ..Default::default() };
        let done = h.add(1000 * 60_000, speed(1000)).unwrap();
        assert_eq!(done, json!([[998, 5000.0, 0.0, 2000.0, 0.0]]));
        assert_eq!(h.add(1000 * 60_000 + 2000, speed(3000)), None);
        let v = h.json(1000 * 60_000);
        assert_eq!(v["read"].as_array().unwrap()[57..], [json!(5), json!(-1), json!(2)]);
        assert_eq!((v["read"].as_array().unwrap().len(), &v["up"][59]), (60, &json!(3)));
    }

    #[test]
    fn a_sensor_asleep_is_left_out() {
        assert_eq!(average([80.0, -9199.4, 90.0].into_iter()), Some(85.0));
        assert_eq!(average([-9199.4].into_iter()), None);
    }

    #[test]
    fn this_mac_has_a_name() {
        assert!(computer_name().is_some_and(|name| !name.trim().is_empty()));
    }

    #[test]
    fn this_mac_has_a_disk() {
        let (total, free) = storage(c"/").unwrap();
        assert!(total > free && free > 0);
        assert!(storage(c"/nonexistent").is_none());
        let mut mac = Mac::new();
        mac.sample();
        mac.sample();
        assert!(mac.json()["read"].is_u64() && mac.json()["fans"].is_array());
    }
}
