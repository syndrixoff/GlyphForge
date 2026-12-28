//! Vector stroke icons for the **GlyphForge** chrome, drawn with Min SDK `Line` / `Circle`
//! primitives on a 24-unit grid so they stay crisp at any size and take the theme colour.

use min_engine::scene::{Color, ElementId, Primitive, Rect, Scene};

use crate::studio_ui::ActiveTool;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Contour,
    Pen,
    Stem,
    Sigma,
    Rapid,
    Brush,
    Trowel,
    Cleaner,
    Metrics,
    Kerning,
    Attach,
    Knife,
    SmartCorner,
    InkTrap,
    Measure,
    Autotrace,
    Open,
    Save,
    Sun,
    Moon,
    Minimize,
    Maximize,
    Close,
    Undo,
    Redo,
    Play,
    Search,
    ChevronLeft,
    ChevronRight,
    Export,
    Plus,
    Minus,
    Grid,
    Glyph,
    Layers,
    Type,
    Text,
    Code,
    Eye,
    Magnet,
    Rainbow,
    Palette,
    Features,
    Hint,
    ChevronUp,
    ChevronDown,
    Pencil,
    Ellipse,
    PaintSolid,
    PaintLinear,
    PaintRadial,
    PaintSweep,
    Repeat,
    EyeOff,
    Lock,
    LockOpen,
}

impl Icon {
    pub fn for_tool(tool: ActiveTool) -> Icon {
        match tool {
            ActiveTool::Contour => Icon::Contour,
            ActiveTool::PenPreview => Icon::Pen,
            ActiveTool::StemTool => Icon::Stem,
            ActiveTool::Sigma => Icon::Sigma,
            ActiveTool::Rapid => Icon::Rapid,
            ActiveTool::PowerBrush => Icon::Brush,
            ActiveTool::Trowel => Icon::Trowel,
            ActiveTool::Cleaner => Icon::Cleaner,
            ActiveTool::Metrics => Icon::Metrics,
            ActiveTool::Kerning => Icon::Kerning,
            ActiveTool::Attach => Icon::Attach,
            ActiveTool::Knife => Icon::Knife,
            ActiveTool::SmartCorner => Icon::SmartCorner,
            ActiveTool::InkTrap => Icon::InkTrap,
            ActiveTool::QuickMeasure => Icon::Measure,
            ActiveTool::Autotrace => Icon::Autotrace,
            ActiveTool::Hints => Icon::Hint,
            ActiveTool::Colour => Icon::Palette,
            ActiveTool::Sketch => Icon::Pencil,
            ActiveTool::Rectangle => Icon::Maximize,
            ActiveTool::Ellipse => Icon::Ellipse,
            ActiveTool::Instructions => Icon::Code,
        }
    }
}

