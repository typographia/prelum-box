//! The box model: nodes, dimensions and glue setting.
//!
//! hpack (tex.web:12912) and vpackage (tex.web:13161) are the reference.  A
//! box is a list of nodes, three dimensions and a glue setting; packing walks
//! the list once to find the natural size and the four stretch and shrink
//! totals, then stores the excess as a ratio that the renderer applies to each
//! glue.  The glue nodes keep their natural widths, exactly as TeX stores them.
//!
//! Nothing here knows about modes, primitives or fonts.  A glyph arrives with
//! its metrics already resolved, because the scene needs resolved metrics too,
//! and packing then never reaches back into a font table.
//!
//! Dimensions are scaled points in an [i32], accumulated in [i64] and clamped
//! to [MAX_DIMEN] on the way out, so a pathological list cannot wrap around.
//! The ratio is an exact quotient, never a float: every glue in a box is
//! rounded the same way, which a 16.16 fixed point value cannot promise.

/// A dimension in scaled points: 2^16 per point.
pub type Scaled = i32;

pub mod direction;
pub mod pdf_whatsit;
mod positions;
pub use positions::{visit_positions, visit_positions_with_context};

/// The largest legal dimension, 2^30 - 1 scaled points (tex.web:8495).
pub const MAX_DIMEN: Scaled = 1_073_741_823;

/// A dimension the user did not give: TeX's `null_flag` (tex.web:2951).
///
/// `\hrule` has a running width and `\vrule` a running height and depth.
/// The value is below every real dimension, so packing ignores it, and the
/// page writer resolves it against the enclosing box: a running width becomes
/// the box's width, a running height its height, a running depth its depth.
pub const NULL_DIMEN: Scaled = -1_073_741_824;

/// A rule's dimensions with its running ones taken from the box that holds
/// it (tex.web:12422 and 12598).
///
/// `\hrule` has a running width and `\vrule` a running height and depth,
/// and a running dimension means "as wide as the box around me".
#[must_use]
pub fn resolve_rule(rule: Dimensions, inside: Dimensions) -> Dimensions {
    let pick = |value: Scaled, of_box: Scaled| {
        if is_running(value) {
            of_box
        } else {
            value
        }
    };
    Dimensions::new(
        pick(rule.width, inside.width),
        pick(rule.height, inside.height),
        pick(rule.depth, inside.depth),
    )
}

/// Whether a dimension is running rather than given.
#[must_use]
pub const fn is_running(dimension: Scaled) -> bool {
    dimension == NULL_DIMEN
}

/// The largest finite badness (`inf_bad`, tex.web:2350).
pub const INF_BAD: i32 = 10_000;

/// `badness` (tex.web:2337): how bad it is to stretch or shrink by `t` when
/// `s` is available.
///
/// The cube is computed on a scaled `r` so that a large ratio cannot
/// overflow: `r = t/s` in units of 1/297, and `r^3/2^18` is the badness,
/// rounded to the nearest integer (tex.web:2346).  A ratio above 1290 is
/// infinitely bad, which is what makes a box that cannot be adjusted at all
/// cost `inf_bad` rather than an enormous finite number.
#[must_use]
pub fn badness(t: i64, s: i64) -> i32 {
    if t == 0 {
        return 0;
    }
    if s <= 0 {
        return INF_BAD;
    }
    let r = if t <= 7_230_584 {
        t * 297 / s
    } else if s >= 1_663_497 {
        t / (s / 297)
    } else {
        t
    };
    if r > 1290 {
        return INF_BAD;
    }
    ((r * r * r + 131_072) / 262_144) as i32
}

/// Clamp an accumulated dimension into the legal range.
pub fn clamp(value: i64) -> Scaled {
    if value > MAX_DIMEN as i64 {
        MAX_DIMEN
    } else if value < -(MAX_DIMEN as i64) {
        -MAX_DIMEN
    } else {
        value as Scaled
    }
}

/// `print_scaled` (`tex.web:2211`): a dimension in points, to five decimal
/// places, rounded — so 1.5pt prints as `1.5` and one scaled point prints as
/// `0.00002`.
///
/// This is the only decimal form the engine has: the transcript prints it and
/// the SVG writer prints it, so a coordinate in the output is the number
/// `\showthe` would print for the same dimension.  The unit is the caller's.
///
/// # Panics
///
/// Never for a dimension: callers pass `|s| <= max_dimen` (2^30-1).
#[must_use]
pub fn print_scaled(s: Scaled) -> String {
    // 2^16 scaled points per point (`unity`, `tex.web:2177`).
    const UNITY: i32 = 65_536;
    let mut s = s;
    let mut out = String::new();
    if s < 0 {
        out.push('-');
        s = -s;
    }
    out.push_str(&(s / UNITY).to_string());
    out.push('.');
    s = 10 * (s % UNITY) + 5;
    let mut delta = 10;
    loop {
        if delta > UNITY {
            // Round the last digit: `s:=s+@'100000-50000`.
            s += 32_768 - 50_000;
        }
        out.push(char::from(b'0' + (s / UNITY) as u8));
        s = 10 * (s % UNITY);
        delta *= 10;
        if s <= delta {
            return out;
        }
    }
}

/// The order of infinity of a glue's stretch or shrink.
///
/// The derived ordering is TeX's: normal glue gives way first, then fil, then
/// fill, and filll is the last to move (tex.web:13052).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Order {
    /// Finite glue.
    #[default]
    Normal,
    /// `plus 1fil`.
    Fil,
    /// `plus 1fill`.
    Fill,
    /// `plus 1filll`.
    Filll,
}

impl Order {
    /// Every order, weakest first.
    pub const ALL: [Order; 4] = [Order::Normal, Order::Fil, Order::Fill, Order::Filll];

    /// The index into the four totals.
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// A glue specification: a width and the amounts it may grow and shrink.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Glue {
    /// The natural width.
    pub width: Scaled,
    /// How far the glue may stretch.
    pub stretch: Scaled,
    /// How far the glue may shrink.
    pub shrink: Scaled,
    /// The order of the stretch.
    pub stretch_order: Order,
    /// The order of the shrink.
    pub shrink_order: Order,
    /// The glue parameter this specification came from, which the node-list
    /// printer shows as `\glue(\baselineskip)`.  Glue the user wrote has no
    /// name (tex.web:3796).
    pub name: Option<&'static [u8]>,
}

impl Glue {
    /// Zero width, no stretch, no shrink.
    pub const ZERO: Glue = Glue {
        width: 0,
        stretch: 0,
        shrink: 0,
        stretch_order: Order::Normal,
        shrink_order: Order::Normal,
        name: None,
    };

    /// A finite glue of the given width, stretch and shrink.
    pub const fn new(width: Scaled, stretch: Scaled, shrink: Scaled) -> Glue {
        Glue {
            width,
            stretch,
            shrink,
            ..Glue::ZERO
        }
    }

    /// The same glue with a different stretch order.
    pub const fn with_stretch_order(self, order: Order) -> Glue {
        Glue {
            stretch_order: order,
            ..self
        }
    }

    /// The same glue with a different shrink order.
    pub const fn with_shrink_order(self, order: Order) -> Glue {
        Glue {
            shrink_order: order,
            ..self
        }
    }

    /// The same glue, remembering the parameter it was read from.
    pub const fn named(self, name: &'static [u8]) -> Glue {
        Glue {
            name: Some(name),
            ..self
        }
    }
}

/// The glue parameters the engine names, in the order it names them.
///
/// A glue node remembers which parameter it came from, so the node printer can
/// say \glue(\baselineskip).  That name is a static slice, which a format
/// cannot write; this table is the inverse, so a loaded node names its
/// parameter again instead of losing it.
pub const NAMED_GLUE: &[&[u8]] = &[
    b"spaceskip",
    b"parskip",
    b"parfillskip",
    b"leftskip",
    b"rightskip",
    b"lineskip",
    b"baselineskip",
    b"tabskip",
    b"topskip",
];

