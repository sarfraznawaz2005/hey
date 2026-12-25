//! Scanned PDFs (PLAN 65): Windows draws each page, ocr.rs reads it like a picture. No extra download.
use crate::ocr;
use image::RgbImage;
use std::path::Path;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};

/// Pages read from one file: a page takes 3-20 s without a graphics card.
/// shortcut: always the first pages; a page choice when users need more of a long scan.
const MAX_PAGES: u32 = 40;
/// Longest side of a drawn page, about 190 dots per inch on A4: small powers stay readable.
const SIDE: f32 = 2200.0;

pub struct Pages {
    pub text: String,
    pub read: u32,
    pub total: u32,
}

/// No text of its own, or very little (scan apps write their name on each page) with a picture for each page.
/// Slides with few words and no pictures are not a scan.
pub fn is_scan(text: &str, pages: u32, file: &[u8]) -> bool {
    let letters = text.chars().filter(|c| c.is_alphanumeric()).count();
    letters == 0 || (letters < 50 * pages as usize && pictures(file) >= pages as usize)
}

/// The head of a picture in a PDF is never packed, so the bytes show it.
fn pictures(file: &[u8]) -> usize {
    let key = b"/Subtype";
    file.windows(key.len())
        .enumerate()
        .filter(|(i, w)| {
            w == key
                && file[i + key.len()..]
                    .trim_ascii_start()
                    .starts_with(b"/Image")
        })
        .count()
}

pub fn open(bytes: &[u8]) -> windows::core::Result<PdfDocument> {
    let stream = InMemoryRandomAccessStream::new()?;
    let w = DataWriter::CreateDataWriter(&stream)?;
    w.WriteBytes(bytes)?;
    w.StoreAsync()?.join()?;
    w.DetachStream()?;
    stream.Seek(0)?;
    PdfDocument::LoadFromStreamAsync(&stream)?.join()
}

fn draw(doc: &PdfDocument, i: u32) -> Result<RgbImage, String> {
    let png = || -> windows::core::Result<Vec<u8>> {
        let page = doc.GetPage(i)?;
        let size = page.Size()?;
        let options = PdfPageRenderOptions::new()?;
        let k = SIDE / size.Width.max(size.Height).max(1.0);
        options.SetDestinationWidth((size.Width * k).round().max(1.0) as u32)?;
        options.SetDestinationHeight((size.Height * k).round().max(1.0) as u32)?;
        let out = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&out, &options)?
            .join()?;
        let r = DataReader::CreateDataReader(&out.GetInputStreamAt(0)?)?;
        let n = r.LoadAsync(out.Size()? as u32)?.join()?;
        let mut b = vec![0; n as usize];
        r.ReadBytes(&mut b)?;
        Ok(b)
    };
    let png = png().map_err(|e| format!("Cannot draw page {}: {}", i + 1, e.message()))?;
    ocr::decode(&png)
}

/// The text of the pages. `next` gets (page, pages to read) before each page; false stops, and the pages so far count.
pub fn read(
    doc: &PdfDocument,
    dir: &Path,
    formulas: Option<&Path>,
    mut next: impl FnMut(u32, u32) -> bool,
) -> Result<Pages, String> {
    let total = doc.PageCount().map_err(|e| e.message())?;
    let most = total.min(MAX_PAGES);
    let mut reader = ocr::Reader::open(dir, formulas)?;
    let (mut text, mut read) = (String::new(), 0);
    for i in 0..most {
        if !next(i + 1, most) {
            break;
        }
        match reader.read(&draw(doc, i)?) {
            Ok(t) if total > 1 => text += &format!("Page {}:\n{t}\n\n", i + 1),
            Ok(t) => text = t,
            Err(e) if e == ocr::NO_TEXT => {} // an empty page or only a picture
            Err(e) => return Err(e),
        }
        read = i + 1;
    }
    if read == 0 {
        return Err("Stopped.".into());
    }
    if text.is_empty() {
        return Err("No text found on the pages.".into());
    }
    Ok(Pages { text, read, total })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scan_has_almost_no_text() {
        let photos = b"<</Subtype /Image/W 1>> <</Type/XObject/Subtype/Image>>";
        assert!(is_scan("", 1, b""));
        assert!(is_scan(
            "Scanned with CamScanner\nScanned with CamScanner",
            2,
            photos
        ));
        assert!(!is_scan(&"word ".repeat(300), 2, photos));
        assert!(!is_scan("Introduction\nThe end", 2, b"<</Subtype/Type1>>")); // slides
    }

    /// A PDF of one empty page, as Windows opens it.
    #[test]
    fn windows_draws_a_page() {
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut at = vec![];
        for o in [
            "<</Type/Catalog/Pages 2 0 R>>",
            "<</Type/Pages/Kids[3 0 R]/Count 1>>",
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>",
        ] {
            at.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n{o}\nendobj\n", at.len()).bytes());
        }
        let xref = pdf.len();
        pdf.extend(b"xref\n0 4\n0000000000 65535 f \n");
        for a in at {
            pdf.extend(format!("{a:010} 00000 n \n").bytes());
        }
        pdf.extend(format!("trailer\n<</Size 4/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF").bytes());
        let doc = open(&pdf).unwrap();
        assert_eq!(doc.PageCount().unwrap(), 1);
        assert_eq!(draw(&doc, 0).unwrap().height(), 2200);
        assert!(open(b"not a pdf").is_err());
    }

    /// Real files: HEY_PDF="a.pdf;b.pdf" HEY_OCR_DIR=... cargo test -- --ignored real_pdfs
    #[test]
    #[ignore]
    fn real_pdfs() {
        for f in std::env::var("HEY_PDF").unwrap().split(';') {
            let (doc, t0) = (
                open(&std::fs::read(f).unwrap()).unwrap(),
                std::time::Instant::now(),
            );
            let maths = hey::engine::downloads::formulas_ready();
            let r = read(
                &doc,
                &hey_core::paths::ocr_dir(),
                maths.as_deref(),
                |i, n| {
                    eprintln!("page {i} of {n} at {:.1} s", t0.elapsed().as_secs_f32());
                    true
                },
            );
            println!("## {f} {:.1}s", t0.elapsed().as_secs_f32());
            println!(
                "{}",
                r.map_or_else(|e| e, |p| format!("{} of {}\n{}", p.read, p.total, p.text))
            );
        }
    }
}