/// One drawing instruction on the 24-unit icon grid.
enum Op {
    /// Open polyline through the points.
    Poly(&'static [(f32, f32)]),
    /// Circle outline `(cx, cy, r)`.
    Ring(f32, f32, f32),
    /// Filled dot `(cx, cy, r)`.
    Dot(f32, f32, f32),
    /// Arc `(cx, cy, r, start_deg, sweep_deg)`; 0° points right, angles grow clockwise on screen.
    Arc(f32, f32, f32, f32, f32),
}

fn ops(icon: Icon) -> &'static [Op] {
    use Op::*;
    match icon {
        // Arrow cursor selecting a node
        Icon::Contour => &[Poly(&[(6.0, 3.0), (6.0, 18.0), (10.0, 14.0), (13.0, 20.5), (15.5, 19.3), (12.6, 13.0), (18.0, 13.0), (6.0, 3.0)])],
        // Pen nib
        Icon::Pen => &[
            Poly(&[(12.0, 3.0), (17.0, 12.0), (14.5, 19.0), (9.5, 19.0), (7.0, 12.0), (12.0, 3.0)]),
            Poly(&[(12.0, 3.0), (12.0, 11.0)]),
            Ring(12.0, 13.0, 1.8),
            Poly(&[(8.5, 21.5), (15.5, 21.5)]),
        ],
        // Two stems with a width arrow
        Icon::Stem => &[
            Poly(&[(7.0, 4.0), (7.0, 20.0)]),
            Poly(&[(17.0, 4.0), (17.0, 20.0)]),
            Poly(&[(9.5, 12.0), (14.5, 12.0)]),
            Poly(&[(11.0, 10.0), (9.5, 12.0), (11.0, 14.0)]),
            Poly(&[(13.0, 10.0), (14.5, 12.0), (13.0, 14.0)]),
        ],
        // Curved interpolation path between two masters
        Icon::Sigma => &[
            Arc(12.0, 20.0, 9.5, 200.0, 140.0),
            Dot(4.0, 17.0, 2.0),
            Dot(20.0, 17.0, 2.0),
            Ring(12.0, 10.5, 2.2),
        ],
        // Fast freehand curve
        Icon::Rapid => &[
            Poly(&[(3.0, 16.0), (6.0, 9.0), (9.5, 7.0), (12.0, 11.0), (14.5, 16.0), (18.0, 15.0), (21.0, 8.0)]),
            Dot(3.0, 16.0, 1.6),
            Dot(21.0, 8.0, 1.6),
        ],
        // Brush
        Icon::Brush => &[
            Poly(&[(19.5, 3.5), (10.0, 13.0)]),
            Poly(&[(21.0, 5.0), (11.5, 14.5)]),
            Poly(&[(10.0, 13.0), (11.5, 14.5)]),
            Poly(&[(9.0, 14.0), (5.5, 15.5), (4.0, 20.0), (8.5, 18.5), (10.5, 15.5), (9.0, 14.0)]),
        ],
        // Trowel: smoothing blade
        Icon::Trowel => &[
            Poly(&[(4.0, 20.0), (9.0, 15.0)]),
            Poly(&[(9.0, 15.0), (8.0, 9.0), (19.5, 4.5), (15.0, 16.0), (9.0, 15.0)]),
        ],
        // Eraser
        Icon::Cleaner => &[
            Poly(&[(14.0, 4.0), (20.0, 10.0), (11.0, 19.0), (6.5, 19.0), (4.0, 14.0), (14.0, 4.0)]),
            Poly(&[(9.0, 9.0), (15.0, 15.0)]),
            Poly(&[(6.5, 19.0), (20.0, 19.0)]),
        ],
        // Sidebearing brackets around a stem
        Icon::Metrics => &[
            Poly(&[(4.0, 4.0), (4.0, 20.0)]),
            Poly(&[(20.0, 4.0), (20.0, 20.0)]),
            Poly(&[(9.0, 18.0), (12.0, 6.0), (15.0, 18.0)]),
            Poly(&[(10.2, 14.0), (13.8, 14.0)]),
        ],
        // Two shapes pushed together
        Icon::Kerning => &[
            Poly(&[(3.0, 18.0), (7.0, 6.0), (11.0, 18.0)]),
            Poly(&[(13.0, 6.0), (17.0, 18.0), (21.0, 6.0)]),
            Poly(&[(9.0, 21.5), (15.0, 21.5)]),
            Poly(&[(10.5, 20.0), (9.0, 21.5), (10.5, 23.0)]),
            Poly(&[(13.5, 20.0), (15.0, 21.5), (13.5, 23.0)]),
        ],
        // Anchor
        Icon::Attach => &[
            Ring(12.0, 5.5, 2.3),
            Poly(&[(12.0, 8.0), (12.0, 20.5)]),
            Poly(&[(8.0, 11.5), (16.0, 11.5)]),
            Arc(12.0, 13.0, 7.5, 10.0, 160.0),
        ],
        // Knife blade
        Icon::Knife => &[
            Poly(&[(4.0, 20.0), (8.0, 16.0)]),
            Poly(&[(8.0, 16.0), (19.5, 3.5), (20.5, 9.0), (12.0, 18.0), (8.0, 16.0)]),
            Poly(&[(6.5, 14.5), (9.5, 17.5)]),
        ],
        // Rounded corner
        Icon::SmartCorner => &[
            Poly(&[(4.0, 20.0), (4.0, 12.0)]),
            Arc(12.0, 12.0, 8.0, 180.0, 90.0),
            Poly(&[(12.0, 4.0), (20.0, 4.0)]),
            Dot(4.0, 4.0, 1.5),
        ],
        // Notched corner
        Icon::InkTrap => &[
            Poly(&[(4.0, 20.0), (4.0, 9.0), (7.5, 9.0), (6.0, 6.0), (9.0, 7.5), (9.0, 4.0), (20.0, 4.0)]),
            Poly(&[(20.0, 4.0), (20.0, 20.0), (4.0, 20.0)]),
        ],
        // Ruler
        Icon::Measure => &[
            Poly(&[(3.0, 15.0), (15.0, 3.0), (21.0, 9.0), (9.0, 21.0), (3.0, 15.0)]),
            Poly(&[(7.0, 13.0), (9.0, 15.0)]),
            Poly(&[(10.0, 10.0), (13.0, 13.0)]),
            Poly(&[(13.0, 7.0), (15.0, 9.0)]),
        ],
        // Image frame turning into a contour
        Icon::Autotrace => &[
            Poly(&[(4.0, 4.0), (20.0, 4.0), (20.0, 20.0), (4.0, 20.0), (4.0, 4.0)]),
            Poly(&[(6.5, 17.0), (10.0, 11.0), (13.0, 15.0), (15.5, 12.0), (17.5, 17.0)]),
            Dot(15.5, 8.0, 1.6),
        ],
        // Folder
        Icon::Open => &[
            Poly(&[(3.0, 19.0), (3.0, 5.5), (9.0, 5.5), (11.0, 8.0), (20.0, 8.0), (20.0, 11.0)]),
            Poly(&[(3.0, 19.0), (6.0, 11.0), (22.0, 11.0), (19.0, 19.0), (3.0, 19.0)]),
        ],
        // Floppy disk
        Icon::Save => &[
            Poly(&[(4.0, 4.0), (16.5, 4.0), (20.0, 7.5), (20.0, 20.0), (4.0, 20.0), (4.0, 4.0)]),
            Poly(&[(8.0, 4.0), (8.0, 9.0), (15.0, 9.0), (15.0, 4.0)]),
            Poly(&[(7.5, 20.0), (7.5, 13.5), (16.5, 13.5), (16.5, 20.0)]),
        ],
        Icon::Sun => &[
            Ring(12.0, 12.0, 4.0),
            Poly(&[(12.0, 2.5), (12.0, 5.0)]),
            Poly(&[(12.0, 19.0), (12.0, 21.5)]),
            Poly(&[(2.5, 12.0), (5.0, 12.0)]),
            Poly(&[(19.0, 12.0), (21.5, 12.0)]),
            Poly(&[(5.3, 5.3), (7.1, 7.1)]),
            Poly(&[(16.9, 16.9), (18.7, 18.7)]),
            Poly(&[(5.3, 18.7), (7.1, 16.9)]),
            Poly(&[(16.9, 7.1), (18.7, 5.3)]),
        ],
        Icon::Moon => &[
            Arc(12.0, 12.0, 8.0, 40.0, 250.0),
            Arc(17.5, 8.0, 7.0, 75.0, 130.0),
        ],
        Icon::Ellipse => &[Ring(12.0, 12.0, 7.5)],
        Icon::Minimize => &[Poly(&[(6.0, 12.0), (18.0, 12.0)])],
        Icon::Maximize => &[Poly(&[(6.5, 6.5), (17.5, 6.5), (17.5, 17.5), (6.5, 17.5), (6.5, 6.5)])],
        Icon::Close => &[Poly(&[(7.0, 7.0), (17.0, 17.0)]), Poly(&[(17.0, 7.0), (7.0, 17.0)])],
        Icon::Undo => &[
            Poly(&[(9.0, 5.0), (4.5, 9.5), (9.0, 14.0)]),
            Poly(&[(4.5, 9.5), (14.0, 9.5)]),
            Arc(14.0, 14.5, 5.0, 270.0, 180.0),
            Poly(&[(14.0, 19.5), (9.0, 19.5)]),
        ],
        Icon::Redo => &[
            Poly(&[(15.0, 5.0), (19.5, 9.5), (15.0, 14.0)]),
            Poly(&[(19.5, 9.5), (10.0, 9.5)]),
            Arc(10.0, 14.5, 5.0, 90.0, 180.0),
            Poly(&[(10.0, 19.5), (15.0, 19.5)]),
        ],
        Icon::Play => &[Poly(&[(8.0, 5.0), (19.0, 12.0), (8.0, 19.0), (8.0, 5.0)])],
        Icon::Search => &[Ring(10.5, 10.5, 6.0), Poly(&[(15.0, 15.0), (20.5, 20.5)])],
        Icon::ChevronLeft => &[Poly(&[(14.5, 6.0), (8.5, 12.0), (14.5, 18.0)])],
        Icon::ChevronRight => &[Poly(&[(9.5, 6.0), (15.5, 12.0), (9.5, 18.0)])],
        Icon::Export => &[
            Poly(&[(12.0, 15.0), (12.0, 3.5)]),
            Poly(&[(7.5, 8.0), (12.0, 3.5), (16.5, 8.0)]),
            Poly(&[(4.0, 14.0), (4.0, 20.0), (20.0, 20.0), (20.0, 14.0)]),
        ],
        Icon::Plus => &[Poly(&[(12.0, 5.0), (12.0, 19.0)]), Poly(&[(5.0, 12.0), (19.0, 12.0)])],
        Icon::Minus => &[Poly(&[(5.0, 12.0), (19.0, 12.0)])],
        Icon::Grid => &[
            Poly(&[(4.0, 4.0), (10.5, 4.0), (10.5, 10.5), (4.0, 10.5), (4.0, 4.0)]),
            Poly(&[(13.5, 4.0), (20.0, 4.0), (20.0, 10.5), (13.5, 10.5), (13.5, 4.0)]),
            Poly(&[(4.0, 13.5), (10.5, 13.5), (10.5, 20.0), (4.0, 20.0), (4.0, 13.5)]),
            Poly(&[(13.5, 13.5), (20.0, 13.5), (20.0, 20.0), (13.5, 20.0), (13.5, 13.5)]),
        ],
        Icon::Glyph => &[
            Poly(&[(5.0, 20.0), (12.0, 4.0), (19.0, 20.0)]),
            Poly(&[(7.8, 14.0), (16.2, 14.0)]),
            Dot(12.0, 4.0, 1.7),
            Dot(5.0, 20.0, 1.7),
            Dot(19.0, 20.0, 1.7),
        ],
        Icon::Layers => &[
            Poly(&[(12.0, 3.5), (21.0, 8.5), (12.0, 13.5), (3.0, 8.5), (12.0, 3.5)]),
            Poly(&[(3.0, 12.5), (12.0, 17.5), (21.0, 12.5)]),
            Poly(&[(3.0, 16.5), (12.0, 21.5), (21.0, 16.5)]),
        ],
        Icon::Type => &[
            Poly(&[(3.0, 18.0), (7.0, 6.0), (11.0, 18.0)]),
            Poly(&[(4.6, 14.0), (9.4, 14.0)]),
            Poly(&[(14.0, 6.0), (17.5, 18.0), (21.0, 6.0)]),
        ],
        Icon::Text => &[
            Poly(&[(4.0, 6.0), (20.0, 6.0)]),
            Poly(&[(4.0, 10.5), (20.0, 10.5)]),
            Poly(&[(4.0, 15.0), (20.0, 15.0)]),
            Poly(&[(4.0, 19.5), (13.0, 19.5)]),
        ],
        Icon::Eye => &[
            Poly(&[(2.5, 12.0), (6.0, 7.5), (12.0, 5.5), (18.0, 7.5), (21.5, 12.0), (18.0, 16.5), (12.0, 18.5), (6.0, 16.5), (2.5, 12.0)]),
            Ring(12.0, 12.0, 3.0),
        ],
        Icon::EyeOff => &[
            Poly(&[(2.5, 12.0), (6.0, 7.5), (12.0, 5.5), (18.0, 7.5), (21.5, 12.0), (18.0, 16.5), (12.0, 18.5), (6.0, 16.5), (2.5, 12.0)]),
            Poly(&[(4.0, 20.0), (20.0, 4.0)]),
        ],
        Icon::Lock => &[
            Poly(&[(5.5, 11.0), (18.5, 11.0), (18.5, 20.0), (5.5, 20.0), (5.5, 11.0)]),
            Poly(&[(8.5, 11.0), (8.5, 7.5), (10.0, 5.0), (12.0, 4.0), (14.0, 5.0), (15.5, 7.5), (15.5, 11.0)]),
        ],
        Icon::LockOpen => &[
            Poly(&[(5.5, 11.0), (18.5, 11.0), (18.5, 20.0), (5.5, 20.0), (5.5, 11.0)]),
            Poly(&[(8.5, 11.0), (8.5, 7.5), (10.0, 5.0), (12.0, 4.0), (14.0, 5.0)]),
        ],
        Icon::Magnet => &[
            Poly(&[(6.0, 4.0), (6.0, 13.0)]),
            Poly(&[(18.0, 4.0), (18.0, 13.0)]),
            Arc(12.0, 13.0, 6.0, 0.0, 180.0),
            Poly(&[(10.0, 4.0), (10.0, 13.0)]),
            Poly(&[(14.0, 4.0), (14.0, 13.0)]),
            Arc(12.0, 13.0, 2.0, 0.0, 180.0),
            Poly(&[(6.0, 4.0), (10.0, 4.0)]),
            Poly(&[(14.0, 4.0), (18.0, 4.0)]),
            Poly(&[(6.0, 8.0), (10.0, 8.0)]),
            Poly(&[(14.0, 8.0), (18.0, 8.0)]),
        ],
        Icon::Rainbow => &[
            Arc(12.0, 18.0, 9.0, 180.0, 180.0),
            Arc(12.0, 18.0, 6.0, 180.0, 180.0),
            Arc(12.0, 18.0, 3.0, 180.0, 180.0),
        ],
        Icon::Palette => &[
            Ring(12.0, 12.0, 8.5),
            Dot(8.5, 9.0, 1.4),
            Dot(13.0, 7.5, 1.4),
            Dot(16.5, 11.0, 1.4),
            Ring(13.5, 15.5, 2.0),
        ],
        // A stem between the two lines that hold it
        Icon::Hint => &[
            Poly(&[(3.0, 8.0), (21.0, 8.0)]),
            Poly(&[(3.0, 16.0), (21.0, 16.0)]),
            Poly(&[(12.0, 2.5), (12.0, 6.0)]),
            Poly(&[(10.0, 4.5), (12.0, 6.5), (14.0, 4.5)]),
            Poly(&[(12.0, 21.5), (12.0, 18.0)]),
            Poly(&[(10.0, 19.5), (12.0, 17.5), (14.0, 19.5)]),
        ],
        Icon::ChevronUp => &[Poly(&[(6.0, 15.0), (12.0, 9.0), (18.0, 15.0)])],
        Icon::ChevronDown => &[Poly(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)])],
        Icon::Pencil => &[
            Poly(&[(4.0, 20.0), (5.2, 15.2), (16.2, 4.2), (19.8, 7.8), (8.8, 18.8), (4.0, 20.0)]),
            Poly(&[(13.8, 6.6), (17.4, 10.2)]),
        ],
        Icon::PaintSolid => &[Ring(12.0, 12.0, 8.0), Dot(12.0, 12.0, 5.0)],
        // Lines getting further apart
        Icon::PaintLinear => &[
            Poly(&[(4.0, 5.0), (20.0, 5.0)]),
            Poly(&[(4.0, 8.0), (20.0, 8.0)]),
            Poly(&[(4.0, 12.5), (20.0, 12.5)]),
            Poly(&[(4.0, 19.0), (20.0, 19.0)]),
        ],
        Icon::PaintRadial => &[Ring(12.0, 12.0, 8.5), Ring(12.0, 12.0, 4.8), Dot(12.0, 12.0, 1.8)],
        Icon::PaintSweep => &[Ring(12.0, 12.0, 8.5), Poly(&[(12.0, 12.0), (20.5, 12.0)]), Poly(&[(12.0, 12.0), (16.2, 4.7)]), Poly(&[(12.0, 12.0), (7.8, 4.7)])],
        // The same ramp again and again
        Icon::Repeat => &[Poly(&[(3.0, 17.0), (9.0, 7.0), (9.0, 17.0), (15.0, 7.0), (15.0, 17.0), (21.0, 7.0), (21.0, 17.0)])],
        Icon::Features => &[
            Poly(&[(4.0, 6.0), (4.0, 18.0)]),
            Poly(&[(8.0, 12.0), (20.5, 12.0)]),
            Poly(&[(15.0, 6.5), (20.5, 12.0), (15.0, 17.5)]),
        ],
        Icon::Code => &[
            Poly(&[(8.5, 6.5), (3.0, 12.0), (8.5, 17.5)]),
            Poly(&[(15.5, 6.5), (21.0, 12.0), (15.5, 17.5)]),
            Poly(&[(13.5, 4.5), (10.5, 19.5)]),
        ],
    }
}

