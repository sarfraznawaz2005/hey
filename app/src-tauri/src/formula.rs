//! Maths formulas in images for models that cannot see (PLAN 64): Pix2Text 1.5 with ONNX Runtime, on the CPU.
//! One model finds the formulas, the other writes each one as LaTeX. An extra download; without it ocr.rs works alone.
use crate::ocr::{open, planes, run};
use image::{RgbImage, imageops};
use ort::{environment::Environment, session::Session, value::Tensor};
use std::path::Path;

/// The words of the reader, one per line, in the order of its output (from the model's tokenizer.json).
const WORDS: &str = include_str!("formula-words.txt");
/// Longest side for the finder, as in its training.
const FIND_SIDE: f32 = 768.0;
/// How sure the finder must be. A formula inside a line of text needs more: single letters look like formulas too.
const ALONE: f32 = 0.3;
const INLINE: f32 = 0.5;
/// The reader's mean certainty. Below this it is not a formula (a photo, a drawing).
const SURE: f32 = 0.8;
/// shortcut: each word reads all words before it again (this model file has no cache), so very long formulas are cut here.
const MAX_WORDS: usize = 400;
const MAX_FORMULAS: usize = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Left, top, right, bottom in the image.
    pub r: [f32; 4],
    pub sure: f32,
    /// On a line of its own, not inside text.
    pub alone: bool,
}

pub fn finder(env: &Environment, dir: &Path) -> ort::Result<Session> {
    open(env, &dir.join("pix2text-mfd-1.5.onnx"))
}

pub fn find(s: &mut Session, img: &RgbImage) -> ort::Result<Vec<Found>> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let k = FIND_SIDE / w.max(h);
    let (nw, nh) = (
        ((w * k).round() as u32).max(1),
        ((h * k).round() as u32).max(1),
    );
    let small = imageops::resize(img, nw, nh, imageops::FilterType::Triangle);
    // The model needs sides that are a multiple of 32; the rest is gray, as in its training.
    let mut page = RgbImage::from_pixel(
        nw.next_multiple_of(32),
        nh.next_multiple_of(32),
        image::Rgb([114; 3]),
    );
    imageops::replace(&mut page, &small, 0, 0);
    let data = planes(&page, [0.0; 3], [1.0; 3], true);
    let (shape, v) = run(s, page.width(), page.height(), data)?;
    Ok(pick(&v, *shape.last().unwrap_or(&0) as usize, k))
}

/// The finder's table (rows: center x, center y, width, height, inline, alone) as boxes, the best one of each place.
fn pick(v: &[f32], n: usize, k: f32) -> Vec<Found> {
    let mut all: Vec<Found> = (0..n)
        .filter_map(|i| {
            let [x, y, w, h, inline, alone] = [0, 1, 2, 3, 4, 5].map(|r| v[r * n + i]);
            let f = Found {
                r: [x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0].map(|p| p / k),
                sure: inline.max(alone),
                alone: alone > inline,
            };
            // A single letter or digit stays with the text reader.
            let ok = if f.alone {
                f.sure > ALONE
            } else {
                f.sure > INLINE && w > 1.5 * h
            };
            ok.then_some(f)
        })
        .collect();
    all.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    let mut out: Vec<Found> = Vec::new();
    for f in all {
        if out.len() < MAX_FORMULAS && out.iter().all(|o| shared(&o.r, &f.r) < 0.5) {
            out.push(f);
        }
    }
    out
}

