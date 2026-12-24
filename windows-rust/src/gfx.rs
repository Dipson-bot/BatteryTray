//! A thin layer over GDI+: enough to draw the strip, the card, the window and the icons.
use std::ptr::{null, null_mut};
use windows::{core::*, Win32::{Graphics::{Gdi::*, GdiPlus::*}, UI::{Shell::SHCreateMemStream, WindowsAndMessaging::HICON}}};

pub use windows::Win32::Graphics::GdiPlus::{DashStyle, DashStyleDash, DashStyleDot, DashStyleSolid, PointF, RectF};

pub type Color = u32; // ARGB
pub const WHITE: Color = 0xFFFF_FFFF;
pub const BLACK: Color = 0xFF00_0000;
pub const fn rgb(r: u32, g: u32, b: u32) -> Color { 0xFF00_0000 | r << 16 | g << 8 | b }
pub const fn gray(v: u32) -> Color { rgb(v, v, v) }
pub const fn alpha(a: u32, c: Color) -> Color { a << 24 | c & 0xFF_FFFF }

pub fn start() {
    let (mut token, input) = (0, GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() });
    unsafe { GdiplusStartup(&mut token, &input, null_mut()); }
}

pub const TEXT: PCWSTR = w!("Segoe UI Variable Text");
pub const DISPLAY: PCWSTR = w!("Segoe UI Variable Display");
pub const ICONS: PCWSTR = w!("Segoe Fluent Icons");

pub struct Font(*mut GpFont);
impl Font {
    pub fn new(name: PCWSTR, px: f32, bold: bool) -> Font {
        unsafe {
            let (mut fam, mut f) = (null_mut(), null_mut());
            // Windows 10 has neither: its own symbol and interface fonts stand in
            for n in [name, if name.0 == ICONS.0 { w!("Segoe MDL2 Assets") } else { w!("Segoe UI") }] {
                if GdipCreateFontFamilyFromName(n, null_mut(), &mut fam) == Ok { break }
            }
            if fam.is_null() { GdipGetGenericFontFamilySansSerif(&mut fam); }
            GdipCreateFont(fam, px, if bold { FontStyleBold.0 } else { FontStyleRegular.0 }, UnitPixel, &mut f);
            GdipDeleteFontFamily(fam);
            Font(f)
        }
    }
    pub fn height(&self) -> f32 {
        let mut h = 0.0;
        unsafe { GdipGetFontHeightGivenDPI(self.0, 96.0, &mut h); }
        h.ceil()
    }
}
impl Drop for Font { fn drop(&mut self) { unsafe { GdipDeleteFont(self.0); } } }

pub struct Bitmap { p: *mut GpBitmap, pub w: i32, pub h: i32 }
impl Bitmap {
    pub fn new(w: i32, h: i32) -> Bitmap {
        let mut p = null_mut();
        unsafe { GdipCreateBitmapFromScan0(w.max(1), h.max(1), 0, 0xE200B, None, &mut p); } // PixelFormat32bppPARGB
        Bitmap { p, w: w.max(1), h: h.max(1) }
    }
    /// The app's picture, for the window's heading.
    pub fn logo() -> Bitmap {
        let mut p = null_mut();
        unsafe { GdipCreateBitmapFromStream(SHCreateMemStream(Some(include_bytes!("../logo.png"))).as_ref(), &mut p); }
        Bitmap { p, w: 0, h: 0 }
    }
    pub fn graphics(&self) -> G {
        let mut g = null_mut();
        unsafe { GdipGetImageGraphicsContext(self.p as _, &mut g); }
        G::wrap(g)
    }
    pub fn hbitmap(&self) -> HBITMAP {
        let mut h = HBITMAP::default();
        unsafe { GdipCreateHBITMAPFromBitmap(self.p, &mut h, 0); }
        h
    }
    pub fn hicon(&self) -> HICON {
        let mut h = HICON::default();
        unsafe { GdipCreateHICONFromBitmap(self.p, &mut h); }
        h
    }
    pub fn save(&self, path: &std::path::Path) -> bool {
        const PNG: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
        unsafe { GdipSaveImageToFile(self.p as _, &HSTRING::from(path.as_os_str()), &PNG, null()) == Ok }
    }
}
impl Drop for Bitmap { fn drop(&mut self) { unsafe { GdipDisposeImage(self.p as _); } } }

