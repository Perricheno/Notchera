//! The README's GIFs, from the frames the self-test films
//! (`PONI_SELFTEST_REEL`, see `crates/poni/src/selftest/film.rs`).
//!
//! ```text
//! media gif <frames folder> <out.gif>
//! media sheet <out.png> <columns> <width> <picture.png>...
//! ```
//!
//! `gif`: 25 frames a second, looping. No
//! dithering, so flat areas stay flat. Each frame holds only the rectangle that
//! changed, and in it only the pixels that did (the rest are transparent), with
//! a palette of its own for just those: small files, fine shades. What came out
//! coarse in a busy frame is drawn again once it stands still.
//! `sheet`: the pictures side by side, to look at a film at one glance.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

/// Hundredths of a second a frame stays.
const DELAY: u16 = 4;

struct Picture {
    w: usize,
    h: usize,
    /// Straight RGBA.
    px: Vec<[u8; 4]>,
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        ["gif", folder, out] => gif(Path::new(folder), Path::new(out)),
        ["sheet", out, columns, width, pictures @ ..] => match (columns.parse(), width.parse()) {
            (Ok(c), Ok(w)) if !pictures.is_empty() => sheet(Path::new(out), c, w, pictures),
            _ => Err("sheet: columns and width are numbers, then the pictures".into()),
        },
        _ => Err("media gif <frames folder> <out.gif> | media sheet <out.png> <columns> <width> <picture.png>...".into()),
    };
    if let Err(e) = done {
        eprintln!("{e}");
        process::exit(1);
    }
}

// ---------------------------------------------------------------- PNG

/// An 8-bit RGBA PNG, as the app writes them.
fn read_png(path: &Path) -> Result<Picture, String> {
    let bad = |why: &str| format!("{}: {why}", path.display());
    let data = fs::read(path).map_err(|e| bad(&e.to_string()))?;
    let (mut at, mut size, mut packed) = (8, None, Vec::new());
    while let Some(head) = data.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let body = data.get(at + 8..at + 8 + len).ok_or_else(|| bad("cut short"))?;
        match &head[4..8] {
            b"IHDR" => {
                if body[8..13] != [8, 6, 0, 0, 0] {
                    return Err(bad("not a plain 8-bit RGBA PNG"));
                }
                let n = |i: usize| u32::from_be_bytes([body[i], body[i + 1], body[i + 2], body[i + 3]]) as usize;
                size = Some((n(0), n(4)));
            }
            b"IDAT" => packed.extend_from_slice(body),
            _ => {}
        }
        at += 12 + len;
    }
    let (w, h) = size.ok_or_else(|| bad("not a PNG"))?;
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&packed).map_err(|e| bad(&e.to_string()))?;
    let row = w * 4;
    if raw.len() != (row + 1) * h {
        return Err(bad("wrong length"));
    }
    let mut out = vec![0u8; row * h];
    for y in 0..h {
        let line = &raw[y * (row + 1)..][..row + 1];
        for x in 0..row {
            let a = if x >= 4 { out[y * row + x - 4] } else { 0 };
            let b = if y > 0 { out[(y - 1) * row + x] } else { 0 };
            let c = if x >= 4 && y > 0 { out[(y - 1) * row + x - 4] } else { 0 };
            let guess = match line[0] {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                _ => {
                    let p = i16::from(a) + i16::from(b) - i16::from(c);
                    let far = |v: u8| (p - i16::from(v)).abs();
                    if far(a) <= far(b) && far(a) <= far(c) {
                        a
                    } else if far(b) <= far(c) {
                        b
                    } else {
                        c
                    }
                }
            };
            out[y * row + x] = line[x + 1].wrapping_add(guess);
        }
    }
    Ok(Picture { w, h, px: out.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect() })
}

fn write_png(path: &Path, p: &Picture) -> Result<(), String> {
    let mut raw = Vec::with_capacity((p.w * 4 + 1) * p.h);
    for row in p.px.chunks_exact(p.w) {
        raw.push(0);
        row.iter().for_each(|c| raw.extend_from_slice(c));
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let from = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        let crc = !out[from..].iter().fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }));
        out.extend_from_slice(&crc.to_be_bytes());
    };
    let mut head = [(p.w as u32).to_be_bytes(), (p.h as u32).to_be_bytes()].concat();
    head.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(b"IEND", &[]);
    fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
}

