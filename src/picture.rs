//! Inline images: iTerm2's OSC 1337 `File=` (imgcat) and the Kitty
//! graphics protocol (APC `G`), decoded to RGBA and placed on the cells
//! under the cursor of the block that printed them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::limits::Bounded;

/// Decoded, premultiplied RGBA.
pub struct Picture {
    /// Unique for the life of the process: what the atlas caches it by.
    pub id: u64,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Picture {
    pub fn new(width: usize, height: usize, mut rgba: Vec<u8>) -> Option<Arc<Picture>> {
        // The dimensions can come from a program's output (a Kitty s=/v=):
        // absurd ones must refuse, not overflow the byte count (a panic
        // in debug builds, a wrapped count — and a bogus picture whose
        // scaling then reads out of bounds — in release).
        let pixels = crate::limits::product(&[width, height, 4])?;
        if width == 0 || height == 0 || rgba.len() < pixels {
            return None;
        }
        rgba.truncate(pixels);
        for px in rgba.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            for c in &mut px[..3] {
                *c = (*c as u32 * a / 255) as u8;
            }
        }
        Some(Arc::new(Picture { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), width, height, rgba }))
    }

    /// PNG, JPEG or GIF (its first frame).
    pub fn decode(bytes: &[u8]) -> Option<Arc<Picture>> {
        let image = load(bytes)?.into_rgba8();
        let (w, h) = image.dimensions();
        Picture::new(w as usize, h as usize, image.into_raw())
    }

    /// Scaled to `w` x `h` (area-weighted down, nearest up): premultiplied
    /// RGBA. Down, each pixel averages exactly the source it covers,
    /// fractions included: whole-pixel boxes alternate sizes at ratios
    /// like 96 to 56 and step a photo's edges.
    pub fn scaled(&self, w: usize, h: usize) -> Vec<u8> {
        let (columns, rows) = (spans(self.width, w), spans(self.height, h));
        // Across, then down, in floats.
        let mut across = vec![0f32; w * self.height * 4];
        for y in 0..self.height {
            for (x, span) in columns.iter().enumerate() {
                let o = (y * w + x) * 4;
                for &(sx, weight) in span {
                    let i = (y * self.width + sx) * 4;
                    for c in 0..4 {
                        across[o + c] += self.rgba[i + c] as f32 * weight;
                    }
                }
            }
        }
        let mut out = vec![0u8; w * h * 4];
        for (y, span) in rows.iter().enumerate() {
            for x in 0..w {
                let mut sum = [0f32; 4];
                for &(sy, weight) in span {
                    let i = (sy * w + x) * 4;
                    for c in 0..4 {
                        sum[c] += across[i + c] * weight;
                    }
                }
                let o = (y * w + x) * 4;
                for c in 0..4 {
                    out[o + c] = (sum[c] + 0.5).clamp(0.0, 255.0) as u8;
                }
            }
        }
        out
    }
}

/// An encoded image (PNG, JPEG or GIF) from a program or a server,
/// decoded within limits: a file of a few bytes can claim to be gigapixels
/// across, and the decoder refuses rather than allocating that.
pub fn load(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(crate::limits::IMAGE_SIDE);
    limits.max_image_height = Some(crate::limits::IMAGE_SIDE);
    limits.max_alloc = Some(crate::limits::IMAGE_DECODE);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    reader.limits(limits);
    reader.decode().ok()
}

/// For each of `to` pixels along an axis of `from`: the source pixels it
/// takes and their weights (summing to 1). Up, the nearest one.
fn spans(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
    if to >= from {
        return (0..to).map(|i| vec![((i * from / to).min(from - 1), 1.0)]).collect();
    }
    let ratio = from as f32 / to as f32;
    (0..to)
        .map(|i| {
            let (start, end) = (i as f32 * ratio, ((i + 1) as f32 * ratio).min(from as f32));
            let mut span = Vec::new();
            let mut s = start.floor() as usize;
            while (s as f32) < end && s < from {
                let covered = (end.min(s as f32 + 1.0) - start.max(s as f32)).max(0.0);
                if covered > 0.0 {
                    span.push((s, covered / (end - start)));
                }
                s += 1;
            }
            span
        })
        .collect()
}

