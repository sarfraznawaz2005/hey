//! Text from images for models that cannot see (PLAN 33): PP-OCRv6 small with ONNX Runtime, on the CPU.
//! One model finds the text boxes, the other reads each box. Both leave the RAM after each image.
//! With the extra download, formulas come from formula.rs and take their place in the lines (PLAN 64).
use crate::formula::{self, Found};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, imageops};
use ort::{environment::Environment, ep, session::Session, value::Tensor};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub const NO_TEXT: &str =
    "No text found. To ask about the picture itself, pick a vision model on the Models page.";
/// The letters the reader knows, in the order of its output (from the model's inference.yml).
const LETTERS: &str = include_str!("ocr-letters.txt");
/// Longest side for the box finder. 1600 = small text on phone photos stays readable at about 0.65 GB RAM.
const MAX_SIDE: f32 = 1600.0;
/// Limits from the box finder's inference.yml.
const INK: f32 = 0.2;
const BOX_SCORE: f32 = 0.45;
const UNCLIP: f32 = 1.4;
/// A box read with less than this is not text (or letters the model does not know).
const SURE: f32 = 0.5;
/// A page that reads worse than this may be turned.
const UPRIGHT: f32 = 0.7;

type P = (f32, f32);

/// A turned rectangle: center, half size, and the direction of its long reading side.
#[derive(Clone, Debug)]
struct Box4 {
    c: P,
    hw: f32,
    hh: f32,
    u: P,
    /// The number of a formula: its text comes from formula.rs.
    formula: Option<usize>,
}

/// The text of one picture.
pub fn read(dir: &Path, formulas: Option<&Path>, bytes: &[u8]) -> Result<String, String> {
    let img = decode(bytes)?;
    Reader::open(dir, formulas)?.read(&img)
}

/// The loaded text and formula finders, for one picture or many pages.
pub struct Reader {
    env: &'static Environment,
    finder: Session,
    reader: Session,
    maths: Option<Session>,
    formulas: Option<PathBuf>,
}

fn failed(e: ort::Error) -> String {
    format!("Cannot read the text of the image: {e}")
}

impl Reader {
    pub fn open(dir: &Path, formulas: Option<&Path>) -> Result<Self, String> {
        let env = runtime(dir)?;
        Ok(Self {
            env,
            finder: open(env, &dir.join("det.onnx")).map_err(failed)?,
            reader: open(env, &dir.join("rec.onnx")).map_err(failed)?,
            maths: formulas
                .map(|d| formula::finder(env, d))
                .transpose()
                .map_err(failed)?,
            formulas: formulas.map(Path::to_path_buf),
        })
    }

    /// All text in the image, line by line. Columns far apart on one line get a tab between them.
    pub fn read(&mut self, img: &RgbImage) -> Result<String, String> {
        let e = failed;
        let Self {
            env,
            finder,
            reader,
            maths,
            formulas,
        } = self;
        let env = *env;
        let mut page = |img: &RgbImage, found: Option<Vec<Found>>| {
            let found = match (found, maths.as_mut()) {
                (Some(f), _) => f,
                (None, Some(m)) => formula::find(m, img)?,
                (None, None) => Vec::new(),
            };
            page(finder, reader, img, &found).map(|(text, score)| (text, score, found))
        };
        let (mut text, mut score, mut found) = page(img, None).map_err(e)?;
        let mut upright = None;
        // A photo saved sideways or upside down reads badly: turn it, and keep the best reading.
        if score.is_some_and(|s| s < UPRIGHT) {
            for turn in [imageops::rotate90, imageops::rotate270, imageops::rotate180] {
                let turned = turn(img);
                let (t, s, f) = page(&turned, None).map_err(e)?;
                if s > score {
                    (text, score, found, upright) = (t, s, f, Some(turned));
                }
            }
        }
        if let (Some(dir), false) = (formulas.as_deref(), found.is_empty()) {
            let img = upright.as_ref().unwrap_or(img);
            let mut latex = formula::read(env, dir, img, &found).map_err(e)?;
            // Not a formula after all: the text reader gets that place back.
            if latex.iter().any(Option::is_none) {
                let mut keep = latex.iter().map(Option::is_some);
                found.retain(|_| keep.next() == Some(true));
                latex.retain(Option::is_some);
                text = page(img, Some(found)).map_err(e)?.0;
            }
            for (i, l) in latex.iter().flatten().enumerate() {
                text = text.replace(&mark(i), l);
            }
        }
        // One letter alone is a shape in a drawing, not text.
        if text.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
            return Err(NO_TEXT.into());
        }
        Ok(text)
    }
}

