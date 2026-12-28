//! How busy this Mac's processors and memory are, minute by minute for an hour.

use super::keep;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const MINUTES: i64 = 60;
const HOST_CPU_LOAD: i32 = 3;
const HOST_VM64: i32 = 4;

extern "C" {
    static vm_page_size: usize;
    fn mach_host_self() -> u32;
    fn host_statistics(host: u32, flavor: i32, out: *mut u32, count: *mut u32) -> i32;
    fn host_statistics64(host: u32, flavor: i32, out: *mut u32, count: *mut u32) -> i32;
    fn sysctlbyname(
        name: *const std::ffi::c_char,
        old: *mut std::ffi::c_void,
        len: *mut usize,
        new: *const u8,
        new_len: usize,
    ) -> i32;
}

/// Sums and how many samples are in them.
#[derive(Clone, Copy, Default)]
struct Minute {
    cpu: f64,
    ram: f64,
    /// The part of `ram` that is swap.
    swap: f64,
    n: f64,
}

pub struct Load {
    host: u32,
    total: u64,
    /// User, system, idle and nice, as counted since the Mac started.
    ticks: Option<[u32; 4]>,
    read: i64,
    cpu: f64,
    /// Bytes in memory, and in the swap files because they didn't fit.
    used: u64,
    swap: u64,
    minutes: BTreeMap<i64, Minute>,
}

impl Load {
    pub fn new() -> Self {
        let (mut total, mut len) = (0u64, 8);
        // SAFETY: hw.memsize is a u64 and `len` says so.
        let ok =
            unsafe { sysctlbyname(c"hw.memsize".as_ptr(), (&raw mut total).cast(), &mut len, std::ptr::null(), 0) }
                == 0;
        let mut l = Load {
            // SAFETY: takes nothing; asked once, because each call adds a reference.
            host: unsafe { mach_host_self() },
            total: if ok { total } else { 0 },
            ticks: None,
            read: 0,
            cpu: 0.0,
            used: 0,
            swap: 0,
            minutes: BTreeMap::new(),
        };
        let hour = std::time::Duration::from_secs(60 * 60);
        l.restore(keep::load("load.json", hour).map_or(Value::Null, |k| k.0));
        l
    }

    fn restore(&mut self, old: Value) {
        for m in old.as_array().into_iter().flatten() {
            if let (Some(at), Some(cpu), Some(ram)) = (m[0].as_i64(), m[1].as_f64(), m[2].as_f64()) {
                let swap = m[3].as_f64().unwrap_or(0.0);
                self.minutes.insert(at, Minute { cpu, ram, swap, n: 1.0 });
            }
        }
    }

    /// Every 2 s; oftener is only noise.
    pub fn sample(&mut self, now: i64) {
        if now - self.read < 2000 {
            return;
        }
        self.read = now;
        let (Some(ticks), Some(used)) = (cpu_ticks(self.host), ram_used(self.host)) else { return };
        let busy = self.ticks.replace(ticks).and_then(|old| busy(old, ticks));
        self.used = used;
        self.swap = swap_used().unwrap_or(0);
        // The first look has nothing to compare with.
        if let Some(busy) = busy {
            let share = |b: u64| b as f64 / self.total.max(1) as f64;
            self.add(now, busy, share(used + self.swap), share(self.swap));
        }
    }

    fn add(&mut self, now: i64, cpu: f64, ram: f64, swap: f64) {
        self.cpu = cpu;
        let at = now / 60_000;
        let new = !self.minutes.contains_key(&at);
        let m = self.minutes.entry(at).or_default();
        *m = Minute { cpu: m.cpu + cpu, ram: m.ram + ram, swap: m.swap + swap, n: m.n + 1.0 };
        if new {
            self.minutes.retain(|k, _| *k > at - MINUTES);
            let done: Vec<Value> =
                self.minutes.range(..at).map(|(k, m)| json!([k, m.cpu / m.n, m.ram / m.n, m.swap / m.n])).collect();
            keep::save("load.json", &json!(done));
        }
    }

    /// Memory is with swap, so it can pass 100. Whole percents, oldest first; -1 for a minute nobody measured.
    pub fn json(&self, now: i64) -> Value {
        if self.minutes.is_empty() {
            return Value::Null;
        }
        let at = now / 60_000;
        let line = |pick: fn(&Minute) -> f64| -> Vec<i64> {
            (at - MINUTES + 1..=at)
                .map(|k| self.minutes.get(&k).map_or(-1, |m| (pick(m) / m.n * 100.0).round() as i64))
                .collect()
        };
        let gb = |b: u64| (b as f64 / (1u64 << 30) as f64 * 10.0).round() / 10.0;
        json!({
            "cpu": (self.cpu * 100.0).round() as i64,
            "ram_used": gb(self.used + self.swap), "swap": gb(self.swap), "ram_total": gb(self.total),
            "cpu_hour": line(|m| m.cpu), "ram_hour": line(|m| m.ram), "swap_hour": line(|m| m.swap),
        })
    }
}

