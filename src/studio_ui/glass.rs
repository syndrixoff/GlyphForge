//! Frosted glass, soft shadows and the arrival of what opens over the window, all drawn by the
//! Min SDK: its liquid glass blurs what lies below, on the graphics card or without one.

use super::*;
use min_engine::scene::{LiquidGlassSpec, Shadow, SurfaceMaterial};

/// Seconds until something that opened over the window stands still.
pub(super) const ARRIVE: f32 = 0.24;

/// Plain frosted glass: blur and a tint, without the lens effects. Below a blur of about 17 the
/// graphics card mixes in the sharp picture, which then shines through.
fn frost(blur: f32, tint: Color, amount: f32) -> SurfaceMaterial {
    let g = LiquidGlassSpec::new().blur(blur).tint(tint).tint_opacity(amount).refraction(0.0).dispersion(0.0).roughness(0.0).clarity(0.0);
    SurfaceMaterial::LiquidGlass(g.edge_glow(0.0).reflection(0.0).highlight(0.0).shadow(0.0).bevel(2.0).bevel_depth(0.0))
}

impl GlyphForgeApp {
    /// What is open over the whole window; 0 for nothing.
    pub(super) fn overlay_now(&self) -> u8 {
        if self.docs.open {
            1
        } else if self.onboarding.open {
            2
        } else if self.question().is_some() {
            3
        } else if self.shell.palette.is_some() {
            4
        } else if self.panel_open() {
            5
        } else {
            0
        }
    }

    /// How far it has arrived, 0 to 1.
    fn arrived(&self) -> f32 {
        if self.animated { ease_out(self.overlay_anim) } else { 1.0 }
    }

    /// Blurs and dims the window below what is open over it, and gives the element to put it in.
    pub(super) fn build_veil(&self, scene: &mut Scene, root: ElementId, width: f32, height: f32) -> ElementId {
        let what = self.overlay_now();
        if what == 0 {
            return root;
        }
        // The title bar stays clear where it can still be used.
        let top = if what < 4 { 52.0 } else { 0.0 };
        let p = self.arrived();
        let area = Rect::new(0.0, top, width, height - top);
        scene.insert(Some(root), area, Primitive::Surface { radius: 0.0, material: frost(18.0 * p, Color::rgb(6, 8, 12), 0.5 * p), border_color: None, border_width: 0.0 });
        let layer = scene.insert(Some(root), Rect::new(0.0, 0.0, width, height), Primitive::None);
        if p < 1.0 {
            scene.set_transition(layer, Transition::new(TransitionKind::Zoom, p).intensity(0.2));
        }
        layer
    }

    /// Takes the clicks beside a card; what is seen there is the veil.
    pub(super) fn build_scrim(&self, scene: &mut Scene, root: ElementId, area: Rect, tag: u32) {
        let id = scene.insert(Some(root), area, Primitive::Rect { fill: Color::TRANSPARENT, radius: 0.0, border_color: None, border_width: 0.0 });
        scene.set_interactive(id, WidgetTag(tag), false);
    }

    /// A card over the veil, with its shadow.
    pub(super) fn raised(&self, scene: &mut Scene, root: ElementId, r: Rect, radius: f32, th: StudioTheme) -> ElementId {
        let shadow = Shadow::new(Color::rgba(0, 0, 0, 110), 36.0).down(12.0);
        scene.insert(Some(root), shadow.bounds(r), shadow.primitive(radius));
        scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_bg, radius, border_color: Some(th.border_strong), border_width: 1.0 })
    }

    /// A bar or card of frosted glass over the canvas.
    pub(super) fn glass(&self, scene: &mut Scene, root: ElementId, r: Rect, radius: f32, border: Color, th: StudioTheme) -> ElementId {
        let material = frost(18.0, Color { a: 255, ..th.hud_bg }, 0.72);
        scene.insert(Some(root), r, Primitive::Surface { radius, material, border_color: Some(border), border_width: 1.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use min_engine::input::InputAction;

    fn blurred(a: &mut GlyphForgeApp) -> usize {
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        let whole = |i: &&min_engine::scene::RenderItem| i.bounds.w >= 1440.0 && matches!(i.primitive, Primitive::Surface { material: SurfaceMaterial::LiquidGlass(_), .. });
        scene.compile().0.iter().filter(whole).count()
    }

    #[test]
    fn the_window_is_blurred_once_below_what_is_open() {
        let mut a = GlyphForgeApp::new();
        assert_eq!((a.overlay_now(), blurred(&mut a)), (0, 0));
        for tag in [docs_view::TAG_DOCS_OPEN, onboarding::TAG_ONBOARD_OPEN] {
            a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
            assert_eq!(blurred(&mut a), 1);
        }
        a.handle_nav_key("escape");
        assert_eq!(blurred(&mut a), 0);
    }

    #[test]
    fn cards_arrive_and_then_stand_still() {
        let mut a = GlyphForgeApp::new();
        (0..200).for_each(|_| { a.step_animation(0.05, false); });
        a.handle_action(InputAction::Click { tag: WidgetTag(docs_view::TAG_DOCS_OPEN) });
        assert!(a.step_animation(0.016, false) && a.arrived() < 1.0);
        (0..200).for_each(|_| { a.step_animation(0.05, false); });
        assert!(a.arrived() >= 1.0 && !a.step_animation(0.016, false));
        // Without motion they are there at once.
        a.handle_action(InputAction::Click { tag: WidgetTag(onboarding::TAG_ONBOARD_OPEN) });
        a.step_animation(0.016, true);
        assert!(a.arrived() >= 1.0);
    }
}