/// Stands for formula `i` in the text until it is read. No text reader writes this letter.
fn mark(i: usize) -> String {
    format!("\u{1}{i}\u{1}")
}

/// The text, and how well the page reads (0-1): how sure the reader is; tall boxes count as 0. None = no boxes.
fn page(
    finder: &mut Session,
    reader: &mut Session,
    img: &RgbImage,
    formulas: &[Found],
) -> ort::Result<(String, Option<f32>)> {
    let boxes = around(find(finder, img)?, formulas);
    let (count, mut sum) = (boxes.iter().filter(|b| b.formula.is_none()).count(), 0.0);
    let letters: Vec<char> = LETTERS.chars().collect();
    let mut out = String::new();
    for line in lines(boxes) {
        let mut last: Option<&Box4> = None;
        for b in &line {
            let cut;
            let (mut text, mut sure) = if let Some(i) = b.formula {
                (mark(i), 1.0)
            } else {
                cut = crop(img, b);
                letters_in(reader, &letters, &cut)?
            };
            if b.formula.is_some() {
                // no text to judge
            } else if b.hh > b.hw * 1.5 {
                // Taller than wide: one letter, or a line that runs up the page. Keep the better reading.
                let (t, s) = letters_in(reader, &letters, &imageops::rotate90(&crop(img, b)))?;
                if s > sure {
                    (text, sure) = (t, s);
                }
            } else {
                sum += sure;
            }
            let text = text.trim_matches(|c: char| c.is_whitespace());
            if text.is_empty() || sure < SURE {
                continue;
            }
            if let Some(l) = last {
                let gap = (b.c.0 - l.c.0).hypot(b.c.1 - l.c.1) - b.hw - l.hw;
                out.push(if gap > 3.0 * b.hh { '\t' } else { ' ' });
            }
            out.push_str(text);
            last = Some(b);
        }
        if last.is_some() {
            out.push('\n');
        }
    }
    let score = (count > 0).then(|| sum / count as f32);
    Ok((out.trim_end().to_string(), score))
}

/// Text boxes give their place to the formulas: a box inside one goes, a box across one is cut.
fn around(text: Vec<Box4>, formulas: &[Found]) -> Vec<Box4> {
    let mut out = Vec::new();
    for t in text {
        // What is left of the box, from its middle along the line.
        let mut left = vec![(-t.hw, t.hw)];
        for f in formulas {
            let [x0, y0, x1, y1] = f.r;
            let (dx, dy) = ((x0 + x1) / 2.0 - t.c.0, (y0 + y1) / 2.0 - t.c.1);
            let (at, off) = (dx * t.u.0 + dy * t.u.1, dy * t.u.0 - dx * t.u.1);
            let (hw, hh) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
            let both = t.hh.min(off + hh) - (-t.hh).max(off - hh);
            if both < t.hh.min(hh) {
                continue; // another line
            }
            left = left
                .into_iter()
                .flat_map(|(a, b)| [(a, b.min(at - hw)), (a.max(at + hw), b)])
                .filter(|(a, b)| b - a > t.hh * 0.8 || (*a, *b) == (-t.hw, t.hw))
                .collect();
        }
        left.dedup();
        out.extend(left.into_iter().map(|(a, b)| {
            let mid = (a + b) / 2.0;
            Box4 {
                c: (t.c.0 + mid * t.u.0, t.c.1 + mid * t.u.1),
                hw: (b - a) / 2.0,
                ..t.clone()
            }
        }));
    }
    out.extend(formulas.iter().enumerate().map(|(i, f)| {
        let [x0, y0, x1, y1] = f.r;
        Box4 {
            c: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            hw: (x1 - x0) / 2.0,
            hh: (y1 - y0) / 2.0,
            u: (1.0, 0.0),
            formula: Some(i),
        }
    }));
    out
}