/// The static name a glue node uses for a name, if the engine names it.
#[must_use]
pub fn glue_name(name: &[u8]) -> Option<&'static [u8]> {
    NAMED_GLUE.iter().copied().find(|n| *n == name)
}

/// The three dimensions of a box or a rule.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Dimensions {
    /// The horizontal extent, which is also the advance.
    pub width: Scaled,
    /// The extent above the baseline.
    pub height: Scaled,
    /// The extent below the baseline.
    pub depth: Scaled,
}

impl Dimensions {
    /// Zero width, zero height, zero depth.
    pub const ZERO: Dimensions = Dimensions {
        width: 0,
        height: 0,
        depth: 0,
    };

    /// The three dimensions.
    pub const fn new(width: Scaled, height: Scaled, depth: Scaled) -> Dimensions {
        Dimensions {
            width,
            height,
            depth,
        }
    }

    /// Height plus depth: how tall the box is from its top to its bottom.
    pub const fn total_height(self) -> Scaled {
        self.height.saturating_add(self.depth)
    }
}

/// What a box's glue setting does.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sign {
    /// The glue is used at its natural width.
    #[default]
    Normal,
    /// The glue grows by the ratio times its stretch.
    Stretching,
    /// The glue shrinks by the ratio times its shrink.
    Shrinking,
}

impl Sign {
    /// The index of the sign in TeX's glue_sign.
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// The quotient `num / den`, with `den > 0`.
///
/// The quotient is reduced, so two ratios that name the same number compare
/// equal.  Applying it converts to `f64` first: TeX stores `glue_set` as a
/// `real` (`glue_ratio=real`, tex.web:2373), and `cur_g` is
/// `round(glue_set * cur_glue)` in double precision (tex.web:12446).  An
/// exact rational rounds a hair differently at the half-way points, which
/// moves a glued word by one scaled point.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ratio {
    num: i64,
    den: i64,
}

impl Ratio {
    /// Zero.
    pub const ZERO: Ratio = Ratio { num: 0, den: 1 };

    /// One: the glue moves by its full stretch or shrink.
    pub const ONE: Ratio = Ratio { num: 1, den: 1 };

    /// The quotient `num / den`, reduced.  The denominator must not be zero.
    ///
    /// A negative denominator is folded into the numerator: the ratio is a
    /// signed quantity, because TeX divides by the total stretch whatever its
    /// sign (tex.web:13048), and a box can be given a negative stretch such as
    /// `\hskip 0pt plus -1bp`.  The stored denominator is then positive.
    pub fn new(num: i64, den: i64) -> Ratio {
        assert!(den != 0, "a ratio's denominator must not be zero");
        let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
        if num == 0 {
            return Ratio::ZERO;
        }
        let g = gcd(num.unsigned_abs(), den as u64) as i64;
        Ratio {
            num: num / g,
            den: den / g,
        }
    }

    /// The numerator.
    pub const fn num(self) -> i64 {
        self.num
    }

    /// The denominator, always positive.
    pub const fn den(self) -> i64 {
        self.den
    }

    /// `value * num / den`, rounded to the nearest scaled point, as TeX's
    /// `round(float(glue_set) * cur_glue)` does (tex.web:12446).
    pub fn apply(self, value: Scaled) -> Scaled {
        self.apply_wide(i64::from(value))
    }

    /// The same for a value that may exceed a dimension because it is a
    /// running total of glue.
    fn apply_wide(self, value: i64) -> Scaled {
        if self.num == 0 || value == 0 {
            return 0;
        }
        // TeX clamps the product to a billion before rounding it
        // (`vet_glue`, tex.web:12432).
        let product = ((self.num as f64 / self.den as f64) * value as f64)
            .clamp(-1_000_000_000.0, 1_000_000_000.0);
        let rounded = if product >= 0.0 {
            (product + 0.5) as i64
        } else {
            (product - 0.5) as i64
        };
        clamp(rounded)
    }
}

impl Default for Ratio {
    fn default() -> Ratio {
        Ratio::ZERO
    }
}

fn gcd(a: u64, b: u64) -> u64 {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

/// What hpack or vpackage decided to do with the glue of a box.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GlueSetting {
    /// Whether the glue is stretched, shrunk or left alone.
    pub sign: Sign,
    /// The order of infinity that was chosen.
    pub order: Order,
    /// The fraction of the stretch or shrink that is used.
    pub ratio: Ratio,
}

impl GlueSetting {
    /// The setting of a box whose glue is not adjusted.
    pub const NORMAL: GlueSetting = GlueSetting {
        sign: Sign::Normal,
        order: Order::Normal,
        ratio: Ratio::ZERO,
    };

    /// The width of `glue` under this setting, on its own.
    ///
    /// Glue of another order is not adjusted at all: a normal glue in a box
    /// stretched at fil order keeps its natural width.  A writer that sets a
    /// whole list must use [GlueSetting::advance] instead, because TeX rounds
    /// the running total of the glue rather than each glue by itself.
    pub fn width(self, glue: Glue) -> Scaled {
        match self.sign {
            Sign::Normal => glue.width,
            Sign::Stretching if glue.stretch_order == self.order => {
                glue.width.saturating_add(self.ratio.apply(glue.stretch))
            }
            Sign::Shrinking if glue.shrink_order == self.order => {
                glue.width.saturating_sub(self.ratio.apply(glue.shrink))
            }
            _ => glue.width,
        }
    }

    /// The width of `glue` as it is set in a list, given the glue before it.
    ///
    /// tex.web keeps the stretch it has passed in `cur_glue` and rounds the
    /// total (`cur_g`), then advances by `width - cur_g + new cur_g`
    /// (tex.web:12439).  Rounding the total rather than each glue is why two
    /// equal spaces in one line can come out a unit apart, and a writer that
    /// rounded each glue would place every character after the second space a
    /// unit away from where TeX puts it.
    pub fn advance(self, glue: Glue, running: &mut Running) -> Scaled {
        match self.sign {
            Sign::Normal => glue.width,
            Sign::Stretching if glue.stretch_order == self.order => {
                running.total = running.total.saturating_add(i64::from(glue.stretch));
                let rounded = self.ratio.apply_wide(running.total);
                let width = glue
                    .width
                    .saturating_add(rounded.saturating_sub(running.rounded));
                running.rounded = rounded;
                width
            }
            Sign::Shrinking if glue.shrink_order == self.order => {
                running.total = running.total.saturating_sub(i64::from(glue.shrink));
                let rounded = self.ratio.apply_wide(running.total);
                let width = glue
                    .width
                    .saturating_add(rounded.saturating_sub(running.rounded));
                running.rounded = rounded;
                width
            }
            _ => glue.width,
        }
    }
}

/// The glue a list has passed so far, as tex.web accumulates it.
///
/// `total` is `cur_glue`, a float in tex.web, and `rounded` is `cur_g`, its
/// value after the box's ratio.  The total is kept exact here, but it is
/// rounded at the same points, so a line of equal spaces comes out with the
/// same one-unit differences TeX gives.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Running {
    /// `cur_glue`: the stretch or shrink of the glue passed so far, signed.
    total: i64,
    /// `cur_g`: that total after the ratio, rounded.
    rounded: Scaled,
}

impl Default for GlueSetting {
    fn default() -> GlueSetting {
        GlueSetting::NORMAL
    }
}

/// What a box is packed to: nothing, an exact size, or its natural size plus
/// an amount.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Target {
    /// No `to` and no `spread`: the natural size.
    #[default]
    Natural,
    /// `to w`: the box is exactly `w` wide or tall.
    To(Scaled),
    /// `spread w`: the box is `w` wider or taller than its natural size.
    Spread(Scaled),
}

/// A rule: a solid rectangle with three dimensions.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rule {
    /// The rectangle's dimensions.
    pub dims: Dimensions,
    /// LuaTeX's `empty_rule` subtype: takes space but is never drawn.
    pub empty: bool,
}