/// `p` at `w` pixels wide, each pixel the average of those it covers.
fn shrink(p: &Picture, w: usize) -> Picture {
    let h = (p.h * w / p.w).max(1);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1) = (y * p.h / h, ((y + 1) * p.h / h).max(y * p.h / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * p.w / w, ((x + 1) * p.w / w).max(x * p.w / w + 1));
            let (mut sum, mut n) = ([0u32; 4], 0);
            for yy in y0..y1 {
                for c in &p.px[yy * p.w + x0..yy * p.w + x1] {
                    (0..4).for_each(|i| sum[i] += u32::from(c[i]));
                    n += 1;
                }
            }
            px.push(sum.map(|s| (s / n) as u8));
        }
    }
    Picture { w, h, px }
}

fn sheet(out: &Path, columns: usize, width: usize, pictures: &[&str]) -> Result<(), String> {
    const GAP: usize = 8;
    let small: Vec<Picture> = pictures.iter().map(|p| read_png(Path::new(p)).map(|p| shrink(&p, width))).collect::<Result<_, _>>()?;
    let columns = columns.clamp(1, small.len());
    let heights: Vec<usize> = small.chunks(columns).map(|r| r.iter().map(|p| p.h).max().unwrap_or(0)).collect();
    let (w, h) = (columns * (width + GAP) + GAP, heights.iter().sum::<usize>() + (heights.len() + 1) * GAP);
    let mut all = Picture { w, h, px: vec![[255; 4]; w * h] };
    let mut top = GAP;
    for (row, height) in small.chunks(columns).zip(heights) {
        for (i, p) in row.iter().enumerate() {
            let left = GAP + i * (width + GAP);
            for (k, c) in p.px.iter().enumerate() {
                if c[3] > 127 {
                    all.px[(top + k / p.w) * w + left + k % p.w] = [c[0], c[1], c[2], 255];
                }
            }
        }
        top += height + GAP;
    }
    write_png(out, &all)
}

// ---------------------------------------------------------------- the palette

fn key(c: [u8; 4]) -> u32 {
    u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2])
}

fn rgb(k: u32) -> [f32; 3] {
    [(k >> 16 & 255) as f32, (k >> 8 & 255) as f32, (k & 255) as f32]
}

/// How far apart two colours look: dark ones are told apart best.
fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    let mean = (a[0] + b[0]) / 512.0;
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let light = (a[0] + a[1] + a[2] + b[0] + b[1] + b[2]) / 1530.0;
    ((2.0 + mean) * d[0] * d[0] + 4.0 * d[1] * d[1] + (3.0 - mean) * d[2] * d[2]) * (1.6 - light)
}

/// Up to `n` colours that stand for all of `seen` (colour, how often): the
/// median cut's boxes, then a few rounds of moving each to the middle of what
/// it stands for. Colours of large flat areas stay exactly as they are.
fn palette(seen: &[(u32, f32)], n: usize) -> Vec<u32> {
    if seen.len() <= n {
        return seen.iter().map(|s| s.0).collect();
    }
    // Shades next to each other count as one when there are very many.
    let near: Vec<(u32, f32)>;
    let seen = if seen.len() > 6000 {
        let mut m: HashMap<u32, (f32, u32, f32)> = HashMap::new();
        for &(c, k) in seen {
            let e = m.entry(c & 0xFC_FCFC).or_insert((0.0, c, 0.0));
            e.0 += k;
            if k > e.2 {
                (e.1, e.2) = (c, k);
            }
        }
        let mut v: Vec<(u32, f32)> = m.values().map(|e| (e.1, e.0)).collect();
        v.sort_by_key(|s| s.0);
        near = v;
        &near
    } else {
        seen
    };
    let all: f32 = seen.iter().map(|s| s.1).sum();
    let mut flat: Vec<(u32, f32)> = seen.iter().copied().filter(|s| s.1 > all * 0.002).collect();
    flat.sort_by(|a, b| b.1.total_cmp(&a.1));
    flat.truncate(n / 4);
    let kept: Vec<u32> = flat.iter().map(|f| f.0).collect();
    // A colour's weight grows slower than its area, so small things keep theirs.
    let rest: Vec<([f32; 3], f32)> = seen.iter().filter(|s| !kept.contains(&s.0)).map(|s| (rgb(s.0), s.1.powf(0.55))).collect();
    let mut boxes = vec![rest.clone()];
    while boxes.len() < n - kept.len() {
        let spread = |b: &[([f32; 3], f32)]| -> (f32, usize) {
            let w: f32 = b.iter().map(|c| c.1).sum();
            (0..3)
                .map(|i| {
                    let mean = b.iter().map(|c| c.0[i] * c.1).sum::<f32>() / w;
                    (b.iter().map(|c| (c.0[i] - mean).powi(2) * c.1).sum::<f32>() * [0.8, 1.2, 0.6][i], i)
                })
                .fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
        };
        let Some((at, (worst, axis))) = boxes.iter().map(|b| spread(b)).enumerate().max_by(|a, b| a.1 .0.total_cmp(&b.1 .0)) else { break };
        if worst <= 0.0 {
            break;
        }
        let mut b = boxes.swap_remove(at);
        b.sort_by(|a, b| a.0[axis].total_cmp(&b.0[axis]));
        let w: f32 = b.iter().map(|c| c.1).sum();
        let mean = b.iter().map(|c| c.0[axis] * c.1).sum::<f32>() / w;
        let cut = b.iter().position(|c| c.0[axis] > mean).unwrap_or(1).clamp(1, b.len() - 1);
        let tail = b.split_off(cut);
        boxes.push(b);
        boxes.push(tail);
    }
    let middle = |b: &[([f32; 3], f32)]| {
        let w: f32 = b.iter().map(|c| c.1).sum();
        [0, 1, 2].map(|i| b.iter().map(|c| c.0[i] * c.1).sum::<f32>() / w)
    };
    let fixed: Vec<[f32; 3]> = kept.iter().map(|k| rgb(*k)).collect();
    let mut free: Vec<[f32; 3]> = boxes.iter().map(|b| middle(b)).collect();
    for _ in 0..8 {
        let mut groups = vec![Vec::new(); free.len()];
        for c in &rest {
            let (i, _) = nearest(c.0, fixed.iter().chain(&free));
            if i >= fixed.len() {
                groups[i - fixed.len()].push(*c);
            }
        }
        for (f, g) in free.iter_mut().zip(&groups) {
            if !g.is_empty() {
                *f = middle(g);
            }
        }
    }
    let byte = |v: f32| v.round().clamp(0.0, 255.0) as u32;
    kept.into_iter().chain(free.iter().map(|c| byte(c[0]) << 16 | byte(c[1]) << 8 | byte(c[2]))).collect()
}

