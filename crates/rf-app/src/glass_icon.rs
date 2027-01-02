//! HyperGlass icons: a folder of glass and a zip case of glass. On the desktop the glass bends and frosts the piece of the wallpaper
//! it stands on; in the file lists there is no picture behind it to bend, so it is see-through and the row shows.
//!
//! The picture is made once per icon on a worker and kept until the icon moves, its size changes or the wallpaper does, so a desktop
//! at rest costs nothing. It is drawn by the processor: a surface of the glass engine (`rf_glass`) per icon would be far too many, and
//! this way it also works on a PC without a graphics card for the glass. The bend at the rim is the engine's own (`glass.hlsl`,
//! `HeightProfile` and `RimShift`: a quartic edge and Snell's law at 1.5), so the folders and the Dock look like one material.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, OnceLock};

use rf_core::desktop::geom::Rgb;
use rf_win::thumbs::Bgra;

/// What is behind the icon.
#[derive(Clone, Copy)]
pub enum Behind<'a> {
    /// The wallpaper as it is shown (BGRA, top row first), and where on it the icon's box begins.
    Picture { data: &'a [u8], width: u32, height: u32, at: (i32, i32) },
    Colour(Rgb),
    /// A live wallpaper: another program draws it and its pixels are not ours. The glass lets it through instead of bending it.
    Unseen,
    /// A file list of the light or the dark theme. Its row, the selection and the window's material are drawn by others and are not
    /// ours to read: the glass is see-through, so that they show.
    List { light: bool },
}

/// How much of a see-through pane covers what is behind it: over a live wallpaper, and in a file list, where less would leave the
/// icon faint on its row.
const THIN_LIVE: f32 = 0.34;
const THIN_LIST: f32 = 0.5;
/// The same for a list's small flat icon.
const FLAT_LIST: f32 = 0.75;

/// The largest side a list's picture is drawn at, physical pixels; a larger box shows it scaled up. The work and the memory grow with
/// the square of the side.
pub const MAX_SIDE: u32 = 512;

/// The side to draw at for a box of `px` physical pixels on a screen of `scale`, and the scale that goes with it: a capped picture
/// is enlarged later, so its rim and lines are made for the smaller side.
pub fn drawn_side(px: u32, scale: f32) -> (u32, f32) {
    let side = px.clamp(1, MAX_SIDE);
    (side, scale * side as f32 / px.max(1) as f32)
}

/// The glass an item of a file list is drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glass {
    Folder,
    Zip,
}

/// Who draws an item of a file list while the glass icons are on (`None`: the icon it had without them). The user's own choices come
/// first: a theme's picture and an icon pack, and for a folder `own`, an icon of its own (`desktop.ini`, or a known folder's stock
/// picture, by which it is recognised).
pub fn glass_for(is_dir: bool, ext: &str, theme: bool, pack: bool, own: bool) -> Option<Glass> {
    if theme || pack {
        return None;
    }
    if is_dir { (!own).then_some(Glass::Folder) } else { ext.eq_ignore_ascii_case("zip").then_some(Glass::Zip) }
}

/// The index of refraction of the glass (`glass.hlsl`, `IOR`).
const IOR: f32 = 1.5;
/// Under this size (logical pixels) a bent rim is smaller than a pixel: two flat shapes that still read as a folder.
const PLAIN_BELOW: f32 = 32.0;

type Px = [f32; 3];

/// The outline of one pane, as a distance field over the icon's box and a quarter of it around (what the blur reads).
#[derive(Clone)]
struct Pane {
    /// Distance to the outline, positive inside.
    depth: Vec<f32>,
    /// The way from the nearest point of the outline into the pane.
    inward: Vec<(f32, f32)>,
}

/// Something that lies in the folder and looks out of it.
pub struct Paper {
    pub picture: Bgra,
    /// The file's own picture, which fills the sheet. Else its type's icon, on a white page.
    pub photo: bool,
}

/// The folder's panes for one icon size. The same for every folder of that size.
pub struct Shape {
    side: usize,
    pad: usize,
    /// Physical pixels per logical one.
    scale: f32,
    back: Pane,
    /// The front of an empty folder, which is shut, and of one with papers in it.
    shut: Pane,
    open: Pane,
    /// The same two with the lip down, made when a folder of this size opens for the first time.
    shut_down: OnceLock<Pane>,
    open_down: OnceLock<Pane>,
}

/// The corners of the back (with its tab on the left) and of the front (its lip rising to the right), in hundredths of the box:
/// x, y and how far the rounding reaches.
const BACK: [(f32, f32, f32); 6] = [(5., 9., 9.), (35., 9., 6.), (47., 19., 6.), (95., 20., 11.), (95., 87., 11.), (5., 87., 11.)];
const SHUT: [(f32, f32, f32); 6] = [(3., 31., 11.), (44., 31., 10.), (63., 25., 11.), (97., 25., 11.), (94., 88., 12.), (6., 88., 12.)];
const OPEN: [(f32, f32, f32); 6] = [(3., 44., 11.), (44., 44., 10.), (63., 38., 11.), (97., 38., 11.), (94., 88., 12.), (6., 88., 12.)];
/// The body of a zip case: a rounded square.
const ZIP: [(f32, f32, f32); 4] = [(11., 12., 13.), (89., 12., 13.), (89., 89., 13.), (11., 89., 13.)];
/// The sheets from the front one to the last: how far up and to the side, and how much they lean (degrees).
const SHEETS: [(f32, f32, f32); 3] = [(0., 0., 2.5), (-1.5, -3.5, -0.5), (-3., -7., -3.5)];
/// Half the width and the height of a sheet, and where its middle is.
const SHEET: (f32, f32, f32, f32) = (40., 34., 50., 50.);

// An icon under the pointer opens (the design's "one hover"): the lip of a folder goes down and its papers fan out of it, the zipper of
// a zip case runs down. The back keeps still.
/// How far the lip goes down, and how much wider it gets on each side.
const LIP_DOWN: f32 = 8.;
const LIP_WIDER: f32 = 2.;
/// Where the sheets go, from the front one to the last: how far to the side and up from their place at rest, and their lean (degrees).
const FAN: [(f32, f32, f32); 3] = [(4., 11., 11.), (0., 15., 1.), (-3., 22., -13.)];
/// How far down the zipper runs, and half the width of the opening at the top.
const ZIP_RUN: f32 = 40.;
const ZIP_GAP: f32 = 15.;
/// The smallest icon that opens, logical pixels: on a smaller one the movement would be a flicker.
const OPENS_FROM: f32 = 47.5;