impl Rule {
    /// A rule of the given width, height and depth.
    pub const fn new(width: Scaled, height: Scaled, depth: Scaled) -> Rule {
        Rule {
            dims: Dimensions::new(width, height, depth),
            empty: false,
        }
    }

    /// An invisible rule of the given dimensions (`\nohrule`, `\novrule`).
    pub const fn empty(width: Scaled, height: Scaled, depth: Scaled) -> Rule {
        Rule {
            dims: Dimensions::new(width, height, depth),
            empty: true,
        }
    }
}

/// A character with its metrics already resolved.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Glyph {
    /// The font the character was set in.
    pub font: u16,
    /// The character code.
    pub ch: u32,
    /// The character's metrics.
    pub dims: Dimensions,
}

impl Glyph {
    /// A glyph of the given font and character, with resolved metrics.
    pub const fn new(font: u16, ch: u32, dims: Dimensions) -> Glyph {
        Glyph { font, ch, dims }
    }
}

/// A ligature: one glyph fabricated from two or more characters
/// (tex.web:3003).
///
/// The ligature has the font and metrics of the character it became, and the
/// characters it replaced are kept in order: `\showbox` prints them, and
/// hyphenation reads them when it looks for a break inside a word.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Ligature {
    /// The font the ligature was set in.
    pub font: u16,
    /// The character code of the ligature itself.
    pub ch: u32,
    /// The ligature's metrics.
    pub dims: Dimensions,
    /// The characters the ligature replaced, in the order they were read.
    pub components: Vec<u8>,
    /// Which implicit boundaries took part (tex.web:3013): bit 1 is the left
    /// boundary, bit 0 the right one.
    pub boundaries: u8,
}

impl Ligature {
    /// A ligature of the given font, character, metrics and components.
    pub const fn new(
        font: u16,
        ch: u32,
        dims: Dimensions,
        components: Vec<u8>,
        boundaries: u8,
    ) -> Ligature {
        Ligature {
            font,
            ch,
            dims,
            components,
            boundaries,
        }
    }
}

/// One glyph of a shaped run: the glyph id, the advance it takes, and where a
/// shaper moved it from the pen position.
///
/// The advance already includes any kerning the shaper applied, so the sum of
/// a run's advances is its width.  The offsets are relative to the pen and are
/// zero for a run a shaper left alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ShapedGlyph {
    /// The glyph id in the font.
    pub glyph: u16,
    /// The horizontal advance, in scaled points.
    pub advance: Scaled,
    /// How far the shaper moved the glyph from the pen position, rightwards.
    pub x_offset: Scaled,
    /// How far the shaper moved the glyph from the baseline, upwards.
    pub y_offset: Scaled,
    /// The index of the character this glyph belongs to, in [`Word::chars`].
    ///
    /// One glyph can stand for several characters (`fi`) and one character can
    /// take several glyphs, so the cluster is the only bridge between the
    /// logical and the visual order.
    pub cluster: u32,
}

/// A native word: a run of characters set by a shaper into glyphs
/// (docs/12 6.2).
///
/// TeX's [`Glyph`] and [`Ligature`] nodes cannot hold a shaped run: one glyph
/// may stand for several characters, one character may take several glyphs,
/// and the visual order may differ from the logical one.  The characters are
/// kept beside the glyphs because `\showbox` prints them and hyphenation reads
/// them; the glyphs are what the writers draw.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Word {
    /// The font the word was set in.
    pub font: u16,
    /// The characters, in logical order.
    pub chars: Vec<u32>,
    /// The glyphs, in visual order.
    pub glyphs: Vec<ShapedGlyph>,
    /// The word's metrics: the sum of the advances, and the ink's extent.
    pub dims: Dimensions,
    /// Whether the shaper laid the glyphs out right to left.
    pub right_to_left: bool,
}

impl Word {
    /// A native word of the given font, characters and glyphs.
    pub fn new(
        font: u16,
        chars: Vec<u32>,
        glyphs: Vec<ShapedGlyph>,
        dims: Dimensions,
        right_to_left: bool,
    ) -> Word {
        Word {
            font,
            chars,
            glyphs,
            dims,
            right_to_left,
        }
    }
}

/// An insertion: vertical material that belongs to a page class but is not
/// part of the page (tex.web:2966).
///
/// The class is the box number the user gave, and the three parameters are
/// read when the insertion is made, because they belong to the page it lands
/// on and not to the one it was written in: `\splittopskip` and
/// `\splitmaxdepth` are for the split, and `\floatingpenalty` is charged
/// when the material floats to a later page.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Ins {
    /// The insertion class, 0 to 254; TeX turns 255 into 0.
    pub class: u8,
    /// The vertical material.
    pub list: Vec<Node>,
    /// The natural height plus depth of the material.
    pub height: Scaled,
    /// `\splittopskip` at the time of the insertion.
    pub split_top: Glue,
    /// `\splitmaxdepth` at the time of the insertion.
    pub split_depth: Scaled,
    /// `\floatingpenalty` at the time of the insertion.
    pub float_cost: i32,
}

impl Ins {
    /// An insertion of the given class and material.
    pub const fn new(
        class: u8,
        list: Vec<Node>,
        height: Scaled,
        split_top: Glue,
        split_depth: Scaled,
        float_cost: i32,
    ) -> Ins {
        Ins {
            class,
            list,
            height,
            split_top,
            split_depth,
            float_cost,
        }
    }
}

/// The three leader commands (tex.web:20800).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LeaderKind {
    /// `\leaders`: the copies are flush with the ends, and the leftover
    /// space is shared between them.
    Normal,
    /// `\cleaders`: the copies are centred, half the leftover on each side.
    Centered,
    /// `\xleaders`: the leftover space is divided into equal gaps, one
    /// between each pair of copies and half a gap at each end.
    Expanded,
    /// LuaTeX's `\gleaders`: copies align to the page reference point
    /// instead of the start of the glue.
    Global,
}

/// A glue whose space is filled with copies of a box or rule
/// (tex.web:21902).
///
/// The node is glue as far as packing is concerned: its width, stretch and
/// shrink are the glue's, and the copies are drawn only when the list is
/// shipped.  That is why a `\leaders\hbox{...}\hskip 1fill` takes exactly
/// the space the `\hskip` would.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Leaders {
    /// How the copies are placed.
    pub kind: LeaderKind,
    /// The glue the copies fill.
    pub glue: Glue,
    /// The box or rule to repeat.
    pub leader: Box<Node>,
}

/// A mark node (tex.web:2966).
///
/// The text is a token list, not a box: it is never set, only handed to the
/// output routine through \botmark and its companions.  Plain TeX has one
/// class of mark, 0; e-TeX's `\marks<n>` adds classes up to 32767
/// (etex.ch:5440).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Mark {
    /// The mark class, 0 for plain TeX's \mark.
    pub class: u16,
    /// The token list the mark carries.  It has no source positions: the
    /// mark outlives the input it came from.
    #[cfg(feature = "tex-whatsits")]
    pub text: Vec<prelum_input::Token>,
}

impl Mark {
    /// The mark class, 0 for plain TeX's `\mark` and up to 32767 for
    /// e-TeX's `\marks<n>` (etex.ch:5440).
    #[must_use]
    pub const fn class(&self) -> u16 {
        self.class
    }
}