/// ONNX Runtime from our own folder, loaded once.
fn runtime(dir: &Path) -> Result<&'static Environment, String> {
    static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();
    let dll = dir.join("onnxruntime.dll");
    for f in [&dll, &dir.join("det.onnx"), &dir.join("rec.onnx")] {
        if !f.is_file() {
            return Err(format!(
                "Cannot read text from images: {} is missing.",
                f.display()
            ));
        }
    }
    ENV.get_or_init(|| {
        ort::init_from(&dll)
            .map_err(|e| e.to_string())?
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| format!("Cannot start ONNX Runtime: {e}"))
}

pub fn open(env: &Environment, model: &Path) -> ort::Result<Session> {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    // No arena: images differ in size, and it would keep the RAM of the biggest one.
    Ok(Session::builder(env)?
        .with_intra_threads((cores / 2).max(1))?
        .with_memory_pattern(false)?
        .with_execution_providers([ep::CPU::default().with_arena_allocator(false).build()])?
        .commit_from_file(model)?)
}

/// Phone photos are turned upright (EXIF), and see-through parts become white.
pub fn decode(bytes: &[u8]) -> Result<RgbImage, String> {
    let bad = |e: image::ImageError| format!("Cannot open the image: {e}");
    let mut d = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(bad)?;
    let turn = d.orientation().map_err(bad)?;
    let mut img = DynamicImage::from_decoder(d).map_err(bad)?;
    img.apply_orientation(turn);
    if !img.color().has_alpha() {
        return Ok(img.into_rgb8());
    }
    let mut white = RgbImage::from_pixel(img.width(), img.height(), image::Rgb([255; 3]));
    for (to, from) in white.pixels_mut().zip(img.into_rgba8().pixels()) {
        let a = from[3] as u32;
        for k in 0..3 {
            to[k] = ((from[k] as u32 * a + 255 * (255 - a)) / 255) as u8;
        }
    }
    Ok(white)
}

/// Pixels as the models want them: one plane per color, each `(v / 255 - mean) / std`.
/// The text models want blue first, the formula models red.
pub fn planes(img: &RgbImage, mean: [f32; 3], std: [f32; 3], red_first: bool) -> Vec<f32> {
    (0..3)
        .flat_map(|k| {
            img.pixels().map(move |p| {
                (p[if red_first { k } else { 2 - k }] as f32 / 255.0 - mean[k]) / std[k]
            })
        })
        .collect()
}

pub fn run(s: &mut Session, w: u32, h: u32, data: Vec<f32>) -> ort::Result<(Vec<i64>, Vec<f32>)> {
    let input = Tensor::from_array(([1, 3, h as usize, w as usize], data))?;
    let out = s.run(ort::inputs![input])?;
    let (shape, v) = out[0].try_extract_tensor::<f32>()?;
    Ok((shape.to_vec(), v.to_vec()))
}

fn find(s: &mut Session, img: &RgbImage) -> ort::Result<Vec<Box4>> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    // Small images are made bigger, big ones smaller. The model needs sides that are a multiple of 32.
    let k = (736.0 / w.min(h)).max(1.0).min(MAX_SIDE / w.max(h));
    let side = |v: f32| ((v * k / 32.0).round() as u32 * 32).max(32);
    let (nw, nh) = (side(w), side(h));
    let small = imageops::resize(img, nw, nh, imageops::FilterType::Triangle);
    let data = planes(&small, [0.485, 0.456, 0.406], [0.229, 0.224, 0.225], false);
    let (_, map) = run(s, nw, nh, data)?;
    Ok(boxes(
        &map,
        nw as usize,
        nh as usize,
        w / nw as f32,
        h / nh as f32,
    ))
}

/// Text boxes from the ink map: each connected spot gets its smallest turned rectangle, made a bit bigger.
fn boxes(map: &[f32], w: usize, h: usize, sx: f32, sy: f32) -> Vec<Box4> {
    let mut seen = vec![false; map.len()];
    let mut out = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] <= INK {
            continue;
        }
        seen[start] = true;
        let (mut todo, mut sum, mut n) = (vec![start], 0.0, 0);
        // Per row, only the first and last pixel can be a corner.
        let mut rows = std::collections::BTreeMap::<usize, (usize, usize)>::new();
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            sum += map[i];
            n += 1;
            let r = rows.entry(y).or_insert((x, x));
            *r = (r.0.min(x), r.1.max(x));
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = ny * w + nx;
                    if !seen[j] && map[j] > INK {
                        seen[j] = true;
                        todo.push(j);
                    }
                }
            }
        }
        if sum / (n as f32) < BOX_SCORE {
            continue;
        }
        let pts: Vec<P> = rows
            .iter()
            .flat_map(|(&y, &(a, b))| [(a as f32, y as f32), (b as f32, y as f32)])
            .collect();
        let Some(mut b) = smallest_rect(&hull(pts)) else {
            continue;
        };
        if b.hw.min(b.hh) < 1.5 {
            continue;
        }
        let grow = b.hw * b.hh * UNCLIP / (b.hw + b.hh);
        (b.hw, b.hh) = (b.hw + grow, b.hh + grow);
        out.push(scale(&b, sx, sy));
    }
    out
}