fn seg(scene: &mut Scene, parent: ElementId, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, thickness: f32) {
    let bx = x0.min(x1) - thickness;
    let by = y0.min(y1) - thickness;
    let bw = (x1 - x0).abs() + thickness * 2.0 + 1.0;
    let bh = (y1 - y0).abs() + thickness * 2.0 + 1.0;
    scene.insert(
        Some(parent),
        Rect::new(bx, by, bw, bh),
        Primitive::Line { x0: x0 - bx, y0: y0 - by, x1: x1 - bx, y1: y1 - by, color, thickness },
    );
}

/// Draw `icon` centred in `rect`, `size` logical pixels wide, rotated by `rot_deg` about its centre.
pub fn draw_icon_rot(
    scene: &mut Scene,
    parent: ElementId,
    icon: Icon,
    rect: Rect,
    size: f32,
    color: Color,
    stroke: f32,
    rot_deg: f32,
) {
    let k = size / 24.0;
    let ox = rect.x + (rect.w - size) * 0.5;
    let oy = rect.y + (rect.h - size) * 0.5;
    let (sn, cs) = rot_deg.to_radians().sin_cos();
    let map = |x: f32, y: f32| -> (f32, f32) {
        let (dx, dy) = (x - 12.0, y - 12.0);
        (ox + (12.0 + dx * cs - dy * sn) * k, oy + (12.0 + dx * sn + dy * cs) * k)
    };
    for op in ops(icon) {
        match *op {
            Op::Poly(pts) => {
                for w in pts.windows(2) {
                    let (a, b) = (map(w[0].0, w[0].1), map(w[1].0, w[1].1));
                    seg(scene, parent, a.0, a.1, b.0, b.1, color, stroke);
                }
            }
            Op::Ring(cx, cy, r) => {
                let (x, y) = map(cx, cy);
                let rr = r * k;
                scene.insert(
                    Some(parent),
                    Rect::new(x - rr - 2.0, y - rr - 2.0, rr * 2.0 + 4.0, rr * 2.0 + 4.0),
                    Primitive::Circle {
                        cx: rr + 2.0,
                        cy: rr + 2.0,
                        radius: rr,
                        fill: Color::rgba(0, 0, 0, 0),
                        stroke: Some((color, stroke)),
                    },
                );
            }
            Op::Dot(cx, cy, r) => {
                let (x, y) = map(cx, cy);
                let rr = r * k;
                scene.insert(
                    Some(parent),
                    Rect::new(x - rr - 1.0, y - rr - 1.0, rr * 2.0 + 2.0, rr * 2.0 + 2.0),
                    Primitive::Circle { cx: rr + 1.0, cy: rr + 1.0, radius: rr, fill: color, stroke: None },
                );
            }
            Op::Arc(cx, cy, r, start, sweep) => {
                let steps = ((sweep.abs() / 18.0).ceil() as usize).max(3);
                let mut prev: Option<(f32, f32)> = None;
                for i in 0..=steps {
                    let a = (start + sweep * i as f32 / steps as f32).to_radians();
                    let p = map(cx + r * a.cos(), cy + r * a.sin());
                    if let Some(q) = prev {
                        seg(scene, parent, q.0, q.1, p.0, p.1, color, stroke);
                    }
                    prev = Some(p);
                }
            }
        }
    }
}

/// Draw `icon` centred in `rect` at `size` logical pixels.
pub fn draw_icon(scene: &mut Scene, parent: ElementId, icon: Icon, rect: Rect, size: f32, color: Color, stroke: f32) {
    draw_icon_rot(scene, parent, icon, rect, size, color, stroke, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_an_icon_that_draws() {
        let mut scene = Scene::new();
        let root = scene.insert(
            None,
            Rect::new(0.0, 0.0, 64.0, 64.0),
            Primitive::Rect { fill: Color::rgb(0, 0, 0), radius: 0.0, border_color: None, border_width: 0.0 },
        );
        for tool in ActiveTool::ALL {
            let before = scene.compile().0.len();
            draw_icon(&mut scene, root, Icon::for_tool(tool), Rect::new(0.0, 0.0, 48.0, 34.0), 20.0, Color::rgb(255, 255, 255), 1.6);
            assert!(scene.compile().0.len() > before, "{:?} drew nothing", tool);
        }
    }
}
