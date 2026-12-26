//! Colours, fonts and the few custom widgets the window uses.

use cleaner::engine::human;
use cleaner::review::Item;
use eframe::egui::*;
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(244, 247, 247);
pub const SIDE: Color32 = Color32::from_rgb(226, 234, 234);
pub const INK: Color32 = Color32::from_rgb(24, 40, 46);
pub const MUTED: Color32 = Color32::from_rgb(82, 101, 108);
pub const ACCENT: Color32 = Color32::from_rgb(11, 107, 105);
pub const WARN: Color32 = Color32::from_rgb(150, 82, 10);
const LINE: Color32 = Color32::from_rgb(211, 221, 221);
pub const LINE_STROKE: Stroke = Stroke { width: 1.0, color: LINE };

pub fn apply(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into()).join("Fonts");
    let mut load = |file: &str, key: &str| {
        let Ok(b) = std::fs::read(dir.join(file)) else { return false };
        fonts.font_data.insert(key.into(), Arc::new(FontData::from_owned(b)));
        true
    };
    let (body, semi) = (load("segoeui.ttf", "segoe"), load("seguisb.ttf", "segoe-semi"));
    if body {
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "segoe".into());
    }
    let mut strong = fonts.families[&FontFamily::Proportional].clone();
    if semi {
        strong.insert(0, "segoe-semi".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), strong);
    ctx.set_fonts(fonts);

    ctx.set_theme(Theme::Light);
    ctx.all_styles_mut(|s| {
        s.visuals = Visuals::light();
        s.visuals.override_text_color = Some(INK);
        s.visuals.selection.bg_fill = Color32::from_rgb(190, 222, 220);
        s.visuals.selection.stroke = Stroke::new(1.5, ACCENT);
        s.visuals.hyperlink_color = ACCENT;
        for w in [&mut s.visuals.widgets.inactive, &mut s.visuals.widgets.hovered, &mut s.visuals.widgets.active, &mut s.visuals.widgets.open] {
            w.corner_radius = CornerRadius::same(6);
        }
        s.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(150, 168, 170));
        s.visuals.widgets.inactive.bg_fill = Color32::WHITE;
        s.visuals.widgets.inactive.weak_bg_fill = Color32::WHITE;
        s.visuals.widgets.inactive.fg_stroke = Stroke::new(2.0, ACCENT);
        s.visuals.widgets.hovered.fg_stroke = Stroke::new(2.0, ACCENT);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.icon_width = 18.0;
        for (k, f) in s.text_styles.iter_mut() {
            f.size = match k { TextStyle::Small => 13.0, TextStyle::Heading => 22.0, _ => 14.5 };
        }
    });
}

pub fn bold(t: &str, size: f32) -> RichText {
    RichText::new(t).font(FontId::new(size, FontFamily::Name("bold".into())))
}
pub fn small(t: &str) -> RichText {
    RichText::new(t).size(13.0).color(MUTED)
}

pub fn title(ui: &mut Ui, head: &str, sub: &str) {
    ui.label(bold(head, 24.0));
    ui.label(RichText::new(sub).color(MUTED));
    ui.add_space(12.0);
}

pub fn primary(ui: &mut Ui, on: bool, text: &str) -> Response {
    ui.add_enabled(on, Button::new(bold(text, 14.5).color(Color32::WHITE)).fill(ACCENT).stroke(Stroke::NONE).min_size(vec2(120.0, 34.0)))
}
pub fn secondary(text: &str) -> Button<'_> {
    Button::new(text).min_size(vec2(0.0, 34.0))
}

pub fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new().fill(Color32::WHITE).stroke(LINE_STROKE).corner_radius(8).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(2.0);
}

pub fn note(ui: &mut Ui, ok: bool, text: &str) {
    let (fill, ink) = if ok { (Color32::from_rgb(215, 236, 231), Color32::from_rgb(8, 74, 70)) } else { (Color32::from_rgb(250, 232, 208), Color32::from_rgb(110, 58, 4)) };
    Frame::new().fill(fill).corner_radius(8).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(text).color(ink));
    });
    ui.add_space(4.0);
}

pub fn bar(ui: &mut Ui, frac: f32, w: f32, h: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().rect_filled(r, h / 2.0, Color32::from_rgb(200, 213, 213));
    let mut f = r;
    f.set_width(w * frac.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, h / 2.0, ACCENT);
}

pub fn nav_item(ui: &mut Ui, on: bool, name: &str, size: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    let p = ui.painter();
    if on {
        p.rect_filled(r, 7.0, Color32::WHITE);
    } else if resp.hovered() || resp.has_focus() {
        p.rect_filled(r, 7.0, Color32::from_rgb(214, 225, 225));
    }
    let fam = if on { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
    p.text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, name, FontId::new(14.5, fam), INK);
    p.text(r.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, size, FontId::proportional(12.5), MUTED);
    resp
}

/// One file in a review list. Clicking the row ticks it. Returns true if "Show" was clicked.
pub fn file_row(ui: &mut Ui, item: &Item, on: &mut bool, age: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    if *on {
        ui.painter().rect_filled(r, 5.0, Color32::from_rgb(224, 240, 238));
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 5.0, BG);
    }
    ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, Color32::from_rgb(234, 240, 240)));
    if resp.clicked() {
        *on = !*on;
    }
    let col = |a: f32, b: f32| Rect::from_min_max(pos2(a, r.top() + 4.0), pos2(b, r.bottom() - 4.0));
    let right = r.right();
    ui.put(col(r.left() + 8.0, r.left() + 32.0), Checkbox::without_text(on));
    let mut text = ui.new_child(UiBuilder::new().max_rect(col(r.left() + 40.0, right - 290.0)).layout(Layout::top_down(Align::Min)));
    text.spacing_mut().item_spacing.y = 0.0;
    text.add(Label::new(&item.name).truncate().selectable(false));
    text.add(Label::new(small(&item.hint)).truncate().selectable(false));
    let p = ui.painter();
    p.text(pos2(right - 185.0, r.center().y), Align2::RIGHT_CENTER, age, FontId::proportional(13.0), MUTED);
    p.text(pos2(right - 85.0, r.center().y), Align2::RIGHT_CENTER, human(item.size), FontId::new(14.0, FontFamily::Name("bold".into())), INK);
    let show = ui.put(col(right - 70.0, right - 10.0), Button::new(RichText::new("Show").color(ACCENT)).frame(false));
    ui.advance_cursor_after_rect(r); // `put` moves the cursor to its own, shorter rect.
    show.on_hover_text("Show in File Explorer").clicked()
}