/// The same box in the full-size image. The two scales differ by under 5 % (sides round to 32).
fn scale(b: &Box4, sx: f32, sy: f32) -> Box4 {
    let (ux, uy) = (b.u.0 * sx, b.u.1 * sy);
    let (vx, vy) = (-b.u.1 * sx, b.u.0 * sy);
    let (lu, lv) = (ux.hypot(uy), vx.hypot(vy));
    Box4 {
        c: (b.c.0 * sx, b.c.1 * sy),
        hw: b.hw * lu,
        hh: b.hh * lv,
        u: (ux / lu, uy / lu),
        formula: b.formula,
    }
}

/// Convex hull (monotone chain).
fn hull(mut p: Vec<P>) -> Vec<P> {
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup();
    let half = |it: &mut dyn Iterator<Item = &P>| {
        let mut o: Vec<P> = Vec::new();
        for &c in it {
            while let [.., a, b] = o[..] {
                if (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0) > 0.0 {
                    break;
                }
                o.pop();
            }
            o.push(c);
        }
        o.pop();
        o
    };
    let mut a = half(&mut p.iter());
    a.extend(half(&mut p.iter().rev()));
    a
}

/// The smallest rectangle around a hull; one of its sides always lies on a hull side.
fn smallest_rect(h: &[P]) -> Option<Box4> {
    let mut best: Option<(f32, Box4)> = None;
    for i in 0..h.len() {
        let (a, b) = (h[i], h[(i + 1) % h.len()]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        if len == 0.0 {
            continue;
        }
        let mut u = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        // The reading direction is the side nearest to left-to-right.
        if u.0.abs() < u.1.abs() {
            u = (-u.1, u.0);
        }
        if u.0 < 0.0 {
            u = (-u.0, -u.1);
        }
        let range = |d: P| {
            h.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                let t = p.0 * d.0 + p.1 * d.1;
                (lo.min(t), hi.max(t))
            })
        };
        let v = (-u.1, u.0);
        let ((u0, u1), (v0, v1)) = (range(u), range(v));
        let area = (u1 - u0) * (v1 - v0);
        if best.as_ref().is_none_or(|(x, _)| area < *x) {
            let (mu, mv) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
            let c = (mu * u.0 + mv * v.0, mu * u.1 + mv * v.1);
            best = Some((
                area,
                Box4 {
                    c,
                    hw: (u1 - u0) / 2.0,
                    hh: (v1 - v0) / 2.0,
                    u,
                    formula: None,
                },
            ));
        }
    }
    best.map(|(_, b)| b)
}

/// Boxes in reading order: lines from top to bottom, each from left to right, also on a tilted page.
/// shortcut: text columns side by side (a newspaper) are read across; add a layout model if users need them.
fn lines(mut b: Vec<Box4>) -> Vec<Vec<Box4>> {
    // The tilt of the page = the middle tilt of the wide boxes (short ones have no clear direction).
    let mut tilt: Vec<f32> = b
        .iter()
        .filter(|b| b.hw > 3.0 * b.hh && b.formula.is_none())
        .map(|b| b.u.1.atan2(b.u.0))
        .collect();
    tilt.sort_by(f32::total_cmp);
    let (sin, cos) = tilt.get(tilt.len() / 2).copied().unwrap_or(0.0).sin_cos();
    let x = |b: &Box4| b.c.0 * cos + b.c.1 * sin;
    let y = |b: &Box4| b.c.1 * cos - b.c.0 * sin;
    b.sort_by(|p, q| y(p).total_cmp(&y(q)));
    let mut out: Vec<Vec<Box4>> = Vec::new();
    for b in b {
        match out.last_mut() {
            Some(l) if y(&b) - y(&l[0]) < b.hh.min(l[0].hh) => l.push(b),
            _ => out.push(vec![b]),
        }
    }
    for l in &mut out {
        l.sort_by(|p, q| x(p).total_cmp(&x(q)));
    }
    out
}