/// Internal tag values carried immediately before a kern node to keep the
/// TeX/pdfTeX kern subtype through layout.  They are metadata, not material:
/// layout ignores them and the writers never draw them.
pub const KERN_TAG_EXPLICIT: u32 = 0x4b45_0001;
pub const KERN_TAG_ACCENT: u32 = 0x4b45_0002;
/// LuaTeX's `font_kern` and `italic_kern` node subtypes.
pub const KERN_TAG_FONT: u32 = 0x4b45_0006;
pub const KERN_TAG_ITALIC: u32 = 0x4b45_0007;
/// Tags before the pair of nodes that stand for pdfTeX's `margin_kern_node`:
/// `\kern` with the protrusion amount at a line's left or right margin
/// (`pdftex.web:3772`, `new_margin_kern`).
pub const KERN_TAG_LEFT_MARGIN: u32 = 0x4b45_0004;
pub const KERN_TAG_RIGHT_MARGIN: u32 = 0x4b45_0005;
/// Marks the place of a LuaTeX ghost glyph while the paragraph is still
/// being built; it is stripped before a box is packed.
pub const GHOST_TAG: u32 = 0x4748_0001;
/// LuaTeX's `local_paragraph` node at the start of a paragraph list.
pub const LOCAL_PAR_TAG: u32 = 0x5041_0001;
/// Marks a saved box placed by LuaTeX's `\useboxresource`; a backend may
/// draw it as one reusable form object instead of inline material.
pub const BOX_RESOURCE_TAG: u32 = 0x424f_5801;
/// Marks a saved box placed by pdfTeX's `\pdfrefxform`; `\showbox` prints
/// the form's dimensions as `\pdfrefxform(h+d)xw`.
pub const PDF_REFXFORM_TAG: u32 = 0x5044_4658;

/// Whether `tag` marks one of the two margin protrusion kerns.
#[must_use]
pub const fn is_margin_kern_tag(tag: u32) -> bool {
    tag == KERN_TAG_LEFT_MARGIN || tag == KERN_TAG_RIGHT_MARGIN
}

/// Whether `tag` is one of the reserved kern-subtype tags.  A `Node::Kern`
/// without one of these immediately before it is TeX's `normal` kern.
#[must_use]
pub const fn is_kern_tag(tag: u32) -> bool {
    tag == KERN_TAG_EXPLICIT
        || tag == KERN_TAG_ACCENT
        || tag == KERN_TAG_FONT
        || tag == KERN_TAG_ITALIC
        || is_margin_kern_tag(tag)
}

/// The reserved kern-subtype tag immediately before the kern at `index`.
///
/// Tags are metadata rather than list material, so the adjacency check keeps
/// an unrelated tag (a language marker, a test marker) from changing a kern's
/// subtype.
#[must_use]
pub fn kern_tag_at(list: &[Node], index: usize) -> Option<u32> {
    let Some(Node::Kern(_)) = list.get(index) else {
        return None;
    };
    let Some(Node::Tag(tag)) = index.checked_sub(1).and_then(|i| list.get(i)) else {
        return None;
    };
    is_kern_tag(*tag).then_some(*tag)
}

/// Whether the node at `index` is an explicit kern: `\kern` or `\/`.
#[must_use]
pub fn is_explicit_kern(list: &[Node], index: usize) -> bool {
    kern_tag_at(list, index) == Some(KERN_TAG_EXPLICIT)
}

/// Whether the node at `index` is a normal (font-program) kern, the only
/// kern subtype TeX lets a hyphenated word contain.  LuaTeX's shaped font
/// kerns stay inside a word too: shaping already ran by the time our
/// paragraph builder sees the word.
#[must_use]
pub fn is_normal_kern(list: &[Node], index: usize) -> bool {
    matches!(list.get(index), Some(Node::Kern(_)))
        && matches!(kern_tag_at(list, index), None | Some(KERN_TAG_FONT))
}

/// One node of a list.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Node {
    /// A horizontal box.
    HList(HList),
    /// A vertical box.
    VList(VList),
    /// A rule.
    Rule(Rule),
    /// A character.
    Glyph(Glyph),
    /// A character made from several (tex.web:3003).
    Ligature(Ligature),
    /// A native word whose characters a shaper turned into glyphs
    /// (docs/12 6.2).  Built only by the `xetex` personality's word setter.
    Word(Word),
    /// Glue.
    Glue(Glue),
    /// A kern of the given width.
    Kern(Scaled),
    /// A penalty of the given value.
    Penalty(i32),
    /// A discretionary break: what to put before the break, what to put
    /// after it, and what to put instead when no break is taken
    /// (§\discretionary§, tex.web:17330).
    Discretionary(Box<Discretionary>),
    /// An insertion: vertical material for a page class (tex.web:2966).
    Ins(Box<Ins>),
    /// A glue filled with copies of a box or rule (tex.web:21902).
    Leaders(Box<Leaders>),
    /// A mark: text that travels with the page rather than being set where
    /// it is written (tex.web:2966).
    Mark(Box<Mark>),
    /// The vertical material of a \vadjust, waiting in the line it was
    /// written in until the line is packed (tex.web:2966).  It takes no
    /// room in the line and is moved out to the enclosing vertical list.
    Adjust(Vec<Node>),
    /// A whatsit that says something to the output: a \special
    /// (tex.web:13500).
    Special(Box<Special>),
    /// A deferred \write (tex.web:24847): the text is written when the box
    /// that holds it is shipped out, and the listing shows it where it was
    /// written.
    Write(Box<Write>),
    /// `\pdfsavepos`: a whatsit that records where it sits when the page is
    /// shipped (pdftex.web:35229).  It writes nothing itself.
    SavePos,
    /// `\mathon` or `\mathoff`: the boundary of an inline formula.  TeX
    /// splices a formula's nodes into the paragraph between two of these
    /// (tex.web:22462), and their width is `\mathsurround`.
    Math(MathNode),
    /// A text direction directive: e-TeX's `\beginL`, `\endL`, `\beginR`,
    /// `\endR`, and the internal `\beginM`/`\endM` pair it puts around a
    /// formula so hyphenation is not confused by the formula's material
    /// (etex.ch:3838-3845).
    ///
    /// The node takes no room and is not a breakpoint.  It is e-TeX's
    /// `math_node` with an LR subtype (etex.ch:3880), which is why
    /// [`type_code`] gives it the math number: a glue after a directive is
    /// not a legal breakpoint, exactly as after a `\mathoff`.
    Dir(DirKind),
    /// Host metadata: a marker the engine never creates, carrying no
    /// material.  A host that builds its own lists can interleave tags and
    /// find its items again after line breaking; the writers skip them and
    /// `visit_positions` visits them at their `(h, v)`.  A tag is not a
    /// breakpoint and has no width, height or depth; a tag at the head of a
    /// line after a break is pruned with the glue it sits in, like the
    /// glue itself.
    Tag(u32),
}

/// One end of an inline formula.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MathNode {
    /// True for `\mathon`, the node before the formula.
    pub before: bool,
    /// `\mathsurround`'s width, which the node contributes to the line.
    pub width: Scaled,
}

/// Which text direction directive a [`Node::Dir`] is.
///
/// e-TeX keeps these as `math_node` subtypes: `L_code`, `R_code` and the
/// `begin_M_code`/`end_M_code` pair (etex.ch:279-290).  A flat enum carries
/// the same information, and the direction of a run is the direction of its
/// `begin` and `end` nodes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DirKind {
    /// `\beginL`: the run from here is left-to-right.
    BeginL,
    /// `\endL`: the left-to-right run ends here.
    EndL,
    /// `\beginR`: the run from here is right-to-left.
    BeginR,
    /// `\endR`: the right-to-left run ends here.
    EndR,
    /// The internal `\beginM`: a formula starts, and the direction stack is
    /// kept across it (etex.ch:3838).
    BeginM,
    /// The internal `\endM`.
    EndM,
}

impl DirKind {
    /// Whether the directive opens a run.
    #[must_use]
    pub const fn is_begin(self) -> bool {
        matches!(self, Self::BeginL | Self::BeginR | Self::BeginM)
    }

    /// Whether the directive closes a run.
    #[must_use]
    pub const fn is_end(self) -> bool {
        matches!(self, Self::EndL | Self::EndR | Self::EndM)
    }

    /// The direction the directive is about, or `None` for the formula pair,
    /// which crosses a direction boundary rather than setting one.
    #[must_use]
    pub const fn direction(self) -> Option<Dir> {
        match self {
            Self::BeginL | Self::EndL => Some(Dir::Left),
            Self::BeginR | Self::EndR => Some(Dir::Right),
            Self::BeginM | Self::EndM => None,
        }
    }