/// The part of the smaller box that lies in the other one.
fn shared(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let area = |r: &[f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
    w * h / area(a).min(area(b)).max(1.0)
}

/// The formulas as text for the model, `$$...$$` or `$...$`. None = not a formula after all.
pub fn read(
    env: &Environment,
    dir: &Path,
    img: &RgbImage,
    found: &[Found],
) -> ort::Result<Vec<Option<String>>> {
    let mut look = open(env, &dir.join("encoder_model.onnx"))?;
    let mut write = open(env, &dir.join("decoder_model.onnx"))?;
    let words: Vec<&str> = WORDS.lines().collect();
    found
        .iter()
        .map(|f| {
            let [x0, y0, x1, y1] = f.r;
            let (x, y) = ((x0 - 4.0).max(0.0) as u32, (y0 - 4.0).max(0.0) as u32);
            let w = ((x1 + 4.0) as u32).min(img.width()).saturating_sub(x);
            let h = ((y1 + 4.0) as u32).min(img.height()).saturating_sub(y);
            if w < 4 || h < 4 {
                return Ok(None);
            }
            let cut = contrast(&imageops::crop_imm(img, x, y, w, h).to_image());
            // The light blur: sharp screen text gave `2^{x}^{+1}` for `2^{x+1}`.
            let cut = imageops::blur(&cut, 1.0);
            let cut = imageops::resize(&cut, 384, 384, imageops::FilterType::CatmullRom);
            let (shape, seen) = run(&mut look, 384, 384, planes(&cut, [0.5; 3], [0.5; 3], true))?;
            let seen = Tensor::from_array((shape, seen))?;
            let (mut ids, mut sum) = (vec![1i64], 0.0);
            while ids.len() <= MAX_WORDS {
                let out = write.run(ort::inputs![
                    "input_ids" => Tensor::from_array(([1, ids.len()], ids.clone()))?,
                    "encoder_hidden_states" => &seen,
                ])?;
                let (_, v) = out[0].try_extract_tensor::<f32>()?;
                let last = &v[v.len() - words.len()..];
                let best = (0..last.len()).fold(0, |m, i| if last[i] > last[m] { i } else { m });
                sum += 1.0 / last.iter().map(|x| (x - last[best]).exp()).sum::<f32>();
                if best == 2 {
                    break;
                }
                ids.push(best as i64);
                // The same word again and again never ends.
                if ids.len() > 24 && ids[ids.len() - 24..].iter().all(|i| *i == best as i64) {
                    return Ok(None);
                }
            }
            // No end: not a formula (a drawing gave "3000..."). The end mark counts as a word too.
            if ids.len() > MAX_WORDS {
                return Ok(None);
            }
            let sure = sum / ids.len() as f32;
            let text = tidy(&letters(&words, &ids[1..]));
            Ok((sure > SURE && !text.is_empty()).then(|| {
                match (f.alone, text.contains(['\\', '^', '_'])) {
                    (true, _) => format!("$${text}$$"),
                    (false, true) => format!("${text}$"),
                    (false, false) => text,
                }
            }))
        })
        .collect()
}

/// Gray, from full black to full white: red letters gave `2^{x}+1` for `2^{x+1}`.
fn contrast(img: &RgbImage) -> RgbImage {
    let gray = imageops::grayscale(img);
    let mut all: Vec<u8> = gray.pixels().map(|p| p[0]).collect();
    all.sort_unstable();
    let (lo, hi) = (all[all.len() / 100], all[all.len() * 99 / 100]);
    let k = 255.0 / hi.saturating_sub(lo).max(1) as f32;
    RgbImage::from_fn(img.width(), img.height(), |x, y| {
        let v = gray.get_pixel(x, y)[0].saturating_sub(lo) as f32 * k;
        image::Rgb([v as u8; 3])
    })
}

/// Word numbers to text. The words are bytes written as visible letters (the GPT-2 way): 0-32 and others start at U+0100.
fn letters(words: &[&str], ids: &[i64]) -> String {
    let plain = |b: u32| matches!(b, 33..=126 | 161..=172 | 174..=255);
    let hidden: Vec<u8> = (0..256).filter(|b| !plain(*b)).map(|b| b as u8).collect();
    let bytes: Vec<u8> = ids
        .iter()
        .filter(|&&i| i > 4)
        .flat_map(|&i| words.get(i as usize).copied().unwrap_or("").chars())
        .filter_map(|c| match c as u32 {
            c if c < 256 => Some(c as u8),
            c => hidden.get(c as usize - 256).copied(),
        })
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `2 ^ { x \, + 1 }` -> `2^{x+1}`: fewer tokens, the same maths. Only `\word x` keeps its space.
fn tidy(t: &str) -> String {
    let mut out = String::new();
    let mut c = t.trim().chars().peekable();
    let mut word = false; // the last thing was a \word
    while let Some(ch) = c.next() {
        if ch.is_whitespace() {
            continue;
        }
        if ch != '\\' {
            if word && ch.is_ascii_alphabetic() {
                out.push(' ');
            }
            word = false;
            out.push(ch);
            continue;
        }
        let mut name = String::new();
        while let Some(l) = c.next_if(|l| l.is_ascii_alphabetic()) {
            name.push(l);
        }
        if name.is_empty() {
            // After only distance, `word` stays: \sin \, x is \sin x.
            match c.next() {
                Some(',' | '!' | ';' | ':' | ' ') | None => continue, // only distance
                Some(l) => name.push(l),
            }
            word = false;
        } else if name == "mathop" || name == "mathbin" {
            word = false;
            continue;
        } else {
            word = true;
        }
        out.push('\\');
        out.push_str(&name);
    }
    // Plain letters need no font: \mathbf{x}=\mathbf{L}/4 is x=L/4. In real formulas bold can mean a vector.
    let plain = out
        .replace("\\mathrm{", "{")
        .replace("\\mathbf{", "{")
        .replace(['{', '}'], "");
    if !plain.contains(['\\', '^', '_']) {
        return plain;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_become_short_latex() {
        let words: Vec<&str> = WORDS.lines().collect();
        assert_eq!(words.len(), 1868);
        let id = |w: &str| words.iter().position(|x| *x == w).unwrap() as i64;
        assert_eq!(
            letters(&words, &[1, id("2"), id("Ġ3"), id("Ġe"), 2]),
            "2 3 e"
        );
        assert_eq!(
            tidy(r" 4 ^ { x } - 3 \cdot 2 ^ { x \, + \, 1 } + 8 \, = 0"),
            r"4^{x}-3\cdot2^{x+1}+8=0"
        );
        assert_eq!(
            tidy(r"\frac { a } { b } \theta x \quad y \{ \\ ,"),
            r"\frac{a}{b}\theta x\quad y\{\\,"
        );
        assert_eq!(tidy(r"\mathrm { x = L / 4 } ."), "x=L/4.");
        assert_eq!(tidy(r"\mathbf { x } = \mathbf { L } / 4"), "x=L/4");
        assert_eq!(tidy(r"x \sin \, x \, d x"), r"x\sin xdx");
        assert_eq!(tidy(r"\mathrm { d } \theta"), r"\mathrm{d}\theta");
    }

    #[test]
    fn keeps_the_best_box_and_no_single_letters() {
        // Columns: a formula twice, a letter in a text line, a formula in a line, noise.
        let t = [
            [100., 102., 300., 300., 9.],
            [50., 51., 20., 90., 9.],
            [180., 180., 12., 60., 9.],
            [30., 30., 14., 20., 9.],
            [0.1, 0.1, 0.9, 0.8, 0.1],
            [0.9, 0.6, 0.1, 0.1, 0.2],
        ]
        .concat();
        let f = pick(&t, 5, 0.5);
        assert_eq!(f.len(), 2);
        assert!(f[0].alone && f[0].r == [20.0, 70.0, 380.0, 130.0], "{f:?}");
        assert!(!f[1].alone);
    }
}