/// How big the program asked for the image to be.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Size {
    /// In cells; None: from the image's own size.
    pub columns: Option<usize>,
    pub rows: Option<usize>,
}

/// An image to put at the cursor.
pub struct Request {
    pub picture: Arc<Picture>,
    pub size: Size,
}

/// What the scanner hands on: an image to show, and a reply for the
/// program (Kitty's acknowledgements and queries).
#[derive(Default)]
pub struct Outcome {
    pub show: Option<Request>,
    pub reply: Option<Vec<u8>>,
}

/// iTerm2's `1337;File=name=…;inline=1;width=…:<base64>`.
pub fn iterm(body: &str) -> Outcome {
    let Some(rest) = body.strip_prefix("File=") else { return Outcome::default() };
    let Some((args, data)) = rest.split_once(':') else { return Outcome::default() };
    let mut inline = false;
    let mut size = Size::default();
    for arg in args.split(';') {
        let Some((key, value)) = arg.split_once('=') else { continue };
        // Cells as a bare number; pixels and percentages go by the image.
        let cells = || value.parse::<usize>().ok().filter(|&n| n > 0);
        match key {
            "inline" => inline = value == "1",
            "width" => size.columns = cells(),
            "height" => size.rows = cells(),
            _ => {}
        }
    }
    if !inline {
        return Outcome::default();
    }
    let show = base64(data).and_then(|bytes| Picture::decode(&bytes)).map(|picture| Request { picture, size });
    Outcome { show, reply: None }
}

/// The most base64 one chunked image may add up to before it is dropped:
/// the scanner's own cap on a single image sequence (Scanner::MAX_IMAGE),
/// applied across chunks, so a transmission that never ends can't grow
/// memory without bound.
const MAX_PENDING: usize = crate::limits::IMAGE_SEQUENCE;

/// Kitty graphics: images transmitted (in chunks) and put by id.
pub struct Kitty {
    /// The chunks of an image still arriving, and its first chunk's keys.
    pending: Option<(HashMap<char, String>, Bounded)>,
    /// Images kept by id, each with when it was stored: past `quota`
    /// bytes in all, the oldest go, as in Kitty, so a program storing
    /// image after image under new ids can't fill memory.
    stored: HashMap<u32, (u64, Arc<Picture>)>,
    stored_at: u64,
    quota: usize,
}

impl Default for Kitty {
    fn default() -> Kitty {
        Kitty { pending: None, stored: HashMap::new(), stored_at: 0, quota: crate::limits::STORED_IMAGES }
    }
}

impl Kitty {
    /// One APC `G…` command (the body after the `G`).
    pub fn command(&mut self, body: &str) -> Outcome {
        let (control, payload) = body.split_once(';').unwrap_or((body, ""));
        let mut keys: HashMap<char, String> = control
            .split(',')
            .filter_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                Some((k.chars().next()?, v.to_owned()))
            })
            .collect();
        let more = keys.get(&'m').is_some_and(|m| m == "1");
        // A continuation carries only m= (and maybe q=): the first chunk's keys rule.
        let mut data = match self.pending.take() {
            Some((first, data)) => {
                let quiet = keys.remove(&'q');
                keys = first;
                if let Some(quiet) = quiet {
                    keys.insert('q', quiet);
                }
                data
            }
            None => Bounded::new(MAX_PENDING),
        };
        if data.push(payload.trim().as_bytes()).is_err() {
            // Too much, over too many chunks: drop it whole. The next
            // command starts a new image, as if this one never began.
            self.pending = None;
            return Outcome::default();
        }
        if more {
            self.pending = Some((keys, data));
            return Outcome::default();
        }
        let get = |k: char| keys.get(&k).map(String::as_str);
        let num = |k: char| get(k).and_then(|v| v.parse::<usize>().ok());
        let id = num('i').unwrap_or(0) as u32;
        let quiet = num('q').unwrap_or(0);
        let reply = |message: &str| {
            let ok = message == "OK";
            if id == 0 || quiet >= 2 || (ok && quiet >= 1) {
                None
            } else {
                Some(format!("\x1b_Gi={id};{message}\x1b\\").into_bytes())
            }
        };
        let size = Size { columns: num('c').filter(|&n| n > 0), rows: num('r').filter(|&n| n > 0) };
        match get('a').unwrap_or("t") {
            "q" => {
                let ok = decode_kitty(&keys, &data).is_some();
                Outcome { show: None, reply: reply(if ok { "OK" } else { "EINVAL:bad image" }) }
            }
            action @ ("t" | "T") => match decode_kitty(&keys, &data) {
                Some(picture) => {
                    if id != 0 {
                        self.store(id, picture.clone());
                    }
                    let show = (action == "T").then_some(Request { picture, size });
                    Outcome { show, reply: reply("OK") }
                }
                None => Outcome { show: None, reply: reply("EINVAL:can't decode the image") },
            },
            "p" => match self.stored.get(&id) {
                Some((_, picture)) => {
                    Outcome { show: Some(Request { picture: picture.clone(), size }), reply: reply("OK") }
                }
                None => Outcome { show: None, reply: reply("ENOENT:no such image") },
            },
            "d" => {
                if matches!(get('d'), Some("I" | "i")) {
                    self.stored.remove(&id);
                }
                Outcome::default()
            }
            _ => Outcome::default(),
        }
    }
}

