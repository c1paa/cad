//! Text outlines from system fonts, as sketch curves.
use tenon_kernel::Curve;

struct Out {
    curves: Vec<Curve>,
    start: [f64; 2],
    cur: [f64; 2],
    k: f64,
    at: [f64; 2],
    x: f64,
    rot: (f64, f64),
}

impl Out {
    fn p(&self, x: f32, y: f32) -> [f64; 2] {
        let (x, y) = (self.x + x as f64 * self.k, y as f64 * self.k);
        [
            self.at[0] + x * self.rot.1 - y * self.rot.0,
            self.at[1] + x * self.rot.0 + y * self.rot.1,
        ]
    }
    fn line(&mut self, b: [f64; 2]) {
        if (self.cur[0] - b[0]).hypot(self.cur[1] - b[1]) > 1e-6 {
            self.curves.push(Curve::Line { a: self.cur, b });
        }
        self.cur = b;
    }
    fn bez(&mut self, poles: Vec<[f64; 2]>) {
        let d = poles.len() - 1;
        self.cur = poles[d];
        let knots = std::iter::repeat_n(0.0, d + 1)
            .chain(std::iter::repeat_n(1.0, d + 1))
            .collect();
        self.curves.push(Curve::Bspline {
            degree: d,
            poles,
            weights: vec![],
            knots,
        });
    }
}

impl ttf_parser::OutlineBuilder for Out {
    fn move_to(&mut self, x: f32, y: f32) {
        self.cur = self.p(x, y);
        self.start = self.cur;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let b = self.p(x, y);
        self.line(b);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let v = vec![self.cur, self.p(x1, y1), self.p(x, y)];
        self.bez(v);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let v = vec![self.cur, self.p(x1, y1), self.p(x2, y2), self.p(x, y)];
        self.bez(v);
    }
    fn close(&mut self) {
        let s = self.start;
        self.line(s);
    }
}

fn find(font: &str) -> Option<Vec<u8>> {
    let dirs = [
        "/System/Library/Fonts/Supplemental",
        "/System/Library/Fonts",
        "/Library/Fonts",
        "/usr/share/fonts/truetype/dejavu",
        "/usr/share/fonts/truetype/liberation",
        "C:\\Windows\\Fonts",
    ];
    let mut names: Vec<String> = vec![];
    if !font.is_empty() {
        names.push(font.into());
    }
    names.extend(
        [
            "Arial",
            "Helvetica",
            "DejaVuSans",
            "LiberationSans-Regular",
            "arial",
        ]
        .map(String::from),
    );
    let home = std::env::var("HOME").unwrap_or_default() + "/Library/Fonts";
    for n in names {
        for d in dirs.iter().copied().chain([home.as_str()]) {
            for e in ["ttf", "otf", "ttc"] {
                if let Ok(b) = std::fs::read(format!("{d}/{n}.{e}")) {
                    return Some(b);
                }
            }
        }
    }
    None
}

/// `size` is the height of capital letters.
pub fn outline(
    text: &str,
    font: &str,
    size: f64,
    at: [f64; 2],
    angle: f64,
    align: &str,
) -> Result<Vec<Curve>, String> {
    if text.trim().is_empty() {
        return Err("the text is empty".into());
    }
    if size <= 0.0 {
        return Err("the text size must be positive".into());
    }
    let data = find(font).ok_or("no usable font was found")?;
    let face = ttf_parser::Face::parse(&data, 0).map_err(|e| format!("font: {e}"))?;
    let cap = face
        .capital_height()
        .filter(|c| *c > 0)
        .map_or(face.units_per_em() as f64 * 0.7, |c| c as f64);
    let k = size / cap;
    let gid = |c: char| face.glyph_index(c).unwrap_or(ttf_parser::GlyphId(0));
    let width: f64 = text
        .chars()
        .map(|c| face.glyph_hor_advance(gid(c)).unwrap_or(0) as f64 * k)
        .sum();
    let x0 = match align {
        "center" => -width / 2.0,
        "right" => -width,
        _ => 0.0,
    };
    let mut o = Out {
        curves: vec![],
        start: [0.; 2],
        cur: [0.; 2],
        k,
        at,
        x: x0,
        rot: angle.to_radians().sin_cos(),
    };
    for c in text.chars() {
        face.outline_glyph(gid(c), &mut o);
        o.x += face.glyph_hor_advance(gid(c)).unwrap_or(0) as f64 * k;
    }
    Ok(o.curves)
}
