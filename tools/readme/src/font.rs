//! Shape EB Garamond 12 and draw its glyphs as paths in the README SVGs.

use std::path::{Path, PathBuf};

use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder, Tag};
use rustybuzz::{Feature, UnicodeBuffer};

pub const REGULAR: usize = 0;
pub const ITALIC: usize = 1;
const BOLD: usize = 2;

pub struct FontFiles([(PathBuf, Vec<u8>); 3]);

impl FontFiles {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let read = |style: &str| {
            let path = dir.join(format!("EBGaramond12-{style}.otf"));
            std::fs::read(&path)
                .map_err(|e| format!("{}: {e}", path.display()))
                .map(|data| (path, data))
        };
        Ok(Self([read("Regular")?, read("Italic")?, read("Bold")?]))
    }
}

pub struct Face<'a> {
    rb: rustybuzz::Face<'a>,
    upem: f32,
}

impl Face<'_> {
    /// The glyph's outline in ems, y up.
    pub fn outline(&self, id: u16) -> Vec<Seg> {
        let mut b = Outline {
            segs: Vec::new(),
            k: 1.0 / self.upem,
            at: (0.0, 0.0),
        };
        self.rb.outline_glyph(GlyphId(id), &mut b);
        b.segs
    }
}

/// A path segment.
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

struct Outline {
    segs: Vec<Seg>,
    k: f32,
    at: (f32, f32),
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = (x * self.k, y * self.k);
        self.segs.push(Seg::Move(self.at.0, self.at.1));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.at = (x * self.k, y * self.k);
        self.segs.push(Seg::Line(self.at.0, self.at.1));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.at;
        let (qx, qy) = (x1 * self.k, y1 * self.k);
        let (x, y) = (x * self.k, y * self.k);
        let c1 = (x0 + 2.0 / 3.0 * (qx - x0), y0 + 2.0 / 3.0 * (qy - y0));
        let c2 = (x + 2.0 / 3.0 * (qx - x), y + 2.0 / 3.0 * (qy - y));
        self.segs.push(Seg::Cubic(c1.0, c1.1, c2.0, c2.1, x, y));
        self.at = (x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let k = self.k;
        self.at = (x * k, y * k);
        self.segs.push(Seg::Cubic(x1 * k, y1 * k, x2 * k, y2 * k, x * k, y * k));
    }
    fn close(&mut self) {
        self.segs.push(Seg::Close);
    }
}

/// Glyph positions and advances are in ems.
pub struct Glyph {
    pub id: u16,
    pub advance: f32,
    pub dx: f32,
    pub dy: f32,
}

pub struct Shaped {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
}

// Match neuma's lyric metrics with ligatures off and kerning on.
fn features(small_caps: bool) -> Vec<Feature> {
    let mut f: Vec<Feature> = ["liga", "clig", "dlig", "hlig"]
        .iter()
        .map(|t| Feature::new(Tag::from_bytes_lossy(t.as_bytes()), 0, ..))
        .collect();
    f.push(Feature::new(Tag::from_bytes(b"kern"), 1, ..));
    if small_caps {
        f.push(Feature::new(Tag::from_bytes(b"smcp"), 1, ..));
    }
    f
}

pub struct Fonts<'a>([Face<'a>; 3]);

impl<'a> Fonts<'a> {
    pub fn new(files: &'a FontFiles) -> Result<Self, String> {
        let [regular, italic, bold] = files.0.each_ref().map(|(path, data)| -> Result<_, String> {
            let rb = rustybuzz::Face::from_slice(data, 0).ok_or_else(|| format!("{}: not a TrueType or OpenType font", path.display()))?;
            let upem = rb.units_per_em() as f32;
            Ok(Face { rb, upem })
        });
        Ok(Self([regular?, italic?, bold?]))
    }

    /// EB Garamond 12 has no bold italic face, so italic takes precedence.
    pub fn resolve(&self, italic: bool, bold: bool) -> usize {
        if italic {
            ITALIC
        } else if bold {
            BOLD
        } else {
            REGULAR
        }
    }

    pub fn face(&self, index: usize) -> &Face<'a> {
        &self.0[index]
    }

    pub fn shape(&self, text: &str, face: usize, small_caps: bool) -> Shaped {
        let f = self.face(face);
        let mut buf = UnicodeBuffer::new();
        buf.push_str(text);
        let out = rustybuzz::shape(&f.rb, &features(small_caps), buf);
        let mut glyphs = Vec::with_capacity(out.len());
        let mut width = 0.0;
        for (info, p) in out.glyph_infos().iter().zip(out.glyph_positions()) {
            let advance = p.x_advance as f32 / f.upem;
            width += advance;
            glyphs.push(Glyph {
                id: info.glyph_id as u16,
                advance,
                dx: p.x_offset as f32 / f.upem,
                dy: p.y_offset as f32 / f.upem,
            });
        }
        Shaped { glyphs, width }
    }

    pub fn width(&self, text: &str, face: usize) -> f32 {
        self.shape(text, face, false).width
    }
}