impl Kitty {
    /// Keeps `picture` under `id`, then drops the oldest kept until all of
    /// them fit the quota (the newest stays, whatever its size).
    fn store(&mut self, id: u32, picture: Arc<Picture>) {
        self.stored_at += 1;
        self.stored.insert(id, (self.stored_at, picture));
        let mut total: usize = self.stored.values().map(|(_, p)| p.rgba.len()).sum();
        while total > self.quota && self.stored.len() > 1 {
            let Some((&oldest, _)) = self.stored.iter().min_by_key(|(_, (at, _))| *at) else { break };
            if let Some((_, gone)) = self.stored.remove(&oldest) {
                total -= gone.rgba.len();
            }
        }
    }
}

fn decode_kitty(keys: &HashMap<char, String>, data: &[u8]) -> Option<Arc<Picture>> {
    if keys.get(&'o').is_some() || keys.get(&'t').is_some_and(|t| t != "d") {
        // Compressed data, or files and shared memory: not supported.
        return None;
    }
    let bytes = base64(std::str::from_utf8(data).ok()?)?;
    let num = |k: char| keys.get(&k).and_then(|v| v.parse::<usize>().ok());
    match num('f').unwrap_or(32) {
        100 => Picture::decode(&bytes),
        24 => {
            let (w, h) = (num('s')?, num('v')?);
            let rgba = bytes.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
            Picture::new(w, h, rgba)
        }
        32 => Picture::new(num('s')?, num('v')?, bytes),
        _ => None,
    }
}