/// The shape for a side and a scale, shared by the workers of the file lists: its distance fields cost far more than one picture.
/// Only as many are kept as one of the largest size weighs.
pub fn shape(side: u32, scale: f32) -> Arc<Shape> {
    type Kept = Vec<((u32, u32), Arc<Shape>)>;
    static SHAPES: Mutex<Kept> = Mutex::new(Vec::new());
    let key = (side, (scale * 100.0).round() as u32);
    let mut kept = SHAPES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, shape)) = kept.iter().find(|(k, _)| *k == key) {
        return shape.clone();
    }
    let shape = Arc::new(Shape::new(side, scale));
    kept.push((key, shape.clone()));
    while kept.len() > 1 && kept.iter().map(|((s, _), _)| (*s as u64).pow(2)).sum::<u64>() > (MAX_SIDE as u64).pow(2) {
        kept.remove(0);
    }
    shape
}

impl Shape {
    pub fn new(side: u32, scale: f32) -> Shape {
        let side = side.max(1) as usize;
        let pad = side / 4 + 1;
        let pane = |corners| Pane::new(corners, side, pad);
        Shape { side, pad, scale: scale.max(0.5), back: pane(&BACK), shut: pane(&SHUT), open: pane(&OPEN), shut_down: OnceLock::new(), open_down: OnceLock::new() }
    }

    /// The front pane with its lip `t` of the way down.
    fn front(&self, papers: bool, t: f32) -> Cow<'_, Pane> {
        let (rest, down, corners) = if papers { (&self.open, &self.open_down, &OPEN) } else { (&self.shut, &self.shut_down, &SHUT) };
        if t <= 0.0 {
            return Cow::Borrowed(rest);
        }
        let down = down.get_or_init(|| {
            let lower = corners.map(|(x, y, reach)| if y < 60. { (if x < 10. { x - LIP_WIDER } else if x > 90. { x + LIP_WIDER } else { x }, y + LIP_DOWN, reach) } else { (x, y, reach) });
            Pane::new(&lower, self.side, self.pad)
        });
        // (the two outlines are close: half way between their distances lies the outline half way between them)
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Cow::Owned(Pane {
            depth: rest.depth.iter().zip(&down.depth).map(|(a, b)| mix(*a, *b)).collect(),
            inward: rest.inward.iter().zip(&down.inward).map(|(a, b)| (mix(a.0, b.0), mix(a.1, b.1))).collect(),
        })
    }

    /// How many papers a folder of this size shows: on a small one they would be no more than coloured lines.
    pub fn papers(side: u32, scale: f32) -> usize {
        match side as f32 / scale.max(0.5) {
            s if s < 40.0 => 0,
            s if s < 64.0 => 2,
            _ => 3,
        }
    }

    fn width(&self) -> usize {
        self.side + 2 * self.pad
    }
}

/// The outline as short straight pieces, each corner rounded by a quadratic curve.
fn outline(corners: &[(f32, f32, f32)]) -> Vec<(f32, f32)> {
    let mix = |a: (f32, f32), b: (f32, f32), t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let n = corners.len();
    let mut out = Vec::with_capacity(n * 11);
    for i in 0..n {
        let (x, y, reach) = corners[i];
        let v = (x, y);
        let towards = |j: usize| {
            let b = (corners[j].0, corners[j].1);
            mix(v, b, (reach / (b.0 - x).hypot(b.1 - y)).min(0.49))
        };
        let (a, b) = (towards((i + n - 1) % n), towards((i + 1) % n));
        for step in 0..=10 {
            let t = step as f32 / 10.0;
            out.push(mix(mix(a, v, t), mix(v, b, t), t));
        }
    }
    out
}