/// The share of time not idle between two looks. The counters wrap around.
fn busy(old: [u32; 4], new: [u32; 4]) -> Option<f64> {
    let d: [f64; 4] = std::array::from_fn(|i| new[i].wrapping_sub(old[i]) as f64);
    let all: f64 = d.iter().sum();
    (all > 0.0).then(|| 1.0 - d[2] / all)
}

fn cpu_ticks(host: u32) -> Option<[u32; 4]> {
    let (mut t, mut n) = ([0u32; 4], 4);
    // SAFETY: `n` is the room in `t`, in 32-bit words.
    (unsafe { host_statistics(host, HOST_CPU_LOAD, t.as_mut_ptr(), &mut n) } == 0).then_some(t)
}

/// "Memory Used" as Activity Monitor counts it: apps, wired and compressed, not
/// the file cache, which is given back when needed.
fn ram_used(host: u32) -> Option<u64> {
    // struct vm_statistics64 as 32-bit words.
    const WORDS: usize = 38;
    const WIRED: usize = 3;
    const PURGEABLE: usize = 22;
    const COMPRESSED: usize = 32;
    const INTERNAL: usize = 35;
    let (mut w, mut n) = ([0u32; WORDS], WORDS as u32);
    // SAFETY: `n` is the room in `w`, in 32-bit words.
    if unsafe { host_statistics64(host, HOST_VM64, w.as_mut_ptr(), &mut n) } != 0 {
        return None;
    }
    let pages = (w[INTERNAL] as u64).saturating_sub(w[PURGEABLE] as u64) + w[WIRED] as u64 + w[COMPRESSED] as u64;
    // SAFETY: set by the system before main and never changed.
    Some(pages * unsafe { vm_page_size } as u64)
}

fn swap_used() -> Option<u64> {
    // struct xsw_usage: total, available and used bytes, then the page size and a flag.
    let (mut swap, mut len) = ([0u64; 4], 32);
    // SAFETY: `len` is the room in `swap`, in bytes.
    let got =
        unsafe { sysctlbyname(c"vm.swapusage".as_ptr(), swap.as_mut_ptr().cast(), &mut len, std::ptr::null(), 0) };
    (got == 0 && len == 32).then_some(swap[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_share_survives_a_wrap() {
        assert_eq!(busy([0; 4], [15, 10, 75, 0]), Some(0.25));
        assert_eq!(busy([u32::MAX, 0, 0, 0], [49, 0, 50, 0]), Some(0.5));
        assert_eq!(busy([5; 4], [5; 4]), None);
    }

    #[test]
    fn an_hour_with_gaps() {
        let mut l = Load {
            host: 0,
            total: 1 << 36,
            ticks: None,
            read: 0,
            cpu: 0.0,
            used: 1 << 35,
            swap: 1 << 33,
            minutes: BTreeMap::new(),
        };
        assert_eq!(l.json(0), Value::Null);
        l.restore(json!([[940, 0.5, 0.25], [998, 0.4, 0.5, 0.1]]));
        l.minutes.insert(1000, Minute { cpu: 0.5, ram: 1.0, swap: 0.4, n: 2.0 });
        let v = l.json(1000 * 60_000);
        assert_eq!(v["cpu_hour"].as_array().unwrap().len(), 60);
        assert_eq!(v["cpu_hour"].as_array().unwrap()[57..], [json!(40), json!(-1), json!(25)]);
        assert_eq!(v["ram_hour"][59], 50);
        assert_eq!((&v["swap_hour"][57], &v["swap_hour"][59]), (&json!(10), &json!(20)));
        assert_eq!((&v["ram_used"], &v["ram_total"]), (&json!(40.0), &json!(64.0)));
    }

    #[test]
    fn this_mac_gives_believable_numbers() {
        let l = Load::new();
        let used = ram_used(l.host).unwrap();
        assert!(used > 1 << 30 && used < l.total, "{used} of {}", l.total);
        assert!(swap_used().is_some());
        assert!(cpu_ticks(l.host).unwrap()[2] > 0);
    }
}