/// The box cut out of the image and turned level, 48 pixels high on its short side.
fn crop(img: &RgbImage, b: &Box4) -> RgbImage {
    let k = 24.0 / b.hw.min(b.hh);
    let (w, h) = (
        (b.hw * 2.0 * k).round() as u32,
        (b.hh * 2.0 * k).round() as u32,
    );
    // Big letters: the mean of a few points for each pixel, else thin lines get lost.
    let n = ((1.0 / k).ceil() as u32).clamp(1, 4);
    let (mw, mh) = (img.width() as i32 - 1, img.height() as i32 - 1);
    let at = |x: f32, y: f32| {
        let (fx, fy) = (x.floor(), y.floor());
        let px = |x: i32, y: i32| {
            img.get_pixel(x.clamp(0, mw) as u32, y.clamp(0, mh) as u32)
                .0
        };
        let (ix, iy, tx, ty) = (fx as i32, fy as i32, x - fx, y - fy);
        let (a, b, c, d) = (
            px(ix, iy),
            px(ix + 1, iy),
            px(ix, iy + 1),
            px(ix + 1, iy + 1),
        );
        [0, 1, 2].map(|i| {
            (a[i] as f32 * (1.0 - tx) + b[i] as f32 * tx) * (1.0 - ty)
                + (c[i] as f32 * (1.0 - tx) + d[i] as f32 * tx) * ty
        })
    };
    RgbImage::from_fn(w.max(1), h.max(1), |i, j| {
        let mut sum = [0.0; 3];
        for s in 0..n * n {
            let du = (i as f32 + ((s % n) as f32 + 0.5) / n as f32) / k - b.hw;
            let dv = (j as f32 + ((s / n) as f32 + 0.5) / n as f32) / k - b.hh;
            let p = at(
                b.c.0 + du * b.u.0 - dv * b.u.1,
                b.c.1 + du * b.u.1 + dv * b.u.0,
            );
            for c in 0..3 {
                sum[c] += p[c];
            }
        }
        image::Rgb(sum.map(|v| (v / (n * n) as f32) as u8))
    })
}

/// Reads one box: the text, and how sure the model is (0-1).
fn letters_in(s: &mut Session, letters: &[char], img: &RgbImage) -> ort::Result<(String, f32)> {
    let w = (img.width() as f32 * 48.0 / img.height() as f32)
        .round()
        .max(48.0) as u32;
    let img = imageops::resize(img, w, 48, imageops::FilterType::Triangle);
    let (shape, v) = run(s, w, 48, planes(&img, [0.5; 3], [0.5; 3], false))?;
    Ok(decode_steps(
        &v,
        *shape.last().unwrap_or(&1) as usize,
        letters,
    ))
}