impl Pane {
    fn new(corners: &[(f32, f32, f32)], side: usize, pad: usize) -> Pane {
        let w = side + 2 * pad;
        let line: Vec<(f32, f32)> = outline(corners).into_iter().map(|(x, y)| (x * side as f32 / 100.0 + pad as f32, y * side as f32 / 100.0 + pad as f32)).collect();
        let (mut depth, mut inward) = (Vec::with_capacity(w * w), Vec::with_capacity(w * w));
        for y in 0..w {
            for x in 0..w {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let (mut best, mut way, mut inside) = (f32::MAX, (0.0, 0.0), false);
                for (i, &(ax, ay)) in line.iter().enumerate() {
                    let (bx, by) = line[(i + 1) % line.len()];
                    let (dx, dy) = (bx - ax, by - ay);
                    let len = dx * dx + dy * dy;
                    let t = if len > 0.0 { (((px - ax) * dx + (py - ay) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
                    let (ox, oy) = (px - ax - dx * t, py - ay - dy * t);
                    let d = ox * ox + oy * oy;
                    if d < best {
                        (best, way) = (d, (ox, oy));
                    }
                    if (ay > py) != (by > py) && px < ax + (py - ay) * dx / dy {
                        inside = !inside;
                    }
                }
                let d = best.sqrt();
                let s = if inside { 1.0 } else { -1.0 };
                depth.push(d * s);
                inward.push(if d > 1e-4 { (way.0 * s / d, way.1 * s / d) } else { (0.0, 0.0) });
            }
        }
        Pane { depth, inward }
    }
}

/// How far the rim of `bezel` pixels shifts what is seen through it, at `t` of the way in (0 = the outline).
fn rim_shift(t: f32, bezel: f32) -> f32 {
    if t >= 1.0 {
        return 0.0;
    }
    let t = t.max(0.001);
    let height = |t: f32| (1.0 - (1.0 - t).powi(4)).max(0.0).powf(0.25);
    let slope = ((height((t + 0.001).min(1.0)) - height(t)) * 900.0).atan();
    bezel * 0.9 * (slope - (slope.sin() / IOR).asin()).tan()
}

/// Three box blurs, which come close to a Gaussian of this width and cost the same for every width. The edge repeats.
fn blurred(src: &[Px], w: usize, sigma: f32) -> Vec<Px> {
    let mut a = src.to_vec();
    if sigma < 0.6 {
        return a;
    }
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round().max(1.0) as isize;
    let mut b = vec![[0.0; 3]; a.len()];
    let last = w as isize - 1;
    for _ in 0..3 {
        // (each pass writes its rows as columns, so two of them blur both ways and give the picture back upright)
        for _ in 0..2 {
            for y in 0..w {
                let row = &a[y * w..(y + 1) * w];
                let at = |x: isize| row[x.clamp(0, last) as usize];
                let mut sum = [0.0f32; 3];
                for x in -r..=r {
                    let p = at(x);
                    (0..3).for_each(|c| sum[c] += p[c]);
                }
                for x in 0..w {
                    b[x * w + y] = sum.map(|v| v / (2 * r + 1) as f32);
                    let (new, old) = (at(x as isize + r + 1), at(x as isize - r));
                    (0..3).for_each(|c| sum[c] += new[c] - old[c]);
                }
            }
            std::mem::swap(&mut a, &mut b);
        }
    }
    a
}

/// The picture in the making: `scene` is what the next pane looks through (the wallpaper and what is drawn on it so far), `out` the
/// icon alone with its opacity (colour times opacity).
#[derive(Clone)]
struct Canvas {
    scene: Vec<Px>,
    out: Vec<([f32; 3], f32)>,
    /// How much of a paper is there.
    paper: Vec<f32>,
}

impl Canvas {
    fn over(&mut self, i: usize, colour: Px, alpha: f32) {
        let a = alpha.clamp(0.0, 1.0);
        for c in 0..3 {
            self.scene[i][c] += (colour[c] - self.scene[i][c]) * a;
            self.out[i].0[c] = colour[c] * a + self.out[i].0[c] * (1.0 - a);
        }
        self.out[i].1 = a + self.out[i].1 * (1.0 - a);
    }
}

fn luma(p: Px) -> f32 {
    p[0] * 0.0722 + p[1] * 0.7152 + p[2] * 0.2126
}

/// Colours are written as red, green, blue below and kept as blue, green, red.
const fn rgb(r: u8, g: u8, b: u8) -> Px {
    [b as f32, g as f32, r as f32]
}

/// The scene behind an icon of `shape`, ready to be drawn on, and whether the glass takes its deeper tint for a light one.
fn canvas(shape: &Shape, behind: Behind) -> (Canvas, bool) {
    let (w, pad) = (shape.width(), shape.pad);
    let scene: Vec<Px> = match behind {
        Behind::Picture { data, width, height, at } if width > 0 && height > 0 && data.len() >= (width * height * 4) as usize => (0..w * w)
            .map(|i| {
                let x = (at.0 + (i % w) as i32 - pad as i32).clamp(0, width as i32 - 1) as usize;
                let y = (at.1 + (i / w) as i32 - pad as i32).clamp(0, height as i32 - 1) as usize;
                let o = (y * width as usize + x) * 4;
                [data[o] as f32, data[o + 1] as f32, data[o + 2] as f32]
            })
            .collect(),
        Behind::Colour(c) => vec![rgb(c.0, c.1, c.2); w * w],
        // (a list: the glass has a colour of its own, as a see-through pane takes none from a row it cannot read)
        Behind::List { light } => vec![if light { rgb(176, 204, 240) } else { rgb(70, 100, 150) }; w * w],
        _ => vec![rgb(126, 150, 190); w * w],
    };
    // (on a light wallpaper the glass takes a deeper tint and a darker outline, or the folder was hard to tell from it)
    let light = scene.iter().map(|p| luma(*p)).sum::<f32>() / scene.len() as f32 > 165.0;
    (Canvas { scene, out: vec![([0.0; 3], 0.0); w * w], paper: vec![0.0; w * w] }, light)
}

/// How much of a pane covers what is behind it, when it is see-through at all.
fn thin(behind: Behind) -> Option<f32> {
    match behind {
        Behind::Unseen => Some(THIN_LIVE),
        Behind::List { .. } => Some(THIN_LIST),
        Behind::Picture { .. } | Behind::Colour(_) => None,
    }
}

/// One pane: glass, or two flat colours on a small icon.
fn pane(c: &mut Canvas, shape: &Shape, which: &Pane, front: bool, over: Over) {
    if (shape.side as f32 / shape.scale) < PLAIN_BELOW {
        flat(c, shape, which, front, over.light, over.list);
    } else {
        glass(c, shape, which, front, over.light, over.thin);
    }
}

/// What the panes need to know of what is behind them.
#[derive(Clone, Copy)]
struct Over {
    light: bool,
    list: bool,
    thin: Option<f32>,
}

/// The icon's box cut out of the canvas, with `around` more pixels on every side.
fn cut(c: &Canvas, shape: &Shape, around: usize) -> Bgra {
    let (w, from, side) = (shape.width(), shape.pad - around, shape.side + 2 * around);
    let mut data = Vec::with_capacity(side * side * 4);
    for y in from..from + side {
        for x in from..from + side {
            let (p, a) = c.out[y * w + x];
            let whole = if a > 0.0 { p.map(|v| (v / a).round().clamp(0.0, 255.0) as u8) } else { [0; 3] };
            data.extend_from_slice(&[whole[0], whole[1], whole[2], (a * 255.0).round() as u8]);
        }
    }
    Bgra { width: side as u32, height: side as u32, data }
}

/// The folder over `behind`, with `papers` in it: the icon's box alone, transparent around the folder.
pub fn draw(shape: &Shape, behind: Behind, papers: &[Paper]) -> Bgra {
    let (mut c, over) = still(shape, behind, Glass::Folder);
    moving(&mut c, shape, Glass::Folder, over, papers, 0.0);
    cut(&c, shape, 0)
}

/// A zip file over `behind`: a case of glass with a zipper down its middle.
pub fn draw_zip(shape: &Shape, behind: Behind) -> Bgra {
    let (mut c, over) = still(shape, behind, Glass::Zip);
    moving(&mut c, shape, Glass::Zip, over, &[], 0.0);
    cut(&c, shape, 0)
}

/// The part that keeps still while the icon opens: the back of a folder, the body of a zip case.
fn still(shape: &Shape, behind: Behind, kind: Glass) -> (Canvas, Over) {
    let (mut c, light) = canvas(shape, behind);
    let over = Over { light, list: matches!(behind, Behind::List { .. }), thin: thin(behind) };
    let body;
    let (which, front) = match kind {
        Glass::Folder => (&shape.back, false),
        Glass::Zip => {
            body = Pane::new(&ZIP, shape.side, shape.pad);
            (&body, true)
        }
    };
    shadow(&mut c, shape, which, 0.026, 0.038);
    pane(&mut c, shape, which, front, over);
    (c, over)
}

/// The part that moves, `t` of the way open: the papers and the front of a folder, the zipper of a zip case.
fn moving(c: &mut Canvas, shape: &Shape, kind: Glass, over: Over, papers: &[Paper], t: f32) {
    if kind == Glass::Zip {
        zipper(c, shape, t);
        return;
    }
    let papers = &papers[..papers.len().min(Shape::papers(shape.side as u32, shape.scale))];
    // (the lip is a little ahead of the papers)
    let lip = 1.0 - (1.0 - t).powf(1.5);
    for (i, (paper, (aside, up, lean))) in papers.iter().zip(SHEETS).enumerate().rev() {
        // (one sheet alone rises straight, two lean away from each other)
        let (out, rise, turn) = match (papers.len(), i) {
            (1, _) => FAN[1],
            (2, 1) => FAN[2],
            _ => FAN[i],
        };
        sheet(c, shape, paper, (aside + out * t, up - rise * t, lean + (turn - lean) * t), rise * t + LIP_DOWN * lip);
    }
    let front = shape.front(!papers.is_empty(), lip);
    shadow(c, shape, &front, 0.0215, 0.026);
    pane(c, shape, &front, true, over);
}

/// An icon that can be drawn at any point of its opening. What keeps still is drawn once.
pub struct Opening {
    shape: Arc<Shape>,
    kind: Glass,
    papers: Arc<Vec<Paper>>,
    still: Canvas,
    over: Over,
}

impl Opening {
    pub fn new(shape: Arc<Shape>, kind: Glass, behind: Behind, papers: Arc<Vec<Paper>>) -> Opening {
        let (still, over) = still(&shape, behind, kind);
        Opening { shape, kind, papers, still, over }
    }

    /// Whether an icon of this size opens at all.
    pub fn fits(side: u32, scale: f32) -> bool {
        side as f32 / scale.max(0.5) >= OPENS_FROM
    }

    /// The icon `t` of the way open. The papers rise out of the icon's box, so the picture is larger than it: see [`Self::spread`].
    pub fn frame(&self, t: f32) -> Bgra {
        let mut c = self.still.clone();
        moving(&mut c, &self.shape, self.kind, self.over, &self.papers, t.clamp(0.0, 1.0));
        cut(&c, &self.shape, self.shape.pad)
    }

    /// How far a picture of [`Self::frame`] reaches out of the icon's box on every side, in parts of the box's side.
    pub fn spread(frame_side: u32) -> f32 {
        // (the side is the whole number that `pad` was made from: w = side + 2 * (side / 4 + 1))
        let w = frame_side as usize;
        let side = (w.saturating_sub(4) * 2 / 3..=w).find(|s| s + 2 * (s / 4 + 1) == w).unwrap_or(w * 2 / 3).max(1);
        (w - side) as f32 / 2.0 / side as f32
    }
}

/// A rounded rectangle laid over the icon: its middle, its half sizes and its rounding in hundredths of the box.
fn plate(c: &mut Canvas, shape: &Shape, middle: (f32, f32), half: (f32, f32), round: f32, colour: Px, alpha: f32) {
    plate_by(c, shape, middle, half, round, colour, alpha, 0.0, |x, y| (x, y, 1.0));
}

/// The same, bent: `bend` says for a point of the icon which point of the straight plate is seen there and how much of it, `reach` how
/// far that moves the plate at most.
#[allow(clippy::too_many_arguments)]
fn plate_by(c: &mut Canvas, shape: &Shape, (mx, my): (f32, f32), (hw, hh): (f32, f32), round: f32, colour: Px, alpha: f32, reach: f32, bend: impl Fn(f32, f32) -> (f32, f32, f32)) {
    let (w, unit, pad) = (shape.width(), shape.side as f32 / 100.0, shape.pad as f32);
    // (only the pixels around it: a zipper has many small teeth)
    let span = |middle: f32, half: f32| {
        let at = |v: f32| ((v * unit + pad).max(0.0) as usize).min(w);
        at(middle - half - reach - 1.0 / unit)..at(middle + half + reach + 2.0 / unit)
    };
    for y in span(my, hh) {
        for x in span(mx, hw) {
            let (px, py, seen) = bend((x as f32 + 0.5 - pad) / unit, (y as f32 + 0.5 - pad) / unit);
            let (px, py) = (px - mx, py - my);
            let (dx, dy) = (px.abs() - hw + round, py.abs() - hh + round);
            let depth = round - dx.max(0.0).hypot(dy.max(0.0)) - dx.max(dy).min(0.0);
            let cover = (depth * unit + 0.5).clamp(0.0, 1.0) * seen;
            if cover > 0.0 {
                c.over(y * w + x, colour, cover * alpha);
            }
        }
    }
}

/// The zipper: its tape, its teeth and the gold pull. About 60 % as wide as the design's, as the owner asked. A small icon has no
/// room for teeth and keeps a gold stripe. `t` of the way open, the slider has run down and the two sides have parted above it.
fn zipper(c: &mut Canvas, shape: &Shape, t: f32) {
    let logical = shape.side as f32 / shape.scale;
    if logical < PLAIN_BELOW {
        // (never thinner than a pixel and a half)
        let half = (75.0 / shape.side as f32).max(4.0);
        plate(c, shape, (50.0, 50.5), (half, 38.5), 1.0, rgb(240, 156, 24), 1.0);
        return;
    }
    let (unit, run) = (shape.side as f32 / 100.0, ZIP_RUN * t);
    // half the width of the opening at a height
    let gap = |y: f32| ZIP_GAP * t * ((24.0 + run - y) / (12.0 + run)).clamp(0.0, 1.0).powf(0.85);
    if t > 0.0 {
        // the warm lining (the case is never looked into: it shows no contents)
        let (w, pad) = (shape.width(), shape.pad as f32);
        for i in 0..w * w {
            let (x, y) = (((i % w) as f32 + 0.5 - pad) / unit, ((i / w) as f32 + 0.5 - pad) / unit);
            let half = gap(y);
            let cover = ((half - (x - 50.0).abs()) * unit + 0.5).clamp(0.0, 1.0) * ((y - 12.4) * unit + 0.5).clamp(0.0, 1.0);
            if half > 0.0 && cover > 0.0 {
                let across = ((x - 50.0) / (2.0 * ZIP_GAP) + 0.5).clamp(0.0, 1.0);
                let deep = ((y - 12.0) / (12.0 + run)).clamp(0.0, 1.0);
                c.over(i, mix(mix(rgb(206, 78, 74), rgb(250, 172, 66), across), rgb(150, 52, 40), deep * 0.45), cover);
            }
        }
    }
    // both halves of the tape, and a tooth of one side, where the opening has put them
    let both = |x: f32, y: f32| match gap(y) {
        g if g > 0.0 => {
            let out = (x - 50.0).abs() - g;
            (50.0 + out.max(0.0).copysign(x - 50.0), y, (out * unit + 0.5).clamp(0.0, 1.0))
        }
        _ => (x, y, 1.0),
    };
    let one = |side: f32| move |x: f32, y: f32| (x - side * gap(y), y, 1.0);
    let reach = ZIP_GAP * t;
    plate_by(c, shape, (50.0, 50.5), (4.2, 38.5), 1.0, rgb(18, 32, 66), 0.74, reach, both);
    for side in [-4.2, 4.2] {
        plate_by(c, shape, (50.0 + side, 50.5), (0.5, 37.5), 0.5, rgb(255, 255, 255), 0.55, reach, one(side.signum()));
    }
    // (fewer and taller teeth on a small icon, where close ones would run into a grey line)
    let (pitch, tall) = if logical < 48.0 { (6.0, 3.0) } else { (3.6, 1.6) };
    let mut y = 14.0;
    let mut left = true;
    while y < 87.0 {
        let (x, side) = if left { (48.6, -1.0) } else { (51.4, 1.0) };
        plate_by(c, shape, (x, y + 0.6), (2.1, tall / 2.0 + 0.4), 0.5, rgb(29, 54, 87), 1.0, reach, one(side));
        plate_by(c, shape, (x, y), (2.1, tall / 2.0), 0.5, rgb(234, 250, 255), 1.0, reach, one(side));
        y += pitch;
        left = !left;
    }
    // the slider, and its pull, which swings out as it runs
    let (sin, cos) = (16.0 * t).to_radians().sin_cos();
    let hinge = 28.0 + run;
    let swing = move |x: f32, y: f32| {
        let (dx, dy) = (x - 50.0, y - hinge);
        (50.0 + dx * cos + dy * sin, hinge + dy * cos - dx * sin, 1.0)
    };
    plate(c, shape, (50.0, 26.0 + run), (6.0, 4.5), 3.0, rgb(196, 209, 234), 1.0);
    plate_by(c, shape, (50.0, 35.5 + run), (4.2, 8.5), 3.0, rgb(245, 150, 20), 1.0, 7.0 * t, swing);
    plate_by(c, shape, (50.0, 33.0 + run), (2.4, 5.0), 2.0, rgb(255, 214, 110), 0.8, 7.0 * t, swing);
    plate_by(c, shape, (50.0, 40.0 + run), (2.2, 2.4), 1.0, rgb(100, 57, 25), 1.0, 7.0 * t, swing);
}

/// One paper, with a white edge and a soft shadow. `free`: how much more of it looks out of the folder than at rest.
fn sheet(c: &mut Canvas, shape: &Shape, paper: &Paper, (aside, up, lean): (f32, f32, f32), free: f32) {
    let b = &paper.picture;
    if b.width == 0 || b.height == 0 || b.data.len() < (b.width * b.height * 4) as usize {
        return;
    }
    let (w, unit) = (shape.width(), shape.side as f32 / 100.0);
    let (half_w, half_h, mid_x, mid_y) = SHEET;
    let (sin, cos) = lean.to_radians().sin_cos();
    let (bw, bh) = (b.width as f32, b.height as f32);
    // a photo covers the sheet; an icon keeps its size in the part of the page that looks out of the folder
    let (zoom, look_x, look_y) = if paper.photo { ((bw / (2.0 * half_w)).min(bh / (2.0 * half_h)), 0.0, 0.0) } else { (bw.max(bh) / 21.0, 0.0, -half_h + 14.0) };
    let round = 5.0;
    let edge = (1.5f32).max(1.0 / unit);
    // (only the pixels the turned sheet and its shadow can reach)
    let span = |middle: f32, half: f32| {
        let at = |v: f32| ((v * unit + shape.pad as f32).max(0.0) as usize).min(w);
        at(middle - half - 7.0)..at(middle + half + 7.0 + 1.0 / unit)
    };
    let columns = span(mid_x + aside, half_w * cos + half_h * sin.abs());
    for i in span(mid_y + up, half_h * cos + half_w * sin.abs()).flat_map(|y| columns.clone().map(move |x| y * w + x)) {
        let (x, y) = (((i % w) as f32 + 0.5 - shape.pad as f32) / unit - mid_x - aside, ((i / w) as f32 + 0.5 - shape.pad as f32) / unit - mid_y - up);
        let (x, y) = (x * cos + y * sin, y * cos - x * sin);
        // the distance to the sheet's outline, positive inside
        let depth = |x: f32, y: f32| {
            let (dx, dy) = (x.abs() - half_w + round, y.abs() - half_h + round);
            round - dx.max(0.0).hypot(dy.max(0.0)) - dx.max(dy).min(0.0)
        };
        let dark = 0.2 / (1.0 + (-1.1 * depth(x, y - 1.2)).exp());
        if dark > 0.004 {
            c.over(i, rgb(5, 14, 49), dark);
        }
        let d = depth(x, y);
        let cover = (d * unit + 0.5).clamp(0.0, 1.0);
        if cover == 0.0 {
            continue;
        }
        // (a white page is thin where the front covers it: a folder of documents would look like white card, not like glass)
        let cover = if paper.photo { cover } else { cover * (1.0 - 0.72 * ((y + 9.0 - free) / 9.0).clamp(0.0, 1.0)) };
        c.over(i, rgb(252, 253, 255), cover);
        c.paper[i] = c.paper[i].max(cover);
        let within = if paper.photo { ((d - edge) * unit + 0.5).clamp(0.0, 1.0) } else { 1.0 };
        let (px, py) = ((x - look_x) * zoom + bw / 2.0, (y - look_y) * zoom + bh / 2.0);
        if within > 0.0 && (paper.photo || (px >= 0.0 && py >= 0.0 && px < bw && py < bh)) {
            let (colour, alpha) = picture_at(b, px, py, zoom / unit);
            c.over(i, colour, alpha * within);
        }
    }
}

/// The colour and the opacity of a picture around a point: the mean of a square of `span` pixels (at least the four nearest).
fn picture_at(b: &Bgra, x: f32, y: f32, span: f32) -> (Px, f32) {
    let steps = (span.ceil() as i32).clamp(2, 6);
    let (mut sum, mut all) = ([0.0f32; 3], 0.0f32);
    for sy in 0..steps {
        for sx in 0..steps {
            let off = |s: i32| ((s as f32 + 0.5) / steps as f32 - 0.5) * span.max(1.0);
            let px = ((x + off(sx)) as i32).clamp(0, b.width as i32 - 1) as usize;
            let py = ((y + off(sy)) as i32).clamp(0, b.height as i32 - 1) as usize;
            let o = (py * b.width as usize + px) * 4;
            let a = b.data[o + 3] as f32 / 255.0;
            (0..3).for_each(|c| sum[c] += b.data[o + c] as f32 * a);
            all += a;
        }
    }
    (if all > 0.0 { sum.map(|v| v / all) } else { [0.0; 3] }, all / (steps * steps) as f32)
}

/// A soft shadow under a pane: `soft` and `down` in parts of the icon's side.
fn shadow(c: &mut Canvas, shape: &Shape, pane: &Pane, soft: f32, down: f32) {
    let (w, n) = (shape.width(), shape.side as f32);
    let (sigma, down) = ((n * soft).max(0.5), (n * down).round() as usize);
    for y in down..w {
        for x in 0..w {
            let edge = pane.depth[(y - down) * w + x] / sigma;
            let a = 0.24 / (1.0 + (-1.7 * edge).exp());
            if a > 0.004 {
                c.over(y * w + x, rgb(5, 14, 49), a);
            }
        }
    }
}

/// A pane too small for glass. In a `list` it is a little see-through, and deeper on a light one, where the pale face and the white
/// line would be lost on the row.
fn flat(c: &mut Canvas, shape: &Shape, pane: &Pane, front: bool, light: bool, list: bool) {
    let (w, n) = (shape.width(), shape.side as f32);
    for (i, &d) in pane.depth.iter().enumerate() {
        let cover = (d + 0.5).clamp(0.0, 1.0);
        if cover == 0.0 {
            continue;
        }
        let y = ((i / w) as f32 + 0.5 - shape.pad as f32) / n;
        let t = ((y - 0.34) / 0.54).clamp(0.0, 1.0);
        let (top, bottom) = if list && light { (rgb(178, 216, 250), rgb(92, 156, 232)) } else { (rgb(214, 242, 255), rgb(119, 179, 244)) };
        let fill = if front { mix(top, bottom, t) } else if list && !light { rgb(58, 112, 184) } else { rgb(73, 136, 206) };
        c.over(i, fill, if list { cover * FLAT_LIST } else { cover });
        let line = (1.0 - (d - 0.5).abs()).clamp(0.0, 1.0) * cover;
        let (colour, strength) = if front && list && light { (rgb(38, 70, 115), 0.55) } else if front { (rgb(255, 255, 255), 0.8) } else if light { (rgb(38, 70, 115), 0.8) } else { (rgb(19, 38, 84), 0.64) };
        c.over(i, colour, line * strength);
    }
}

fn mix(a: Px, b: Px, t: f32) -> Px {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn bell(x: f32) -> f32 {
    (-x * x).exp()
}

/// The light along a pane's rim at `t` of the way from its upper left to its lower right corner.
fn rim_light(t: f32) -> f32 {
    const STOPS: [f32; 4] = [0.94, 0.33, 0.88, 0.47];
    let at = t.clamp(0.0, 1.0) * 3.0;
    let i = (at as usize).min(2);
    STOPS[i] + (STOPS[i + 1] - STOPS[i]) * (at - i as f32)
}

/// A pane of glass over the scene.
fn glass(c: &mut Canvas, shape: &Shape, pane: &Pane, front: bool, light: bool, thin: Option<f32>) {
    let (w, n, pad) = (shape.width(), shape.side as f32, shape.pad as f32);
    let bezel = (n * 0.109).min(13.0 * shape.scale);
    let rim = (0.9 * shape.scale).max(n * 0.0065);
    let sigma = (n * if front { 0.044 } else { 0.018 }).max(1.0);
    let soft = blurred(&c.scene, w, sigma);
    let sharp = blurred(&c.scene, w, sigma * 0.16);
    let tint = if light { rgb(140, 182, 228) } else { rgb(197, 229, 255) };
    let logical = n / shape.scale;
    // (half the width of the bright line inside the outline, and of the dark one on it)
    let bright = (150.0 / logical).max(1.1) * n / 200.0;
    let dark = (52.0 / logical).max(0.3) * n / 200.0;
    let (outline, outline_a) = if light { (rgb(24, 41, 84), 0.35) } else { (rgb(23, 33, 67), 0.27) };
    for i in 0..w * w {
        let d = pane.depth[i];
        if d < -1.5 {
            continue;
        }
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        let cover = (d + 0.5).clamp(0.0, 1.0);
        let (u, v) = ((x - pad) / n, (y - pad) / n);
        if cover > 0.0 {
            let (nx, ny) = pane.inward[i];
            let depth = d.max(0.0);
            let t = (depth / bezel).min(1.0);
            let shift = rim_shift(t, bezel);
            // the bend at the rim, and the slight magnifying of the whole pane
            let from = |at: f32, way: f32, middle: f32| (at + way * shift + (middle - at) * 0.038_46).round().clamp(0.0, (w - 1) as f32) as usize;
            let k = from(y, ny, w as f32 * 0.57) * w + from(x, nx, w as f32 / 2.0);
            let face = (nx + ny) * std::f32::consts::FRAC_1_SQRT_2;
            let (lit, unlit) = (face.max(0.0).powf(1.6), (-face).max(0.0).powf(1.6));
            let f = depth / rim;
            let edge = bell(f - 0.8) * (0.25 + 0.75 * lit) + 0.2 * lit * (-2.0 * t).exp();
            let glint = (edge * 0.82 + 0.23 * bell(f - 0.35) + 0.24 * unlit * bell(f - 0.5)).clamp(0.0, 1.0);
            let shade = 0.2 * unlit * bell((f - 2.4) / 1.2);
            let near = (1.0 - t).powf(1.4);
            let veil = if front { 0.135 } else { 0.08 } + 0.18 * ((u - 0.22) * 5.0 + v * 2.0).cos().powi(4) + 0.11 * ((0.67 - v) * 2.0).max(0.0) + 0.07 * (1.0 - t);
            let shine = 0.2 * bell((v - 0.84) / 0.024) + 0.23 * bell((u + v * 0.36 - 0.33) / 0.105) * (0.3 + 0.7 * near);
            let white = (glint + shine).clamp(0.0, 1.0);
            let base = mix(soft[k], sharp[k], near);
            let grey = luma(soft[k]);
            let colour: Px = std::array::from_fn(|j| {
                let through = (base[j] + (base[j] - grey) * 0.32) * 1.08;
                let tinted = through * (1.0 - veil) + tint[j] * veil;
                ((tinted + (255.0 - tinted) * white) * (1.0 - 0.09 * near) * (1.0 - shade)).clamp(0.0, 255.0)
            });
            // (a live wallpaper or a list's row shows through the pane itself, and the papers behind it are frosted)
            let solid = thin.map_or(1.0, |base| {
                let through = (base + 0.6 * white).min(1.0);
                through + (1.0 - through) * c.paper[i]
            });
            c.over(i, colour, cover * solid);
            let line = (bright - d + 0.5).clamp(0.0, 1.0) * cover;
            let along = ((u - 0.04) * 0.92 + (v - 0.30) * 0.51) / (0.92 * 0.92 + 0.51 * 0.51);
            c.over(i, [255.0; 3], line * rim_light(along));
        }
        c.over(i, outline, (dark + 0.5 - d.abs()).clamp(0.0, (2.0 * dark).min(1.0)) * outline_a);
    }
}

#[cfg(test)]
mod tests {
    use super::{Behind, Glass, MAX_SIDE, Opening, Paper, Shape, draw, draw_zip, drawn_side, glass_for};
    use rf_core::desktop::geom::Rgb;

    fn at(b: &rf_win::thumbs::Bgra, x: u32, y: u32) -> [u8; 4] {
        let o = ((y * b.width + x) * 4) as usize;
        b.data[o..o + 4].try_into().unwrap()
    }

    #[test]
    fn the_folder_is_whole_inside_and_gone_in_the_corners_at_every_size() {
        for (side, scale) in [(16, 1.0), (32, 1.0), (48, 1.0), (72, 1.5), (96, 1.0), (256, 2.0)] {
            let b = draw(&Shape::new(side, scale), Behind::Colour(Rgb(40, 90, 180)), &[]);
            assert_eq!((b.width, b.height, b.data.len()), (side, side, (side * side * 4) as usize));
            assert_eq!(at(&b, side / 2, side * 2 / 3)[3], 255, "{side}: glass over a known wallpaper hides it, it shows it bent");
            assert!(at(&b, side - 1, 0)[3] < 12, "{side}: nothing at the corner beside the tab");
        }
    }

    #[test]
    fn the_glass_takes_the_colour_behind_it() {
        let shape = Shape::new(96, 1.0);
        let red = at(&draw(&shape, Behind::Colour(Rgb(200, 30, 30)), &[]), 60, 70);
        let blue = at(&draw(&shape, Behind::Colour(Rgb(30, 30, 200)), &[]), 60, 70);
        assert!(red[2] > red[0] + 60, "{red:?}");
        assert!(blue[0] > blue[2] + 60, "{blue:?}");
    }

    #[test]
    fn the_rim_bends_what_is_behind_it_and_the_middle_does_not() {
        assert!(super::rim_shift(0.02, 10.0) > 2.0 * super::rim_shift(0.4, 10.0));
        assert_eq!(super::rim_shift(1.0, 10.0), 0.0);
    }

    #[test]
    fn an_icon_at_the_edge_of_the_wallpaper_or_on_a_live_one_is_drawn_too() {
        let wall = vec![120u8; 20 * 10 * 4];
        for at in [(-30, -30), (15, 8), (500, 500)] {
            draw(&Shape::new(48, 1.0), Behind::Picture { data: &wall, width: 20, height: 10, at }, &[]);
        }
        // a picture whose bytes are missing is no reason to end the program
        draw(&Shape::new(48, 1.0), Behind::Picture { data: &wall[..8], width: 20, height: 10, at: (0, 0) }, &[]);
        let live = draw(&Shape::new(96, 1.0), Behind::Unseen, &[]);
        assert!((60..220).contains(&at(&live, 60, 70)[3]), "the live wallpaper shows through");
    }

    #[test]
    fn what_is_in_the_folder_looks_out_of_it() {
        let red = || Paper { picture: rf_win::thumbs::Bgra { width: 2, height: 2, data: [0, 0, 255, 255].repeat(4) }, photo: true };
        let shape = Shape::new(96, 1.0);
        let wall = || Behind::Colour(Rgb(30, 30, 200));
        let (empty, full) = (draw(&shape, wall(), &[]), draw(&shape, wall(), &[red()]));
        let (e, f) = (at(&empty, 48, 30), at(&full, 48, 30));
        assert!(f[2] > 200 && f[0] < 60, "the photo is above the front: {f:?}");
        assert!(e[0] > e[2], "an empty folder shows the wallpaper: {e:?}");
        assert!(at(&full, 48, 66)[2] > at(&empty, 48, 66)[2] + 40, "and shows through the front");
        // a picture without its bytes, and a folder too small for papers
        let broken = Paper { picture: rf_win::thumbs::Bgra { width: 9, height: 9, data: vec![] }, photo: true };
        draw(&shape, wall(), &[broken]);
        let small = Shape::new(32, 1.0);
        assert_eq!(draw(&small, wall(), &[red()]).data, draw(&small, wall(), &[]).data);
    }

    #[test]
    fn a_list_shows_through_the_glass_and_light_differs_from_dark() {
        for side in [16, 48, 96] {
            let shape = Shape::new(side, 1.0);
            let light = draw(&shape, Behind::List { light: true }, &[]);
            let dark = draw(&shape, Behind::List { light: false }, &[]);
            for b in [&light, &dark] {
                let a = at(b, side / 2, side * 2 / 3)[3];
                assert!((80..252).contains(&a), "{side}: {a}");
            }
            assert_ne!(light.data, dark.data, "{side}");
        }
    }

    #[test]
    fn a_zip_is_drawn_at_every_size_and_is_not_a_folder() {
        for side in [16, 20, 48, 96, 256] {
            let shape = Shape::new(side, 1.0);
            let zip = draw_zip(&shape, Behind::List { light: false });
            assert_eq!(zip.data.len(), (side * side * 4) as usize);
            assert!(at(&zip, side / 2, side / 2)[3] > 80, "{side}");
            assert_ne!(zip.data, draw(&shape, Behind::List { light: false }, &[]).data, "{side}");
        }
    }

    #[test]
    fn an_icon_opens_from_the_picture_it_has_at_rest() {
        let shape = std::sync::Arc::new(Shape::new(96, 1.0));
        let behind = Behind::List { light: false };
        let red = || Paper { picture: rf_win::thumbs::Bgra { width: 2, height: 2, data: [0, 0, 255, 255].repeat(4) }, photo: true };
        for (kind, papers, rest) in [
            (Glass::Folder, vec![], draw(&shape, behind, &[])),
            (Glass::Folder, vec![red(), red(), red()], draw(&shape, behind, &[red(), red(), red()])),
            (Glass::Zip, vec![], draw_zip(&shape, behind)),
        ] {
            let opening = Opening::new(shape.clone(), kind, behind, std::sync::Arc::new(papers));
            let (shut, open) = (opening.frame(0.0), opening.frame(1.0));
            let out = (Opening::spread(shut.width) * 96.0).round() as u32;
            assert_eq!(shut.width, 96 + 2 * out);
            assert!((0..96).all(|y| (0..96).all(|x| at(&rest, x, y) == at(&shut, x + out, y + out))), "{kind:?}");
            assert_ne!(shut.data, open.data, "{kind:?}");
            // nothing reaches the edge of the picture, where it would be cut
            let w = open.width;
            assert!((0..w).all(|i| at(&open, i, 0)[3] < 40 && at(&open, 0, i)[3] < 40 && at(&open, w - 1, i)[3] < 40), "{kind:?}");
        }
        assert!(Opening::fits(48, 1.0) && Opening::fits(96, 2.0) && !Opening::fits(48, 1.5) && !Opening::fits(24, 1.0));
    }

    /// RF_GLASS_ICON_OUT=<folder>: the frames of a folder's and a zip's opening beside each other, to look at; prints what they cost.
    #[test]
    #[ignore = "writes a picture to look at"]
    fn a_picture_of_the_opening() {
        let Some(out) = std::env::var_os("RF_GLASS_ICON_OUT") else { return };
        let papers: Vec<Paper> = std::env::var("RF_GLASS_ICON_IN").unwrap_or_default().split(';').filter(|p| !p.is_empty())
            .filter_map(|p| crate::glass_inside::paper_of(std::path::Path::new(p), 192)).collect();
        let papers = std::sync::Arc::new(papers);
        for side in [96u32, 176] {
            let shape = super::shape(side, 1.0);
            let cells = [0.0, 0.25, 0.5, 0.75, 1.0];
            let w = side + 2 * (side / 4 + 1);
            let mut sheet = image::RgbaImage::from_pixel(w * cells.len() as u32, w * 3, image::Rgba([32, 34, 40, 255]));
            for (row, (kind, papers)) in [(Glass::Folder, papers.clone()), (Glass::Folder, Default::default()), (Glass::Zip, Default::default())].into_iter().enumerate() {
                let start = std::time::Instant::now();
                let opening = Opening::new(shape.clone(), kind, Behind::List { light: false }, papers);
                let still = start.elapsed();
                let start = std::time::Instant::now();
                for (i, t) in cells.iter().enumerate() {
                    let f = opening.frame(*t);
                    for (x, y) in (0..w).flat_map(|y| (0..w).map(move |x| (x, y))) {
                        let p = at(&f, x, y);
                        let a = p[3] as u32;
                        let to = sheet.get_pixel_mut(x + i as u32 * w, y + row as u32 * w);
                        for c in 0..3 {
                            to.0[c] = ((p[2 - c] as u32 * a + to.0[c] as u32 * (255 - a)) / 255) as u8;
                        }
                    }
                }
                eprintln!("{side} px {kind:?}: still {still:?}, a frame {:?}", start.elapsed() / cells.len() as u32);
            }
            sheet.save(std::path::Path::new(&out).join(format!("opening-{side}.png"))).unwrap();
        }
    }

    #[test]
    fn a_huge_box_is_drawn_at_the_largest_side() {
        assert_eq!(drawn_side(96, 1.5), (96, 1.5));
        assert_eq!(drawn_side(1024, 2.0), (MAX_SIDE, 1.0));
    }

    #[test]
    fn the_users_own_icons_come_before_the_glass() {
        assert_eq!(glass_for(true, "", false, false, false), Some(Glass::Folder));
        assert_eq!(glass_for(false, "zip", false, false, false), Some(Glass::Zip));
        assert_eq!(glass_for(false, "7z", false, false, false), None);
        assert_eq!(glass_for(true, "", false, false, true), None, "its own icon");
        for is_dir in [true, false] {
            assert_eq!(glass_for(is_dir, "zip", true, false, false), None, "a theme's picture");
            assert_eq!(glass_for(is_dir, "zip", false, true, false), None, "an icon pack");
        }
    }

    /// Writes the icons over a picture, to look at them: `RF_GLASS_ICON_WALL=<picture> RF_GLASS_ICON_OUT=<png>`.
    #[cfg(windows)]
    #[test]
    #[ignore = "makes a picture to look at"]
    fn a_picture_to_look_at() {
        let wall = image::open(std::env::var("RF_GLASS_ICON_WALL").unwrap()).unwrap().to_rgba8();
        let (w, h) = wall.dimensions();
        let mut bgra = wall.clone().into_raw();
        bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let mut out = wall;
        // (`RF_GLASS_ICON_IN`: files that lie in the folders of the second and third row)
        let inside: Vec<Paper> = std::env::var("RF_GLASS_ICON_IN").unwrap_or_default().split('|').filter(|p| !p.is_empty())
            .filter_map(|p| crate::glass_inside::paper_of(std::path::Path::new(p), 192)).collect();
        let (mut x, mut took) = (40, Vec::new());
        for (side, scale) in [(16, 1.0), (24, 1.0), (32, 1.0), (48, 1.0), (72, 1.5), (96, 1.0), (144, 1.5), (256, 2.0)] {
            let shape = Shape::new(side, scale);
            for row in 0..3u32 {
                let y = 30 + row * (h - 60) / 3;
                let t = std::time::Instant::now();
                let b = draw(&shape, Behind::Picture { data: &bgra, width: w, height: h, at: (x as i32, y as i32) }, if row == 0 { &[] } else { &inside[(row as usize - 1) * inside.len() / 2..row as usize * inside.len() / 2] });
                took.push((side, t.elapsed()));
                for (i, p) in b.data.chunks_exact(4).enumerate() {
                    let (px, py) = (x + i as u32 % side, y + i as u32 / side);
                    if px < w && py < h {
                        let o = out.get_pixel_mut(px, py);
                        for c in 0..3 {
                            o[c] = ((p[2 - c] as u32 * p[3] as u32 + o[c] as u32 * (255 - p[3] as u32)) / 255) as u8;
                        }
                    }
                }
            }
            x += side + 30;
        }
        println!("{took:?}");
        out.save(std::env::var("RF_GLASS_ICON_OUT").unwrap()).unwrap();
    }

    /// The icons of a file list on a light and a dark page, each also on a selected row: `RF_GLASS_ICON_OUT=<png>`, and in
    /// `RF_GLASS_ICON_IN` files that lie in the second folder.
    #[cfg(windows)]
    #[test]
    #[ignore = "makes a picture to look at"]
    fn a_picture_of_the_list_icons() {
        let inside: Vec<Paper> = std::env::var("RF_GLASS_ICON_IN").unwrap_or_default().split('|').filter(|p| !p.is_empty())
            .filter_map(|p| crate::glass_inside::paper_of(std::path::Path::new(p), 192)).collect();
        let pages = [(true, [0xf9u8, 0xf9, 0xf9]), (true, [0xcc, 0xe4, 0xf7]), (false, [0x20, 0x20, 0x20]), (false, [0x1f, 0x3a, 0x52])];
        let (row_h, mut took) = (220u32, Vec::new());
        let mut out = image::RgbaImage::new(1500, row_h * pages.len() as u32);
        for (row, (light, back)) in pages.into_iter().enumerate() {
            let top = row as u32 * row_h;
            for y in top..top + row_h {
                (0..out.width()).for_each(|x| out.put_pixel(x, y, image::Rgba([back[0], back[1], back[2], 255])));
            }
            let mut x = 20;
            for (side, scale) in [(16, 1.0), (20, 1.0), (32, 1.0), (48, 1.0), (96, 1.0), (176, 1.5)] {
                let shape = Shape::new(side, scale);
                for kind in 0..3 {
                    let t = std::time::Instant::now();
                    let b = match kind {
                        0 => draw(&shape, Behind::List { light }, &[]),
                        1 => draw(&shape, Behind::List { light }, &inside),
                        _ => draw_zip(&shape, Behind::List { light }),
                    };
                    took.push((side, t.elapsed()));
                    for (i, p) in b.data.chunks_exact(4).enumerate() {
                        let (px, py) = (x + i as u32 % side, top + (row_h - side) / 2 + i as u32 / side);
                        let o = out.get_pixel_mut(px, py);
                        for c in 0..3 {
                            o[c] = ((p[2 - c] as u32 * p[3] as u32 + o[c] as u32 * (255 - p[3] as u32)) / 255) as u8;
                        }
                    }
                    x += side + 14;
                }
            }
        }
        println!("{took:?}");
        out.save(std::env::var("RF_GLASS_ICON_OUT").unwrap()).unwrap();
    }
}