pub fn pt(x: f32, y: f32) -> PointF { PointF { X: x, Y: y } }
fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF { RectF { X: x, Y: y, Width: w, Height: h } }

pub struct G { p: *mut GpGraphics, fmt: *mut GpStringFormat }
impl Drop for G { fn drop(&mut self) { unsafe { GdipDeleteStringFormat(self.fmt); GdipDeleteGraphics(self.p); } } }

impl G {
    fn wrap(p: *mut GpGraphics) -> G {
        let (mut generic, mut fmt) = (null_mut(), null_mut());
        unsafe {
            GdipStringFormatGetGenericTypographic(&mut generic); // shared by the process: use a copy
            GdipCloneStringFormat(generic, &mut fmt);
            GdipSetSmoothingMode(p, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(p, TextRenderingHintAntiAliasGridFit);
        }
        G { p, fmt }
    }

    fn brush(c: Color, f: impl FnOnce(*mut GpBrush)) {
        let mut b = null_mut();
        unsafe {
            GdipCreateSolidFill(c, &mut b);
            f(b as _);
            GdipDeleteBrush(b as _);
        }
    }
    fn pen(c: Color, w: f32, dash: DashStyle, f: impl FnOnce(*mut GpPen)) {
        let mut p = null_mut();
        unsafe {
            GdipCreatePen1(c, w, UnitWorld, &mut p);
            GdipSetPenDashStyle(p, dash);
            GdipSetPenLineJoin(p, LineJoinRound);
            f(p);
            GdipDeletePen(p);
        }
    }

    pub fn clear(&self, c: Color) { unsafe { GdipGraphicsClear(self.p, c); } }
    pub fn clip(&self, x: f32, y: f32, w: f32, h: f32) { unsafe { GdipSetClipRect(self.p, x, y, w, h, CombineModeReplace); } }
    pub fn unclip(&self) { unsafe { GdipResetClip(self.p); } }
    pub fn shift(&self, dy: f32) { unsafe { GdipTranslateWorldTransform(self.p, 0.0, dy, MatrixOrderPrepend); } }
    pub fn unshift(&self) { unsafe { GdipResetWorldTransform(self.p); } }
    pub fn image(&self, b: &Bitmap, x: f32, y: f32, w: f32, h: f32) { unsafe { GdipDrawImageRect(self.p, b.p as _, x, y, w, h); } }

    /// The space a text takes; wrapped to a width when one is given.
    pub fn size(&self, s: &str, f: &Font, wrap: Option<f32>) -> (f32, f32) {
        let (s, mut b) = (HSTRING::from(s), RectF::default());
        let fmt = if wrap.is_some() { null_mut() } else { self.fmt };
        unsafe { GdipMeasureString(self.p, &s, s.len() as i32, f.0, &rect(0.0, 0.0, wrap.unwrap_or(10000.0), 999999.0), fmt, &mut b, null_mut(), null_mut()); }
        (b.Width, b.Height)
    }
    pub fn width(&self, s: &str, f: &Font) -> f32 { self.size(s, f, None).0 }
    pub fn text(&self, s: &str, f: &Font, c: Color, x: f32, y: f32) {
        let s = HSTRING::from(s);
        Self::brush(c, |b| unsafe { GdipDrawString(self.p, &s, s.len() as i32, f.0, &rect(x, y, 0.0, 0.0), self.fmt, b); });
    }
    pub fn text_right(&self, s: &str, f: &Font, c: Color, right: f32, y: f32) { self.text(s, f, c, right - self.width(s, f), y) }
    pub fn text_center(&self, s: &str, f: &Font, c: Color, x: f32, y: f32, w: f32, h: f32) {
        let (tw, th) = self.size(s, f, None);
        self.text(s, f, c, x + (w - tw) / 2.0, y + (h - th) / 2.0);
    }
    /// Draws wrapped text and returns its height.
    pub fn paragraph(&self, s: &str, f: &Font, c: Color, x: f32, y: f32, w: f32) -> f32 {
        let h = self.size(s, f, Some(w)).1;
        let s = HSTRING::from(s);
        Self::brush(c, |b| unsafe { GdipDrawString(self.p, &s, s.len() as i32, f.0, &rect(x, y, w, h + 4.0), null(), b); });
        h
    }
    /// The text, cut with "…" when it is wider than max.
    pub fn fit(&self, s: &str, f: &Font, max: f32) -> String {
        if self.width(s, f) <= max { return s.into() }
        let mut s = s.to_string();
        while s.chars().count() > 1 && self.width(&format!("{s}…"), f) > max { s.pop(); }
        format!("{}…", s.trim_end())
    }

    pub fn rect(&self, c: Color, x: f32, y: f32, w: f32, h: f32) { Self::brush(c, |b| unsafe { GdipFillRectangle(self.p, b, x, y, w, h); }) }
    pub fn round(&self, c: Color, x: f32, y: f32, w: f32, h: f32, r: f32) {
        Self::path(x, y, w, h, r, |p| Self::brush(c, |b| unsafe { GdipFillPath(self.p, b, p); }))
    }
    pub fn round_border(&self, c: Color, x: f32, y: f32, w: f32, h: f32, r: f32) {
        Self::path(x, y, w, h, r, |path| Self::pen(c, 1.0, DashStyleSolid, |p| unsafe { GdipDrawPath(self.p, p, path); }))
    }
    fn path(x: f32, y: f32, w: f32, h: f32, r: f32, f: impl FnOnce(*mut GpPath)) {
        let (mut p, d) = (null_mut(), (2.0 * r).min(w).min(h));
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut p);
            for (ax, ay, start) in [(x, y, 180.0), (x + w - d, y, 270.0), (x + w - d, y + h - d, 0.0), (x, y + h - d, 90.0)] {
                GdipAddPathArc(p, ax, ay, d, d, start, 90.0);
            }
            GdipClosePathFigure(p);
            f(p);
            GdipDeletePath(p);
        }
    }
    pub fn line(&self, c: Color, w: f32, dash: DashStyle, a: PointF, b: PointF) {
        Self::pen(c, w, dash, |p| unsafe { GdipDrawLine(self.p, p, a.X, a.Y, b.X, b.Y); })
    }
    pub fn dot(&self, c: Color, x: f32, y: f32, r: f32) { Self::brush(c, |b| unsafe { GdipFillEllipse(self.p, b, x - r, y - r, 2.0 * r, 2.0 * r); }) }
    pub fn ring(&self, c: Color, w: f32, x: f32, y: f32, r: f32) {
        Self::pen(c, w, DashStyleSolid, |p| unsafe { GdipDrawEllipse(self.p, p, x - r, y - r, 2.0 * r, 2.0 * r); })
    }
    /// A line through the points with a fading area under it, down to `bottom`.
    pub fn curve(&self, c: Color, w: f32, pts: &[PointF], top: f32, bottom: f32) {
        let (Some(a), Some(z)) = (pts.first(), pts.last()) else { return };
        let mut area = pts.to_vec();
        area.extend([pt(z.X, bottom), pt(a.X, bottom)]);
        unsafe {
            let mut b = null_mut();
            let r = rect(a.X - 1.0, top, z.X - a.X + 2.0, bottom - top + 1.0);
            GdipCreateLineBrushFromRectWithAngle(&r, alpha(90, c), alpha(0, c), 90.0, false, WrapModeTile, &mut b);
            GdipFillPolygon(self.p, b as _, area.as_ptr(), area.len() as i32, FillModeAlternate);
            GdipDeleteBrush(b as _);
            Self::pen(c, w, DashStyleSolid, |p| { GdipDrawLines(self.p, p, pts.as_ptr(), pts.len() as i32); });
        }
    }
}