    /// The directive that closes this one, when it opens a run.
    #[must_use]
    pub const fn closes(self) -> Option<Self> {
        match self {
            Self::BeginL => Some(Self::EndL),
            Self::BeginR => Some(Self::EndR),
            Self::BeginM => Some(Self::EndM),
            _ => None,
        }
    }

    /// The byte a format file stores for the directive.  Kept beside the
    /// enum so a new directive gets a tag in one place, not two.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::BeginL => 0,
            Self::EndL => 1,
            Self::BeginR => 2,
            Self::EndR => 3,
            Self::BeginM => 4,
            Self::EndM => 5,
        }
    }

    /// The directive a format byte names, if it names one.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::BeginL,
            1 => Self::EndL,
            2 => Self::BeginR,
            3 => Self::EndR,
            4 => Self::BeginM,
            5 => Self::EndM,
            _ => return None,
        })
    }

    /// The name e-TeX prints for the directive.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::BeginL => "beginL",
            Self::EndL => "endL",
            Self::BeginR => "beginR",
            Self::EndR => "endR",
            Self::BeginM => "beginM",
            Self::EndM => "endM",
        }
    }
}

/// A text direction (e-TeX's `left_to_right`/`right_to_left`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    /// Left to right, the direction of a document that says nothing.
    Left,
    /// Right to left.
    Right,
}

impl Dir {
    /// The other direction (e-TeX's `reflected`).
    #[must_use]
    pub const fn reflected(self) -> Dir {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// A \special: bytes for whatever reads the output file.
///
/// It takes no room and is drawn by nobody.  The DVI writer turns it into an
/// xxx opcode, which is how a driver is told to do something the page cannot
/// say.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Special {
    /// The bytes, already expanded and rendered by the interpreter.
    pub text: Vec<u8>,
}

/// A deferred \write: the stream and the tokens, kept as a whatsit until the
/// page that holds it is shipped out.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Write {
    /// TeX's stream number: 0 to 15 is a file, 16 the log and 17 the
    /// terminal (tex.web:24685).
    pub stream: i32,
    /// The tokens, unexpanded: `\write` scans them as they stand and they
    /// are expanded when the page ships (tex.web:24708, 24883).
    #[cfg(feature = "tex-whatsits")]
    pub tokens: Vec<prelum_input::Token>,
}

/// The three lists of a discretionary break.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Discretionary {
    /// The material before the break, such as a hyphen.
    pub pre: Vec<Node>,
    /// The material after the break.
    pub post: Vec<Node>,
    /// The material used when the break is not taken.
    pub replace: Vec<Node>,
    /// `replace_count` (tex.web:3058): how many following nodes the
    /// discretionary replaces.  A built line moves those nodes out as
    /// siblings, so their width is counted once while the count still prints
    /// as `replacing N`.
    pub replace_count: u32,
    /// A fixed break penalty for LuaTeX's explicit/automatic discretionary
    /// nodes; `None` selects the ordinary `\hyphenpenalty`/`\exhyphenpenalty`
    /// rule from whether `pre` has material.
    pub penalty: Option<i32>,
}

impl Node {
    /// The node's three dimensions.  Glue and kerns are as wide as their
    /// width and have no height or depth; a penalty has no dimensions.
    pub fn dims(&self) -> Dimensions {
        match self {
            Node::HList(b) => b.dims,
            Node::VList(b) => b.dims,
            Node::Rule(r) => r.dims,
            Node::Glyph(g) => g.dims,
            Node::Ligature(l) => l.dims,
            Node::Word(w) => w.dims,
            Node::Glue(g) => Dimensions::new(g.width, 0, 0),
            Node::Kern(w) => Dimensions::new(*w, 0, 0),
            Node::Penalty(_) => Dimensions::ZERO,
            Node::Discretionary(_) => Dimensions::ZERO,
            // An insertion takes no space on the page it belongs to: it
            // shrinks the goal instead (tex.web:19590).
            Node::Ins(_) | Node::Mark(_) | Node::Special(_) | Node::Write(_) | Node::Adjust(_) => {
                Dimensions::ZERO
            }
            // A save position writes nothing and takes no room either.
            Node::SavePos => Dimensions::ZERO,
            // A host's tag is a marker, not material.
            Node::Tag(_) => Dimensions::ZERO,
            // `\\mathsurround` is the only room a math boundary takes.
            Node::Math(m) => Dimensions::new(m.width, 0, 0),
            // A direction directive is not material: it says how the runs
            // around it are ordered, and the writers do the ordering.
            Node::Dir(_) => Dimensions::ZERO,
            // Leaders are glue: the copies are drawn when the list ships.
            Node::Leaders(l) => Dimensions::new(l.glue.width, 0, 0),
        }
    }

    /// Replace a box's dimensions (LuaTeX's `\useboxresource` does this for
    /// the placed copy of a saved form).
    pub fn set_box_dims(&mut self, dims: Dimensions) {
        match self {
            Node::HList(b) => b.dims = dims,
            Node::VList(b) => b.dims = dims,
            Node::Rule(r) => r.dims = dims,
            _ => {}
        }
    }

    /// Set the node's shift.  Only boxes move.
    pub fn set_shift(&mut self, value: Scaled) {
        match self {
            Node::HList(b) => b.shift = value,
            Node::VList(b) => b.shift = value,
            _ => {}
        }
    }

    /// The node's shift.  Only boxes move.
    pub fn shift(&self) -> Scaled {
        match self {
            Node::HList(b) => b.shift,
            Node::VList(b) => b.shift,
            _ => 0,
        }
    }

    /// A rule node.
    pub const fn rule(width: Scaled, height: Scaled, depth: Scaled) -> Node {
        Node::Rule(Rule::new(width, height, depth))
    }

    /// An invisible rule that takes space but draws nothing.
    #[must_use]
    pub const fn empty_rule(width: Scaled, height: Scaled, depth: Scaled) -> Node {
        Node::Rule(Rule::empty(width, height, depth))
    }

    /// A glyph node with resolved metrics.
    pub const fn glyph(font: u16, ch: u32, dims: Dimensions) -> Node {
        Node::Glyph(Glyph::new(font, ch, dims))
    }

    /// A ligature node.
    pub fn ligature(
        font: u16,
        ch: u32,
        dims: Dimensions,
        components: Vec<u8>,
        boundaries: u8,
    ) -> Node {
        Node::Ligature(Ligature::new(font, ch, dims, components, boundaries))
    }

    /// A native word: characters a shaper turned into glyphs.
    pub fn word(
        font: u16,
        chars: Vec<u32>,
        glyphs: Vec<ShapedGlyph>,
        dims: Dimensions,
        right_to_left: bool,
    ) -> Node {
        Node::Word(Word::new(font, chars, glyphs, dims, right_to_left))
    }

    /// A glue node.
    pub const fn glue(glue: Glue) -> Node {
        Node::Glue(glue)
    }

    /// A kern node.
    pub const fn kern(width: Scaled) -> Node {
        Node::Kern(width)
    }

    /// An insertion node.
    pub fn ins(ins: Ins) -> Node {
        Node::Ins(Box::new(ins))
    }

    /// A discretionary break.
    pub fn disc(pre: Vec<Node>, post: Vec<Node>, replace: Vec<Node>) -> Node {
        let replace_count = u32::try_from(replace.len()).unwrap_or(u32::MAX);
        Node::Discretionary(Box::new(Discretionary {
            pre,
            post,
            replace,
            replace_count,
            penalty: None,
        }))
    }

    /// A discretionary whose replacement material has already been moved to
    /// the following siblings; `replace_count` is what TeX records on the
    /// node itself.
    #[must_use]
    pub fn disc_with_count(pre: Vec<Node>, post: Vec<Node>, replace_count: u32) -> Node {
        Node::Discretionary(Box::new(Discretionary {
            pre,
            post,
            replace: Vec::new(),
            replace_count,
            penalty: None,
        }))
    }

