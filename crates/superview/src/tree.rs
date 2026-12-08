//! Rows of an object tree.

use eframe::egui::{pos2, vec2, Align2, FontId, Rect, Sense, Shape, Stroke, Ui, WidgetInfo, WidgetType};

use crate::ribbon::{accent, paint_icon, Icon};
use crate::theme;

pub struct Row<'a> {
    pub depth: usize,
    pub icon: Icon,
    pub label: &'a str,
    /// Weak text after the label.
    pub note: &'a str,
    pub tip: &'a str,
    /// Whether its objects show; None if it has none.
    pub open: Option<bool>,
    pub on: bool,
    /// Left out of the log.
    pub dim: bool,
    pub warn: bool,
    /// The eye at the right: part of the log or not.
    pub eye: Option<bool>,
}

impl<'a> Row<'a> {
    pub fn new(depth: usize, icon: Icon, label: &'a str) -> Row<'a> {
        Row { depth, icon, label, note: "", tip: "", open: None, on: false, dim: false, warn: false, eye: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// Show or hide its objects.
    Fold,
    Eye,
    Pick,
}

/// Touch needs taller rows than a mouse.
fn height(ui: &Ui) -> f32 {
    if ui.ctx().content_rect().width() < crate::panes::NARROW { 34.0 } else { 23.0 }
}

pub fn show(ui: &mut Ui, row: Row) -> Option<Hit> {
    let h = height(ui);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    if !ui.is_rect_visible(r) {
        return None;
    }
    let (p, v) = (ui.painter_at(r), ui.visuals());
    if row.on {
        p.rect_filled(r, 3.0, v.selection.bg_fill);
    } else if resp.hovered() {
        p.rect_filled(r, 3.0, accent(ui).gamma_multiply(0.12));
    }
    let color = match () {
        _ if row.dim => v.weak_text_color(),
        _ if row.warn => theme::warn(ui),
        _ if row.on => v.selection.stroke.color,
        _ => v.text_color(),
    };
    let x = r.left() + 5.0 + row.depth as f32 * 14.0;
    let mid = r.center().y;
    if let Some(open) = row.open {
        let c = pos2(x + 4.0, mid);
        let tri = if open { [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)] } else { [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)] };
        p.add(Shape::convex_polygon(tri.map(|d| c + d).to_vec(), color.gamma_multiply(0.75), Stroke::NONE));
    }
    paint_icon(&p, Rect::from_center_size(pos2(x + 20.0, mid), vec2(15.0, 15.0)), row.icon, color, if row.dim { color } else { accent(ui) }, None);
    let room = r.right() - x - 34.0 - if row.eye.is_some() { 24.0 } else { 4.0 };
    let mut job = eframe::egui::text::LayoutJob::simple_singleline(row.label.to_string(), FontId::proportional(13.0), color);
    if !row.note.is_empty() {
        job.append(row.note, 7.0, eframe::egui::TextFormat { font_id: FontId::proportional(11.5), color: v.weak_text_color(), ..Default::default() });
    }
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(room.max(20.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    p.galley(pos2(x + 32.0, mid - g.size().y / 2.0), g, color);
    if let Some(on) = row.eye {
        // an eye, crossed out when the section is left out
        let c = pos2(r.right() - 13.0, mid);
        if on {
            if resp.hovered() || row.on {
                p.text(c, Align2::CENTER_CENTER, "👁", FontId::proportional(13.0), color);
            }
        } else {
            p.text(c, Align2::CENTER_CENTER, "👁", FontId::proportional(13.0), color);
            p.line_segment([c + vec2(-6.0, 5.0), c + vec2(6.0, -5.0)], Stroke::new(1.4, color));
        }
    }
    let (name, on) = (row.label.to_string(), row.on);
    resp.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, on, &name));
    let at = resp.interact_pointer_pos().unwrap_or(r.center());
    let tip = if row.tip.is_empty() { resp.clone() } else { resp.clone().on_hover_text_at_pointer(row.tip) };
    if tip.double_clicked() && row.open.is_some() && at.x > x + 12.0 {
        return Some(Hit::Fold);
    }
    if !tip.clicked() {
        return None;
    }
    Some(if row.open.is_some() && at.x < x + 12.0 {
        Hit::Fold
    } else if row.eye.is_some() && at.x > r.right() - 24.0 {
        Hit::Eye
    } else {
        Hit::Pick
    })
}