/// Best letter per step; a repeat is the same letter, class 0 is "no letter", the last class is a space.
fn decode_steps(v: &[f32], classes: usize, letters: &[char]) -> (String, f32) {
    let (mut text, mut sum, mut n, mut last) = (String::new(), 0.0, 0, 0);
    for step in v.chunks_exact(classes.max(1)) {
        let (k, p) = step
            .iter()
            .enumerate()
            .fold((0, f32::MIN), |m, (i, &p)| if p > m.1 { (i, p) } else { m });
        if k != 0 && k != last {
            text.push(letters.get(k - 1).copied().unwrap_or(' '));
            sum += p;
            n += 1;
        }
        last = k;
    }
    (text, if n == 0 { 0.0 } else { sum / n as f32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_tilted_box() {
        // A bar of 60 x 10, turned by 20 degrees around (50, 50).
        let (sin, cos) = 20f32.to_radians().sin_cos();
        let mut map = vec![0.0; 100 * 100];
        for y in 0..100 {
            for x in 0..100 {
                let (dx, dy) = (x as f32 - 50.0, y as f32 - 50.0);
                if (dx * cos + dy * sin).abs() <= 30.0 && (dy * cos - dx * sin).abs() <= 5.0 {
                    map[y * 100 + x] = 0.9;
                }
            }
        }
        map[0] = 0.9; // one bright pixel is not text
        let b = boxes(&map, 100, 100, 2.0, 2.0);
        assert_eq!(b.len(), 1);
        let b = &b[0];
        let grow = 30.0 * 5.0 * UNCLIP / 35.0;
        assert!(
            (b.c.0 - 100.0).abs() < 2.0 && (b.c.1 - 100.0).abs() < 2.0,
            "{b:?}"
        );
        assert!(
            (b.hw - 2.0 * (30.0 + grow)).abs() < 3.0 && (b.hh - 2.0 * (5.0 + grow)).abs() < 3.0,
            "{b:?}"
        );
        assert!(
            (b.u.1.atan2(b.u.0).to_degrees() - 20.0).abs() < 2.0,
            "{b:?}"
        );
    }

    #[test]
    fn a_tilted_table_keeps_its_rows() {
        let (sin, cos) = 5f32.to_radians().sin_cos();
        let mut b = Vec::new();
        for row in 0..3 {
            for col in 0..3 {
                let (x, y) = (col as f32 * 300.0, row as f32 * 40.0);
                b.push(Box4 {
                    c: (x * cos - y * sin, x * sin + y * cos),
                    hw: 60.0 + (row * 3 + col) as f32,
                    hh: 12.0,
                    u: (cos, sin),
                    formula: None,
                });
            }
        }
        b.reverse();
        let got: Vec<Vec<i32>> = lines(b)
            .iter()
            .map(|l| l.iter().map(|b| b.hw as i32 - 60).collect())
            .collect();
        assert_eq!(got, [[0, 1, 2], [3, 4, 5], [6, 7, 8]]);
    }

    #[test]
    fn a_formula_takes_its_place_in_the_line() {
        let word = |x: f32, y: f32, hw: f32| Box4 {
            c: (x, y),
            hw,
            hh: 10.0,
            u: (1.0, 0.0),
            formula: None,
        };
        let f = |r| Found {
            r,
            sure: 0.9,
            alone: false,
        };
        // "Let <formula> for all x" is one box; the line under it is a box inside its own formula.
        let text = vec![
            word(200.0, 20.0, 190.0),
            word(100.0, 80.0, 40.0),
            word(200.0, 140.0, 190.0),
        ];
        let got = lines(around(
            text,
            &[f([60.0, 8.0, 150.0, 34.0]), f([50.0, 60.0, 160.0, 105.0])],
        ));
        let got: Vec<Vec<(i32, i32, Option<usize>)>> = got
            .iter()
            .map(|l| {
                l.iter()
                    .map(|b| ((b.c.0 - b.hw) as i32, (b.c.0 + b.hw) as i32, b.formula))
                    .collect()
            })
            .collect();
        assert_eq!(
            got,
            [
                vec![(10, 60, None), (60, 150, Some(0)), (150, 390, None)],
                vec![(50, 160, Some(1))],
                vec![(10, 390, None)],
            ]
        );
    }

    #[test]
    fn steps_become_letters() {
        // classes: none, a, b, space
        let v = [
            [0., 1., 0., 0.],
            [0., 1., 0., 0.],
            [1., 0., 0., 0.],
            [0., 0.8, 0., 0.],
            [0., 0., 0., 1.],
            [0., 0., 1., 0.],
        ]
        .concat();
        let (t, sure) = decode_steps(&v, 4, &['a', 'b']);
        assert_eq!(t, "aa b");
        assert!((sure - 0.95).abs() < 1e-5);
        assert_eq!(LETTERS.chars().count(), 18708);
    }

    /// Real models: `HEY_OCR_DIR` = the folder, `HEY_OCR_IMG` = images separated by `;`.
    #[test]
    #[ignore]
    fn real_images() {
        for f in std::env::var("HEY_OCR_IMG").unwrap().split(';') {
            let t = std::time::Instant::now();
            let maths = hey::engine::downloads::formulas_ready();
            let r = read(
                &hey_core::paths::ocr_dir(),
                maths.as_deref(),
                &std::fs::read(f).unwrap(),
            );
            println!(
                "## {f} {:.2}s\n{}",
                t.elapsed().as_secs_f32(),
                r.unwrap_or_else(|e| e)
            );
        }
    }
}