    /// A discretionary with a fixed penalty (LuaTeX's explicit and automatic
    /// discretionary nodes).
    #[must_use]
    pub fn disc_penalized(
        pre: Vec<Node>,
        post: Vec<Node>,
        replace: Vec<Node>,
        penalty: i32,
    ) -> Node {
        let replace_count = u32::try_from(replace.len()).unwrap_or(u32::MAX);
        Node::Discretionary(Box::new(Discretionary {
            pre,
            post,
            replace,
            replace_count,
            penalty: Some(penalty),
        }))
    }

    /// A leaders node.
    pub fn leaders(kind: LeaderKind, glue: Glue, leader: Node) -> Node {
        Node::Leaders(Box::new(Leaders {
            kind,
            glue,
            leader: Box::new(leader),
        }))
    }

    /// A \special carrying the given bytes.
    pub fn special(text: Vec<u8>) -> Node {
        Node::Special(Box::new(Special { text }))
    }

    /// A deferred \write whatsit.
    #[cfg(feature = "tex-whatsits")]
    #[must_use]
    pub fn write(stream: i32, tokens: Vec<prelum_input::Token>) -> Node {
        Node::Write(Box::new(Write { stream, tokens }))
    }

    /// A deferred \write whatsit with no token payload.
    #[cfg(not(feature = "tex-whatsits"))]
    #[must_use]
    pub fn write(stream: i32) -> Node {
        Node::Write(Box::new(Write { stream }))
    }

    /// A mark node of class 0.
    #[cfg(feature = "tex-whatsits")]
    pub fn mark(text: Vec<prelum_input::Token>) -> Node {
        Node::Mark(Box::new(Mark { class: 0, text }))
    }

    /// A mark node of class 0 with no token payload.
    #[cfg(not(feature = "tex-whatsits"))]
    pub fn mark() -> Node {
        Node::Mark(Box::new(Mark { class: 0 }))
    }

    /// `\marks<n>{...}` (etex.ch): a mark that belongs to class `n`.
    #[cfg(feature = "tex-whatsits")]
    pub fn mark_class(class: u16, text: Vec<prelum_input::Token>) -> Node {
        Node::Mark(Box::new(Mark { class, text }))
    }

    /// `\marks<n>{...}` (etex.ch) with no token payload.
    #[cfg(not(feature = "tex-whatsits"))]
    pub fn mark_class(class: u16) -> Node {
        Node::Mark(Box::new(Mark { class }))
    }

    /// A penalty node.
    pub const fn penalty(value: i32) -> Node {
        Node::Penalty(value)
    }
}

/// The four stretch and four shrink totals of a list, with the running
/// dimensions packing needs.
struct Totals {
    width: i64,
    height: i64,
    depth: i64,
    stretch: [i64; 4],
    shrink: [i64; 4],
}

impl Totals {
    fn new() -> Totals {
        Totals {
            width: 0,
            height: 0,
            depth: 0,
            stretch: [0; 4],
            shrink: [0; 4],
        }
    }

    /// Fold another list's totals into these, for the third list of a
    /// discretionary, which stands where the node does.
    fn merge(&mut self, other: Totals) {
        self.width += other.width;
        self.height = self.height.max(other.height);
        self.depth = self.depth.max(other.depth);
        for i in 0..4 {
            self.stretch[i] += other.stretch[i];
            self.shrink[i] += other.shrink[i];
        }
    }

    /// Walk a horizontal list: widths add up, heights and depths are the ink
    /// extents, and glue contributes to the totals (tex.web:12975).
    fn of_hlist(list: &[Node]) -> Totals {
        let mut t = Totals::new();
        for node in list {
            let dims = node.dims();
            t.width += dims.width as i64;
            let s = node.shift() as i64;
            t.height = t.height.max(dims.height as i64 - s);
            t.depth = t.depth.max(dims.depth as i64 + s);
            match node {
                // A discretionary is set as its third list when no break is
                // taken there, and TeX keeps that list inline after the node
                // (tex.web:21444), so it is part of the box's size.
                Node::Discretionary(d) => t.merge(Totals::of_hlist(&d.replace)),
                Node::Glue(g) => t.add_glue(g),
                // The pattern's own box counts toward the height and depth
                // (tex.web:13023).
                Node::Leaders(l) => {
                    t.add_glue(&l.glue);
                    let dims = l.leader.dims();
                    t.height = t.height.max(dims.height as i64);
                    t.depth = t.depth.max(dims.depth as i64);
                }
                _ => {}
            }
        }
        t
    }

    /// Walk a vertical list: each box contributes its height plus the depth of
    /// what came before it, and the last depth is left in `depth`
    /// (tex.web:13205).
    fn of_vlist(list: &[Node]) -> Totals {
        let mut t = Totals::new();
        for node in list {
            match node {
                Node::HList(_) | Node::VList(_) | Node::Rule(_) => {
                    let dims = node.dims();
                    t.height += t.depth + dims.height as i64;
                    t.depth = dims.depth as i64;
                    t.width = t.width.max(dims.width as i64 + node.shift() as i64);
                }
                Node::Glue(g) => {
                    t.height += t.depth + g.width as i64;
                    t.depth = 0;
                    t.add_glue(g);
                }
                Node::Leaders(l) => {
                    t.height += t.depth + l.glue.width as i64;
                    t.depth = 0;
                    // The pattern's width counts toward the box's width
                    // (tex.web:13216).
                    t.width = t.width.max(l.leader.dims().width as i64);
                    t.add_glue(&l.glue);
                }
                Node::Kern(w) => {
                    t.height += t.depth + *w as i64;
                    t.depth = 0;
                }
                _ => {}
            }
        }
        t
    }

    fn add_glue(&mut self, g: &Glue) {
        self.stretch[g.stretch_order.index()] += g.stretch as i64;
        self.shrink[g.shrink_order.index()] += g.shrink as i64;
    }
}

/// Where a vertical list breaks (vert_break, tex.web:18914).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Split {
    /// The index of the node that starts the remainder.
    pub at: usize,
    /// The natural height plus depth of the material before the break.
    pub height: Scaled,
    /// Glue nodes met with an infinite shrink order; TeX makes them finite
    /// and reports the shrinkage (tex.web:19020).
    pub infinite_shrink: Vec<usize>,
}