/// Standard base64, padding optional, whitespace ignored.
pub fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buffer = buffer << 6 | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("aGVsbG8").unwrap(), b"hello");
        assert!(base64("a*b").is_none());
    }

    #[test]
    fn kitty_raw_images_arrive_in_chunks() {
        let mut kitty = Kitty::default();
        // A 1x2 RGB image: red, green, sent in two chunks.
        let data = "/wAAAP8A";
        assert!(kitty.command(&format!("a=T,f=24,s=1,v=2,i=7,m=1;{}", &data[..4])).show.is_none());
        let outcome = kitty.command(&format!("m=0;{}", &data[4..]));
        let shown = outcome.show.unwrap();
        assert_eq!((shown.picture.width, shown.picture.height), (1, 2));
        assert_eq!(&shown.picture.rgba[..4], &[255, 0, 0, 255]);
        assert_eq!(outcome.reply.unwrap(), b"\x1b_Gi=7;OK\x1b\\");
        assert!(kitty.command("a=p,i=7,q=1").show.is_some());
    }

    #[test]
    fn an_endless_chunked_image_is_dropped_and_the_next_one_still_works() {
        let mut kitty = Kitty::default();
        let chunk = "A".repeat(40 << 20);
        assert!(kitty.command(&format!("a=T,f=32,s=1,v=1,i=9,m=1;{chunk}")).show.is_none());
        // A second 40 MB chunk passes the 64 MB cap: the image is dropped.
        assert!(kitty.command(&format!("m=1;{chunk}")).show.is_none());
        // So the next, complete image is read as its own, not as the tail
        // of the dropped one.
        let outcome = kitty.command("a=T,f=24,s=1,v=2,i=7;/wAAAP8A");
        let shown = outcome.show.unwrap();
        assert_eq!((shown.picture.width, shown.picture.height), (1, 2));
    }

    #[test]
    fn stored_images_past_the_quota_drop_the_oldest() {
        // Each 2x2 RGBA image is 16 bytes; room for two.
        let mut kitty = Kitty { quota: 32, ..Kitty::default() };
        let pixels = "A".repeat(24); // 16 bytes of base64-decoded zeros, and some
        for id in 1..=3 {
            assert!(kitty.command(&format!("a=t,f=32,s=2,v=2,i={id},q=2;{pixels}")).reply.is_none());
        }
        assert!(kitty.command("a=p,i=1,q=2").show.is_none(), "the oldest went");
        assert!(kitty.command("a=p,i=2,q=2").show.is_some());
        assert!(kitty.command("a=p,i=3,q=2").show.is_some());
        // Stored again, an image counts as new.
        kitty.command(&format!("a=t,f=32,s=2,v=2,i=2,q=2;{pixels}"));
        kitty.command(&format!("a=t,f=32,s=2,v=2,i=4,q=2;{pixels}"));
        assert!(kitty.command("a=p,i=3,q=2").show.is_none());
        assert!(kitty.command("a=p,i=2,q=2").show.is_some());
    }

    #[test]
    fn an_image_claiming_to_be_huge_is_refused_before_decoding() {
        let png = |width: u32| {
            let mut png = Vec::new();
            image::GrayImage::new(width, 1)
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            png
        };
        assert!(Picture::decode(&png(100)).is_some());
        // A few hundred bytes of PNG, wider than any screen: refused.
        assert!(Picture::decode(&png(crate::limits::IMAGE_SIDE + 1)).is_none());
    }

    #[test]
    fn iterm_needs_inline() {
        // A 1x1 PNG: shown when it says so, else a download, not a picture.
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        assert!(iterm(&format!("File=name=eA==;inline=1:{png}")).show.is_some());
        assert!(iterm(&format!("File=name=eA==;inline=0:{png}")).show.is_none());
        assert!(iterm(&format!("File=name=eA==:{png}")).show.is_none());
    }

    #[test]
    fn absurd_dimensions_are_refused_not_overflowed() {
        assert!(Picture::new(1 << 33, 1 << 33, vec![0; 16]).is_none());
        assert!(Picture::new(usize::MAX, 2, vec![0; 16]).is_none());
        // Through the Kitty path too: huge s=/v= keys, a tiny payload.
        let keys =
            HashMap::from([('f', "32".to_owned()), ('s', "9999999999".to_owned()), ('v', "9999999999".to_owned())]);
        assert!(decode_kitty(&keys, b"AAAA").is_none());
        // Ordinary pictures are untouched.
        assert!(Picture::new(2, 1, vec![0; 8]).is_some());
        assert!(Picture::new(2, 2, vec![0; 8]).is_none());
    }

    #[test]
    fn scaling_averages() {
        let picture = Picture::new(2, 1, vec![255, 255, 255, 255, 0, 0, 0, 255]).unwrap();
        assert_eq!(picture.scaled(1, 1), vec![128, 128, 128, 255]);
    }

    #[test]
    fn scaling_down_weighs_partly_covered_pixels() {
        // 3 to 2: each takes one whole pixel and half the middle one.
        let rgba = [0u8, 0, 0, 255, 90, 90, 90, 255, 180, 180, 180, 255].to_vec();
        let picture = Picture::new(3, 1, rgba).unwrap();
        assert_eq!(picture.scaled(2, 1), vec![30, 30, 30, 255, 150, 150, 150, 255]);
        // Up stays nearest: crisp pixel art.
        let picture = Picture::new(2, 1, vec![0, 0, 0, 255, 255, 255, 255, 255]).unwrap();
        assert_eq!(picture.scaled(4, 1), vec![0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255]);
    }
}