fn nearest<'a>(c: [f32; 3], among: impl Iterator<Item = &'a [f32; 3]>) -> (usize, f32) {
    among.enumerate().map(|(i, p)| (i, apart(c, *p))).fold((0, f32::MAX), |a, b| if b.1 < a.1 { b } else { a })
}

// ---------------------------------------------------------------- GIF

/// Closer than this to what is wanted, a pixel that moves on is left alone.
const NEAR: f32 = 60.0;
/// The same for every other frame: slight, wide changes (the light under the
/// music) go at half the pace, which the eye does not tell and the file does.
const NEAR_ODD: f32 = 3000.0;
/// Farther than this, one that stands still is drawn once more.
const FAR: f32 = 40.0;

fn gif(folder: &Path, out: &Path) -> Result<(), String> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("{}: no frames", folder.display()));
    }
    let first: usize = fs::read_to_string(folder.join("first.txt")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    let n = files.len();
    files.rotate_left(first % n);
    let frames: Vec<Picture> = files.iter().map(|f| read_png(f)).collect::<Result<_, _>>()?;
    let (w, h) = (frames[0].w, frames[0].h);
    if frames.iter().any(|f| (f.w, f.h) != (w, h)) {
        return Err("the frames differ in size".into());
    }

    let mut g = b"GIF89a".to_vec();
    let put = |g: &mut Vec<u8>, v: usize| g.extend_from_slice(&(v as u16).to_le_bytes());
    put(&mut g, w);
    put(&mut g, h);
    g.extend_from_slice(&[0x70, 0, 0]);
    g.extend_from_slice(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\x00\x00\x00");

    /// Outside the card; no colour has this value.
    const NOTHING: u32 = u32::MAX;
    let mut shown: Vec<u32> = vec![NOTHING; w * h];
    let mut before: Vec<u32> = shown.clone();
    let (mut delay_at, mut delay, mut kept) = (0, 0u16, 0);
    for (turn, f) in frames.iter().enumerate() {
        let now: Vec<u32> = f.px.iter().map(|c| if c[3] > 127 { key(*c) } else { NOTHING }).collect();
        let off = |i: usize| apart(rgb(shown[i]), rgb(now[i]));
        let due: Vec<usize> = (0..w * h).filter(|&i| now[i] != shown[i] && now[i] != NOTHING && (shown[i] == NOTHING || off(i) > if now[i] == before[i] { FAR } else if turn % 2 == 1 { NEAR_ODD } else { NEAR })).collect();
        let mut count: HashMap<u32, f32> = HashMap::new();
        for &i in &due {
            *count.entry(now[i]).or_default() += 1.0;
        }
        let mut seen: Vec<(u32, f32)> = count.into_iter().collect();
        seen.sort_by_key(|s| s.0);
        // The last index is "as it was".
        // Fewer in the wide, quick ones (the island as it opens), where no eye
        // counts them; whatever then stands still is drawn again anyway.
        let most = match due.len() {
            _ if turn == 0 => 255,
            0..=20_000 => 255,
            20_001..=60_000 => 127,
            _ => 31,
        };
        let colours = palette(&seen, most);
        let table: Vec<[f32; 3]> = colours.iter().map(|c| rgb(*c)).collect();
        let index: HashMap<u32, usize> = seen.iter().map(|(c, _)| (*c, nearest(rgb(*c), table.iter()).0)).collect();
        // One that stands still is drawn again only for a clearly better colour.
        let better = |i: usize| {
            let new = colours[index[&now[i]]];
            new != shown[i] && (now[i] != before[i] || shown[i] == NOTHING || apart(rgb(new), rgb(now[i])) < off(i) * 0.5)
        };
        let drawn: Vec<usize> = due.into_iter().filter(|&i| better(i)).collect();
        before = now.clone();
        if drawn.is_empty() && delay_at > 0 {
            // Like the one before, which only stays longer.
            delay += DELAY;
            g[delay_at..delay_at + 2].copy_from_slice(&delay.to_le_bytes());
            continue;
        }
        let mut used: Vec<usize> = drawn.iter().map(|&i| index[&now[i]]).collect();
        used.sort_unstable();
        used.dedup();
        // 2, 4, ... 256 colours: as few bits as hold them and "as it was".
        let bits = (usize::BITS - used.len().leading_zeros()).max(2);
        let keep = (1usize << bits) - 1;
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for &i in &drawn {
            (x0, x1, y0, y1) = (x0.min(i % w), x1.max(i % w + 1), y0.min(i / w), y1.max(i / w + 1));
        }
        let (pw, ph) = (x1 - x0, y1 - y0);
        let mut part = vec![keep as u8; pw * ph];
        for &i in &drawn {
            let at = used.binary_search(&index[&now[i]]).unwrap_or(keep);
            part[(i / w - y0) * pw + i % w - x0] = at as u8;
            shown[i] = colours[used[at]];
        }
        // Leave it in place; `keep` is see-through.
        g.extend_from_slice(&[0x21, 0xF9, 4, 0b0000_0101]);
        delay_at = g.len();
        delay = DELAY;
        put(&mut g, DELAY as usize);
        g.extend_from_slice(&[keep as u8, 0, 0x2C]);
        for v in [x0, y0, pw, ph] {
            put(&mut g, v);
        }
        g.push(0x80 | (bits as u8 - 1));
        for i in 0..=keep {
            let c = used.get(i).map_or(0, |u| colours[*u]);
            g.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
        }
        lzw(&part, bits, &mut g);
        kept += 1;
    }
    g.push(0x3B);
    fs::write(out, &g).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("{}: {w}x{h}, {:.2} s, {n} frames ({kept} kept), {} KB", out.display(), n as f64 * f64::from(DELAY) / 100.0, g.len().div_ceil(1024));
    Ok(())
}

/// GIF's LZW, of indices of `bits` bits.
fn lzw(data: &[u8], bits: u32, out: &mut Vec<u8>) {
    out.push(bits as u8);
    let clear = 1u16 << bits;
    let end = clear + 1;
    let mut bytes = Vec::new();
    let (mut hold, mut held) = (0u32, 0u32);
    let mut emit = |code: u16, width: u32| {
        hold |= u32::from(code) << held;
        held += width;
        while held >= 8 {
            bytes.push(hold as u8);
            hold >>= 8;
            held -= 8;
        }
    };
    let (mut width, mut next) = (bits + 1, end + 1);
    let mut known: HashMap<(u16, u8), u16> = HashMap::new();
    emit(clear, width);
    let mut run = u16::from(data[0]);
    for &b in &data[1..] {
        if let Some(&code) = known.get(&(run, b)) {
            run = code;
            continue;
        }
        emit(run, width);
        if next < 4096 {
            known.insert((run, b), next);
            if next == 1 << width {
                width += 1;
            }
            next += 1;
        } else {
            emit(clear, width);
            known.clear();
            (width, next) = (bits + 1, end + 1);
        }
        run = u16::from(b);
    }
    emit(run, width);
    // The reader has made one more entry by now, which may widen its codes.
    if next == 1 << width && width < 12 {
        width += 1;
    }
    emit(end, width);
    emit(0, 7);
    for block in bytes.chunks(255) {
        out.push(block.len() as u8);
        out.extend_from_slice(block);
    }
    out.push(0);
}