/// `vert_break` (tex.web:18914): the best place to break a vertical list so
/// as to get a box of height `height` with maximum depth `max_depth`.
///
/// A glue is a legal breakpoint when the node before it is a box or an
/// explicit kern, and a kern is one when a glue follows it; a penalty is one
/// wherever it appears.  Each breakpoint is costed by the badness of the
/// height so far plus the penalty, and the cheapest wins, a later break
/// preferred at equal cost.  The end of the list is a breakpoint that ejects,
/// so a list always breaks somewhere — at the end when nothing fits.
///
/// The height returned is `cur_height + prev_dp` at the break, which is the
/// natural size of the box the break would make; the page builder needs it to
/// know how much room the split-off material takes.
#[must_use]
pub fn vert_break(list: &[Node], height: Scaled, max_depth: Scaled) -> Split {
    /// A break that cannot be taken (awful_bad).
    const AWFUL_BAD: i64 = 1_073_741_823;
    /// \pagebreak's penalty (eject_penalty).
    const EJECT_PENALTY: i64 = -10_000;
    /// A penalty this large makes the node no breakpoint (inf_penalty).
    const INF_PENALTY: i64 = 10_000;
    /// More than inf_bad, but less than awful_bad (deplorable).
    const DEPLORABLE: i64 = 100_000;

    let h = i64::from(height);
    let d = i64::from(max_depth);
    let mut cur = 0i64;
    let mut prev_dp = 0i64;
    let mut stretch = [0i64; 4];
    let mut shrink = 0i64;
    let mut least = AWFUL_BAD;
    let mut best = Split {
        at: list.len(),
        height: 0,
        infinite_shrink: Vec::new(),
    };
    let mut infinite_shrink = Vec::new();

    let mut i = 0;
    loop {
        // The penalty at this node, or nothing when it is not a breakpoint.
        let mut penalty: Option<i64> = None;
        let mut measure = false;
        if i == list.len() {
            penalty = Some(EJECT_PENALTY);
        } else {
            match &list[i] {
                Node::HList(_) | Node::VList(_) | Node::Rule(_) => {
                    let dims = list[i].dims();
                    cur += prev_dp + i64::from(dims.height);
                    prev_dp = i64::from(dims.depth);
                }
                Node::Glue(_) => {
                    if i > 0 && precedes_break(list, i) {
                        penalty = Some(0);
                    }
                    measure = true;
                }
                Node::Kern(_) => {
                    // A kern is a breakpoint when a glue follows it, or when
                    // it is the last node, which TeX treats as followed by a
                    // penalty (tex.web:18973).
                    if matches!(list.get(i + 1), Some(Node::Glue(_))) {
                        penalty = Some(0);
                    }
                    measure = true;
                }
                Node::Penalty(p) => penalty = Some(i64::from(*p)),
                // Marks and insertions take no part in the measurement.
                _ => {}
            }
        }

        if let Some(pi) = penalty {
            if pi < INF_PENALTY {
                let b = if cur < h {
                    if stretch[1] != 0 || stretch[2] != 0 || stretch[3] != 0 {
                        0
                    } else {
                        i64::from(badness(h - cur, stretch[0]))
                    }
                } else if cur - h > shrink {
                    AWFUL_BAD
                } else {
                    i64::from(badness(cur - h, shrink))
                };
                let cost = if b < AWFUL_BAD {
                    if pi <= EJECT_PENALTY {
                        pi
                    } else if b < i64::from(INF_BAD) {
                        b + pi
                    } else {
                        DEPLORABLE
                    }
                } else {
                    b
                };
                if cost <= least {
                    least = cost;
                    best = Split {
                        at: i,
                        height: clamp(cur + prev_dp),
                        infinite_shrink: infinite_shrink.clone(),
                    };
                }
                if cost == AWFUL_BAD || pi <= EJECT_PENALTY {
                    best.infinite_shrink = infinite_shrink;
                    return best;
                }
            }
        }

        if measure {
            match &list[i] {
                Node::Glue(g) => {
                    if g.shrink_order != Order::Normal && g.shrink != 0 {
                        infinite_shrink.push(i);
                    }
                    stretch[g.stretch_order.index()] += i64::from(g.stretch);
                    shrink += i64::from(g.shrink);
                    cur += prev_dp + i64::from(g.width);
                }
                Node::Kern(w) => cur += prev_dp + i64::from(*w),
                _ => {}
            }
            prev_dp = 0;
        }
        // A negative \splitmaxdepth has to be honoured too, so the clamp is
        // applied even after a glue (tex.web:18959).
        if prev_dp > d {
            cur += prev_dp - d;
            prev_dp = d;
        }
        if i == list.len() {
            best.infinite_shrink = infinite_shrink;
            return best;
        }
        i += 1;
    }
}

/// The node type numbers of tex.web (hlist_node through unset_node).
///
/// TeX decides what may precede a break by comparing a node's type with
/// `math_node` (9), so the numbers themselves are the rule and not an
/// arbitrary label (tex.web:3109).
fn type_code(node: &Node) -> u8 {
    match node {
        Node::HList(_) => 0,
        Node::VList(_) => 1,
        Node::Rule(_) => 2,
        Node::Ins(_) => 3,
        Node::Mark(_) => 4,
        Node::Adjust(_) => 5,
        Node::Ligature(_) => 6,
        Node::Discretionary(_) => 7,
        Node::Special(_) | Node::Write(_) | Node::SavePos | Node::Tag(_) => 8,
        // e-TeX makes a direction directive a `math_node` with an LR subtype
        // (etex.ch:3880), so it has the math number here: a glue after it is
        // not a legal breakpoint, which is what the line breaker reads.
        Node::Math(_) | Node::Dir(_) => 9,
        Node::Glue(_) | Node::Leaders(_) => 10,
        Node::Kern(_) => 11,
        Node::Penalty(_) => 12,
        // A character never reaches a vertical list, so it can be given the
        // type that no break may follow.
        Node::Glyph(_) | Node::Word(_) => 13,
    }
}

/// `precedes_break` (tex.web:3109): a glue is a legal breakpoint only when
/// the node before it has a type below `math_node`.  Boxes, rules,
/// insertions, marks, whatsits and the rest qualify; glue, kerns and
/// penalties do not, so two glues in a row give one breakpoint, not two.
fn precedes_break(list: &[Node], i: usize) -> bool {
    list[..i]
        .iter()
        .rev()
        .find(|node| !matches!(node, Node::Tag(_)))
        .is_some_and(|node| type_code(node) < 9)
}

/// `prune_page_top` (tex.web:18869): the material after a vertical break.
///
/// The glue, kerns and penalties at the top of the remainder are dropped,
/// because they separated material that is no longer above them, and
/// `split_top` is put before the first box, shortened by the box's height
/// so that the two together are as tall as the glue.  Marks and insertions
/// are kept, and so is anything the engine does not recognise.
#[must_use]
pub fn prune_page_top(list: Vec<Node>, split_top: Glue) -> Vec<Node> {
    prune_page_top_saving(list, split_top).0
}

/// `prune_page_top` that hands back what it removed, for e-TeX's
/// `\savingvdiscards` and `\splitdiscards` (etex.ch:2156, 2164).
///
/// The removed nodes come back in list order, as TeX links them into
/// `split_disc`; the pruned list is the first half of the pair.
#[must_use]
pub fn prune_page_top_saving(list: Vec<Node>, split_top: Glue) -> (Vec<Node>, Vec<Node>) {
    let mut out: Vec<Node> = Vec::with_capacity(list.len());
    let mut removed: Vec<Node> = Vec::new();
    let mut rest = list.into_iter();
    for node in rest.by_ref() {
        match node {
            Node::HList(_) | Node::VList(_) | Node::Rule(_) => {
                let height = node.dims().height;
                let width = if split_top.width > height {
                    split_top.width - height
                } else {
                    0
                };
                out.push(Node::glue(Glue {
                    width,
                    ..split_top.named(b"splittopskip")
                }));
                out.push(node);
                out.extend(rest);
                return (out, removed);
            }
            Node::Glue(_) | Node::Kern(_) | Node::Penalty(_) => removed.push(node),
            other => out.push(other),
        }
    }
    (out, removed)
}

/// The glue setting for an excess of `excess` over the natural size, given
/// the four stretch and four shrink totals (tex.web:13052).
///
/// Stretching and shrinking both pick the highest order of infinity present
/// (filll first, normal last; tex.web:13060,13126).  The ratio is the excess
/// over the total of the chosen order.  It is signed: a total stretch that is negative,
/// as `plus -1bp` gives, makes the ratio negative and the glue moves the
/// other way, which is how `\hbox spread2pt{\hskip0pt plus-1bp}` reaches its
/// target (tex.web:13048).  When there is no glue of the chosen order the
/// setting is
/// [GlueSetting::NORMAL], because there is nothing to adjust.  When a box is
/// overfull and only normal shrink is present, the ratio is one: the glue
/// shrinks by its full amount and the box stays overfull.
pub fn setting(excess: i64, stretch: [i64; 4], shrink: [i64; 4]) -> GlueSetting {
    if excess == 0 {
        return GlueSetting::NORMAL;
    }
    if excess > 0 {
        let order = Order::ALL
            .iter()
            .rev()
            .copied()
            .find(|o| stretch[o.index()] != 0)
            .unwrap_or(Order::Normal);
        let total = stretch[order.index()];
        if total == 0 {
            return GlueSetting::NORMAL;
        }
        GlueSetting {
            sign: Sign::Stretching,
            order,
            ratio: Ratio::new(excess, total),
        }
    } else {
        let order = Order::ALL
            .iter()
            .rev()
            .copied()
            .find(|o| shrink[o.index()] != 0)
            .unwrap_or(Order::Normal);
        let total = shrink[order.index()];
        if total == 0 {
            return GlueSetting::NORMAL;
        }
        // An overfull box shrinks its normal glue by its full amount and no
        // more (tex.web:13110); a higher order of shrink is not capped.
        if order == Order::Normal && -excess > total {
            return GlueSetting {
                sign: Sign::Shrinking,
                order,
                ratio: Ratio::ONE,
            };
        }
        GlueSetting {
            sign: Sign::Shrinking,
            order,
            ratio: Ratio::new(-excess, total),
        }
    }
}

/// A horizontal box: a list of nodes, the dimensions hpack gave it, the shift
/// the list builder may set later, and the glue setting.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct HList {
    /// The contents.
    pub list: Vec<Node>,
    /// The packed dimensions.
    pub dims: Dimensions,
    /// The shift: positive moves the ink down, it does not change the
    /// advance (tex.web:21035, where `\raise` stores a negative one).
    pub shift: Scaled,
    /// How the glue is adjusted when the box is rendered.
    pub setting: GlueSetting,
}

/// The totals `hpack` works with, exposed so the paragraph builder can make
/// TeX's overfull/underfull decision and name the amount (tex.web:12912).
#[derive(Clone, Copy, Debug)]
pub struct HListTotals {
    /// The natural width, before any glue setting.
    pub width: i64,
    /// Stretch by order: normal, fil, fill, filll.
    pub stretch: [i64; 4],
    /// Shrink by order.
    pub shrink: [i64; 4],
}

/// The totals of a horizontal list, as `hpack` computes them.
#[must_use]
pub fn hlist_totals(list: &[Node]) -> HListTotals {
    let totals = Totals::of_hlist(list);
    HListTotals {
        width: totals.width,
        stretch: totals.stretch,
        shrink: totals.shrink,
    }
}

/// The totals of a vertical list, as `vpackage` computes them, exposed for
/// the interpreter's underfull/overfull vertical box report.
#[derive(Clone, Copy, Debug)]
pub struct VListTotals {
    /// Natural width before clamping.
    pub width: i64,
    /// Height before the last depth and `\maxdepth` are folded in.
    pub height: i64,
    /// Depth of the final box or glue.
    pub depth: i64,
    /// Stretch by order: normal, fil, fill, filll.
    pub stretch: [i64; 4],
    /// Shrink by order.
    pub shrink: [i64; 4],
}

/// The totals of a vertical list, as `vpackage` computes them.
#[must_use]
pub fn vlist_totals(list: &[Node]) -> VListTotals {
    let totals = Totals::of_vlist(list);
    VListTotals {
        width: totals.width,
        height: totals.height,
        depth: totals.depth,
        stretch: totals.stretch,
        shrink: totals.shrink,
    }
}

impl HList {
    /// The natural size of a horizontal list: the sum of the widths, the
    /// tallest ink above the baseline and the deepest ink below it.
    pub fn natural(list: &[Node]) -> Dimensions {
        let t = Totals::of_hlist(list);
        Dimensions::new(clamp(t.width), clamp(t.height), clamp(t.depth))
    }

    /// Pack a horizontal list (hpack, tex.web:12912).
    pub fn packed(list: Vec<Node>, target: Target) -> HList {
        Self::packed_with(list, target, Overfull::default())
    }

    /// Pack a horizontal list, marking it when it is overfull beyond
    /// `\hfuzz`: TeX appends a rule of the `\overfullrule` width to the end
    /// of the list (tex.web:13132).
    ///
    /// The rule joins the list after the dimensions are fixed, so it sticks
    /// out of the box instead of widening it, and its height and depth stay
    /// running until a renderer resolves them against the box.
    pub fn packed_with(list: Vec<Node>, target: Target, overfull: Overfull) -> HList {
        Self::pack(list, None, target, overfull)
    }

    /// Pack a horizontal list the way `post_line_break` does (tex.web:17435):
    /// the insertion, mark and adjustment nodes that a paragraph line holds
    /// are moved out of the line and returned, in list order, so the caller
    /// can append them to the vertical list right after the box
    /// (tex.web:17415).
    ///
    /// A `\\vadjust` becomes a `Node::Adjust` in the line and its material
    /// is what comes out; an insertion or a mark comes out whole.
    pub fn packed_detaching(
        list: Vec<Node>,
        target: Target,
        overfull: Overfull,
    ) -> (HList, Vec<Node>) {
        let mut hoisted = Vec::new();
        let h = Self::pack(list, Some(&mut hoisted), target, overfull);
        (h, hoisted)
    }

    fn pack(
        mut list: Vec<Node>,
        mut hoisted: Option<&mut Vec<Node>>,
        target: Target,
        overfull: Overfull,
    ) -> HList {
        if let Some(out) = hoisted.as_mut() {
            let mut kept = Vec::with_capacity(list.len());
            for node in list {
                match node {
                    Node::Adjust(inner) => out.extend(inner),
                    Node::Ins(_) | Node::Mark(_) => out.push(node),
                    other => kept.push(other),
                }
            }
            list = kept;
        }
        let t = Totals::of_hlist(&list);
        let width = match target {
            Target::Natural => clamp(t.width),
            Target::To(w) => w,
            Target::Spread(w) => clamp(t.width + w as i64),
        };
        let dims = Dimensions::new(width, clamp(t.height), clamp(t.depth));
        let setting = setting(width as i64 - t.width, t.stretch, t.shrink);
        // The excess the box cannot shrink away, which is what the rule
        // measures; a fil or fill shrink is never overfull, so the chosen
        // order has to be the normal one.
        let shortfall = t.width - i64::from(width);
        let normal_shrink = t.shrink[Order::Normal.index()];
        let infinite = t.shrink[Order::Fil.index()] != 0
            || t.shrink[Order::Fill.index()] != 0
            || t.shrink[Order::Filll.index()] != 0;
        if overfull.rule > 0
            && !infinite
            && !list.is_empty()
            && shortfall - normal_shrink > i64::from(overfull.fuzz)
        {
            list.push(Node::Rule(Rule {
                dims: Dimensions::new(overfull.rule, NULL_DIMEN, NULL_DIMEN),
                empty: false,
            }));
        }
        HList {
            setting,
            list,
            dims,
            shift: 0,
        }
    }
}

/// The two parameters that decide whether hpack marks an overfull box:
/// `\overfullrule`'s width and the `\hfuzz` that hides a small excess
/// (tex.web:13132).  Both zero, which is where iniTeX starts, adds nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Overfull {
    /// The width of the rule `\overfullrule` asks for.
    pub rule: Scaled,
    /// The excess `\hfuzz` allows before the rule is added.
    pub fuzz: Scaled,
}

/// A vertical box: a list of nodes, the dimensions vpackage gave it, the
/// shift, and the glue setting.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct VList {
    /// The contents.
    pub list: Vec<Node>,
    /// The packed dimensions.
    pub dims: Dimensions,
    /// The shift: positive moves the ink down.
    pub shift: Scaled,
    /// How the glue is adjusted when the box is rendered.
    pub setting: GlueSetting,
}

impl VList {
    /// The natural size of a vertical list, with the last depth capped by
    /// `max_depth`; the excess moves into the height.
    pub fn natural(list: &[Node], max_depth: Scaled) -> Dimensions {
        let t = Totals::of_vlist(list);
        let depth = t.depth.min(max_depth as i64);
        let height = t.height + t.depth - depth;
        Dimensions::new(clamp(t.width), clamp(height), clamp(depth))
    }

    /// Pack a vertical list (vpackage, tex.web:13161).
    pub fn packed(list: Vec<Node>, target: Target, max_depth: Scaled) -> VList {
        let t = Totals::of_vlist(&list);
        let depth = t.depth.min(max_depth as i64);
        let natural = t.height + t.depth - depth;
        let height = match target {
            Target::Natural => natural,
            Target::To(h) => h as i64,
            Target::Spread(h) => natural + h as i64,
        };
        let dims = Dimensions::new(clamp(t.width), clamp(height), clamp(depth));
        VList {
            setting: setting(height - natural, t.stretch, t.shrink),
            list,
            dims,
            shift: 0,
        }
    }
}
