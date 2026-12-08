//! The panes beside the log: the objects of the open file at the left, the properties of the
//! selected one at the right. A pinned pane stays; another one opens over the log when asked for.

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Order, Rect, Sense, Shape as EShape, Stroke, StrokeKind, Ui};
use pds_core::catalog;
use pds_core::create::Tool;
use pds_core::data::Channel;
use pds_core::outline::{outline, Heading};

use crate::annot::{self, Annot, Dash, Face, Head, Shape, Width};
use crate::create;
use crate::ribbon::{accent, paint_icon, Icon};
use crate::tree::{self, Hit, Row};
use crate::{App, Tab, UNITS_PER_INCH};

/// Below this width there is no room for pinned panes.
pub const NARROW: f32 = 760.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Node {
    File,
    Head(usize),
    Data,
    Section(usize),
    Channel(usize, usize),
    Notes,
}

/// The tree of the open log.
pub struct Objects {
    pub node: Node,
    pub open: HashSet<Node>,
    /// Headings of a log, and the page height they were found at.
    heads: Vec<Heading>,
    of: (PathBuf, f32),
    /// Panes that are open though not pinned: left, right.
    pub fly: [bool; 2],
    /// Widths of the panes.
    width: [f32; 2],
}

impl Default for Objects {
    fn default() -> Objects {
        Objects { node: Node::File, open: [Node::File, Node::Notes].into(), heads: vec![], of: (PathBuf::new(), 0.0), fly: [false; 2], width: [250.0, 320.0] }
    }
}

const NAMES: [&str; 2] = ["Objects", "Properties"];

impl App {
    /// The panes that take room of their own; `show_fly` then shows the others over the log.
    pub fn side_panes(&mut self, ui: &mut Ui) {
        if ui.ctx().content_rect().width() < NARROW {
            // a phone: buttons in reach of the thumb
            egui::Panel::bottom("pane buttons").show(ui, |ui| {
                ui.columns(2, |c| {
                    for (i, ui) in c.iter_mut().enumerate() {
                        let b = egui::Button::new(NAMES[i]).selected(self.objects.fly[i]).min_size(vec2(ui.available_width(), 34.0));
                        if ui.add(b).clicked() {
                            self.objects.fly = std::array::from_fn(|k| k == i && !self.objects.fly[i]);
                        }
                    }
                });
            });
            return;
        }
        for i in 0..2 {
            let side = |id: &'static str| if i == 0 { egui::Panel::left(id) } else { egui::Panel::right(id) };
            if self.settings.pins[i] {
                self.objects.fly[i] = false;
                let r = side(["objects", "properties"][i]).default_size(self.objects.width[i]).size_range(190.0..=620.0).show(ui, |ui| self.pane(ui, i));
                self.objects.width[i] = r.response.rect.width();
            } else {
                // a strip to open it with
                let frame = egui::Frame::NONE.fill(ui.visuals().panel_fill);
                side(["objects strip", "properties strip"][i]).exact_size(24.0).resizable(false).frame(frame).show(ui, |ui| {
                    let r = ui.available_rect_before_wrap();
                    let b = Rect::from_min_size(r.min, vec2(r.width(), 104.0));
                    let resp = ui.allocate_rect(b, Sense::click());
                    let on = self.objects.fly[i];
                    if on || resp.hovered() {
                        ui.painter().rect_filled(b.shrink(2.0), 4.0, accent(ui).gamma_multiply(if on { 0.25 } else { 0.12 }));
                    }
                    let g = ui.painter().layout_no_wrap(NAMES[i].into(), FontId::proportional(12.5), ui.visuals().text_color());
                    let (c, s) = (b.center(), g.size());
                    let color = ui.visuals().text_color();
                    // upwards at the left, downwards at the right
                    let (at, turn) = if i == 0 { (pos2(c.x - s.y / 2.0, c.y + s.x / 2.0), -1.0) } else { (pos2(c.x + s.y / 2.0, c.y - s.x / 2.0), 1.0) };
                    ui.painter().add(EShape::Text(egui::epaint::TextShape::new(at, g, color).with_angle(turn * std::f32::consts::FRAC_PI_2)));
                    if resp.on_hover_text(format!("Show the {} pane", NAMES[i].to_lowercase())).clicked() {
                        self.objects.fly[i] = !on;
                    }
                });
            }
        }
    }

    /// Panes that are open over `room`, until something else there is pressed.
    pub fn show_fly(&mut self, ctx: &egui::Context, room: Rect) {
        let narrow = ctx.content_rect().width() < NARROW;
        if let Some(at) = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.press_origin()).flatten()) {
            // not for presses in the pane itself, or in a list or window that it opened
            if room.contains(at) && ctx.layer_id_at(at).is_none_or(|l| l.order == Order::Background) {
                self.objects.fly = [false; 2];
            }
        }
        for i in 0..2 {
            if !self.objects.fly[i] || !narrow && self.settings.pins[i] {
                continue;
            }
            let w = if narrow { room.width().min(420.0) } else { self.objects.width[i].min(room.width()) };
            let left = if i == 0 { room.left() } else { room.right() - w };
            let r = Rect::from_min_size(pos2(left, room.top()), vec2(w, room.height()));
            egui::Area::new(egui::Id::new(("fly", i))).order(Order::Middle).fixed_pos(r.min).constrain(false).show(ctx, |ui| {
                let v = ui.visuals();
                let frame = egui::Frame::NONE.fill(v.panel_fill).inner_margin(8.0).stroke(v.window_stroke).shadow(v.popup_shadow);
                frame.show(ui, |ui| {
                    ui.set_min_size(r.size() - vec2(18.0, 18.0));
                    ui.set_max_size(r.size() - vec2(18.0, 18.0));
                    self.pane(ui, i);
                });
            });
        }
    }

    fn pane(&mut self, ui: &mut Ui, i: usize) {
        let narrow = ui.ctx().content_rect().width() < NARROW;
        ui.horizontal(|ui| {
            ui.strong(NAMES[i]);
            if self.creating && i == 0 && self.create.as_ref().is_some_and(|c| c.busy()) {
                ui.add(egui::Spinner::new().size(13.0));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 4.0, accent(ui).gamma_multiply(0.15));
                }
                let pinned = self.settings.pins[i];
                let icon = if narrow { Icon::Close } else if pinned { Icon::Pin } else { Icon::Unpinned };
                paint_icon(ui.painter(), r.shrink(4.0), icon, ui.visuals().text_color(), accent(ui), None);
                let tip = if narrow { "Close" } else if pinned { "Unpin: hide this pane at the edge of the window" } else { "Pin: keep this pane open" };
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
                if resp.on_hover_text(tip).clicked() {
                    if narrow {
                        self.objects.fly[i] = false;
                    } else {
                        self.pin(i);
                    }
                }
            });
        });
        ui.separator();
        if i == 0 {
            egui::ScrollArea::vertical().id_salt(("tree", self.creating)).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                if self.creating {
                    if self.create.as_mut().is_some_and(|c| c.tree(ui)) && narrow {
                        self.objects.fly = [false, true];
                    }
                } else {
                    self.tree(ui, narrow);
                }
            });
            return;
        }
        if self.creating {
            let open_log = self.other.doc.is_some();
            if let Some(c) = &mut self.create {
                c.properties(ui, open_log);
            }
            return;
        }
        let id = (self.tab == Tab::Extract, self.selected, self.objects.node);
        egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 8.0);
            match &mut self.extract {
                Some(e) if self.tab == Tab::Extract && self.doc.is_some() && self.no_data.is_none() => e.settings(ui),
                _ => self.properties(ui),
            }
        });
    }

    pub fn pin(&mut self, i: usize) {
        self.settings.pins[i] ^= true;
        self.objects.fly[i] = false;
        self.settings.save();
    }

    // --- the open log -----------------------------------------------------------------------

    fn tree(&mut self, ui: &mut Ui, narrow: bool) {
        let Some(doc) = &self.doc else {
            ui.weak("Open a PDS file to see what it consists of.");
            return;
        };
        let of = (doc.path.clone(), doc.scene.height);
        if self.objects.of != of {
            if self.objects.of.0 != of.0 {
                self.objects.node = Node::File;
                self.objects.open = [Node::File, Node::Notes].into();
            }
            (self.objects.heads, self.objects.of) = (outline(&doc.scene), of);
            if self.objects.heads.is_empty() {
                // only its curves say what is in it
                self.objects.open.extend([Node::Data, Node::Section(0)]);
                self.read_data();
            }
        }
        let Some(doc) = &self.doc else { return };
        // where the top of the view is
        let here = self.objects.heads.iter().rposition(|h| h.y <= self.y0 + 60.0);
        let name = doc.path.file_name().unwrap_or_default().to_string_lossy().to_string();
        let data = self.extract.as_ref().filter(|e| e.path == doc.path);
        let o = &self.objects;
        let mut hits: Vec<(Node, Hit)> = vec![];
        let mut note = None;
        let mut row = |ui: &mut Ui, node: Node, mut r: Row| {
            r.on = self.selected.is_none() && o.node == node;
            hits.extend(tree::show(ui, r).map(|h| (node, h)));
        };
        row(ui, Node::File, Row { open: Some(o.open.contains(&Node::File)), ..Row::new(0, Icon::Log, &name) });
        if o.open.contains(&Node::File) {
            for (i, h) in o.heads.iter().enumerate() {
                let subs = !h.sub && o.heads.get(i + 1).is_some_and(|n| n.sub);
                let parent = (0..=i).rev().find(|&k| !o.heads[k].sub);
                if h.sub && parent.is_some_and(|k| !o.open.contains(&Node::Head(k))) {
                    continue;
                }
                let tool = h.sub && parent.is_some_and(|k| o.heads[k].name == "Tool string");
                let icon = if tool { create::group_icon(&h.name) } else { heading_icon(&h.name) };
                let r = Row { open: subs.then(|| o.open.contains(&Node::Head(i))), note: if here == Some(i) { "•" } else { "" }, tip: "Show this part of the log", ..Row::new(1 + h.sub as usize, icon, &h.name) };
                row(ui, Node::Head(i), r);
            }
            let open = o.open.contains(&Node::Data);
            row(ui, Node::Data, Row { open: Some(open), tip: "The curves and images of the log", ..Row::new(1, Icon::Data, "Data") });
            if open {
                match (data, &self.no_data) {
                    (Some(e), _) => {
                        for (i, s) in e.log.sections.iter().enumerate() {
                            let r = s.range();
                            let note = format!("{:.0} – {:.0} {}", r.0, r.1, s.unit);
                            let node = Node::Section(i);
                            row(ui, node, Row { open: Some(o.open.contains(&node)), note: &note, ..Row::new(2, Icon::Track, &s.name) });
                            if o.open.contains(&node) {
                                for (k, c) in s.channels.iter().enumerate() {
                                                                        row(ui, Node::Channel(i, k), Row { note: &c.unit, tip: &c.desc, ..Row::new(3, channel_icon(c), &c.name) });
                                }
                            }
                        }
                    }
                    (_, Some(_)) => {
                        ui.weak("        This log has no curves.");
                    }
                    _ => {}
                }
            }
            let open = o.open.contains(&Node::Notes);
            let n = doc.annots.len();
            let count = if n == 0 { "none".to_string() } else { n.to_string() };
            row(ui, Node::Notes, Row { open: (n > 0).then_some(open), note: &count, ..Row::new(1, Icon::Callout, "Annotations") });
            if open {
                for (i, a) in doc.annots.iter().enumerate() {
                    let (icon, name) = describe(a);
                    if tree::show(ui, Row { on: self.selected == Some(i), ..Row::new(2, icon, &name) }).is_some() {
                        note = Some(i);
                    }
                }
            }
        }
        let mut go = None;
        if let Some(i) = note {
            self.selected = Some(i);
            let a = self.doc.as_ref().and_then(|d| d.annots.get(i)).cloned();
            go = a.map(|a| a.bounds(&mut self.fonts)[1] - 80.0);
            if narrow {
                self.objects.fly = [false, true];
            }
        }
        for (node, hit) in hits {
            if matches!(hit, Hit::Fold) || node == Node::Data && !self.objects.open.contains(&node) {
                if !self.objects.open.remove(&node) {
                    self.objects.open.insert(node);
                }
                if node == Node::Data {
                    self.read_data();
                }
            }
            if matches!(hit, Hit::Fold) {
                continue;
            }
            (self.objects.node, self.selected) = (node, None);
            go = match node {
                Node::Head(i) => self.objects.heads.get(i).map(|h| h.y - 10.0),
                Node::Section(i) | Node::Channel(i, _) => {
                    if let Some(e) = &mut self.extract {
                        e.show(i);
                    }
                    let y = self.extract.as_ref().and_then(|e| e.log.sections.get(i)).map(|s| s.y.0 - 60.0);
                    // a channel of the part in view needs no move
                    y.filter(|_| matches!(node, Node::Section(_)))
                }
                Node::File => Some(0.0),
                _ => None,
            };
            if narrow {
                self.objects.fly = [false, !matches!(node, Node::Head(_))];
            }
        }
        if let Some(y) = go {
            self.y0 = y.max(0.0);
        }
    }

    fn properties(&mut self, ui: &mut Ui) {
        if self.selected.is_some() {
            return self.annot_ui(ui);
        }
        let data = self.extract.as_ref().filter(|e| self.doc.as_ref().is_some_and(|d| d.path == e.path));
        match self.objects.node {
            Node::Head(i) if self.doc.is_some() => {
                let Some(h) = self.objects.heads.get(i) else { return };
                let same = |k: &&Heading| !k.sub || h.sub;
                let end = self.objects.heads[i + 1..].iter().find(same).map(|k| k.y).unwrap_or(self.page_size().1);
                let (name, r) = (h.name.clone(), (h.y, end));
                ui.heading(&name);
                let parent = (0..i).rev().find(|&k| !self.objects.heads[k].sub);
                if h.sub && parent.is_some_and(|k| self.objects.heads[k].name == "Tool string") {
                    let (kind, text) = catalog::describe(&Tool { name, ..Tool::default() });
                    ui.strong(kind);
                    ui.label(text);
                    ui.add_space(6.0);
                }
                grid(ui, &[
                    ("From", format!("{:.2} in", r.0 / UNITS_PER_INCH)),
                    ("To", format!("{:.2} in", r.1 / UNITS_PER_INCH)),
                    ("Length on paper", format!("{:.2} in", (r.1 - r.0) / UNITS_PER_INCH)),
                ]);
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Save this part…").clicked() {
                        self.open_export(Some(r));
                    }
                    if ui.button("Print this part…").clicked() {
                        self.open_print(Some(r));
                    }
                });
            }
            Node::Data => {
                ui.heading("Data");
                if let Some(e) = data {
                    ui.label(format!("{} sections, {} channels", e.log.sections.len(), e.log.sections.iter().map(|s| s.channels.len()).sum::<usize>()));
                }
                if let Some(e) = &self.no_data {
                    ui.label(e);
                } else if ui.button("Extract this data").clicked() {
                    self.tab = Tab::Extract;
                }
            }
            Node::Section(i) => {
                let Some(s) = data.and_then(|e| e.log.sections.get(i)) else { return };
                let r = s.range();
                ui.heading(&s.name);
                grid(ui, &[
                    ("Range", format!("{:.2} – {:.2} {}", r.0, r.1, s.unit)),
                    ("Sampling", format!("{:.4} {}", s.step(), s.unit)),
                    ("Channels", s.channels.len().to_string()),
                ]);
                ui.add_space(6.0);
                if ui.button("Extract this data").clicked() {
                    self.tab = Tab::Extract;
                }
            }
            Node::Channel(i, k) => {
                let Some((s, c)) = data.and_then(|e| e.log.sections.get(i)).and_then(|s| Some((s, s.channels.get(k)?))) else { return };
                channel_ui(ui, c, &s.unit);
            }
            Node::Notes => {
                ui.heading("Annotations");
                ui.label("Draw on the log with the Annotate tab. Select one here or on the log to change it.");
            }
            _ => self.info_panel(ui),
        }
    }

    /// The selected annotation.
    fn annot_ui(&mut self, ui: &mut Ui) {
        let Some((i, doc)) = self.selected.zip(self.doc.as_mut()) else { return };
        let Some(a) = doc.annots.get_mut(i) else { return };
        let was = a.clone();
        ui.heading(describe(&Annot { shape: blank(&a.shape), style: a.style }).1);
        if let Shape::Text { text, .. } | Shape::Callout { text, .. } = &mut a.shape {
            ui.add(egui::TextEdit::multiline(text).desired_rows(3).desired_width(f32::INFINITY));
        }
        let st = &mut a.style;
        egui::Grid::new("annotation").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            color(ui, "Line", &mut st.pen, "No line");
            color(ui, "Fill", &mut st.fill, "No fill");
            combo(ui, "Width", &mut st.width, &Width::ALL);
            let all: Vec<(Dash, &str)> = Dash::ALL.iter().map(|d| (d.0, d.1)).collect();
            combo(ui, "Style", &mut st.dash, &all);
            if matches!(a.shape, Shape::Line { .. } | Shape::Arrow { .. }) {
                combo(ui, "Arrow head", &mut st.head, &Head::ALL);
            }
            if matches!(a.shape, Shape::Text { .. } | Shape::Callout { .. }) {
                color(ui, "Text", &mut st.text, "Like the line");
                let all: Vec<(Face, &str)> = Face::ALL.iter().map(|f| (f.0, f.1)).collect();
                combo(ui, "Font", &mut st.face, &all);
                ui.label("Size");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut st.size).range(4..=96).suffix(" pt"));
                    ui.checkbox(&mut st.bold, "Bold");
                });
                ui.end_row();
            }
        });
        if *a != was {
            a.fit_box(&mut self.fonts);
            self.style = a.style;
            doc.overlay = doc.annots.iter().flat_map(|a| a.items(&mut self.fonts)).collect();
            self.rendered = None;
        }
        // kept once nothing is being typed or dragged any more
        let busy = ui.ctx().egui_wants_keyboard_input() || ui.input(|i| i.pointer.any_down());
        if doc.annots != doc.last && !busy {
            self.annots_changed();
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("To front").clicked() {
                self.restack(true);
            }
            if ui.button("To back").clicked() {
                self.restack(false);
            }
            if ui.button("Delete").clicked() {
                self.delete_selected();
            }
        });
    }
}

/// The same kind of shape without its text.
fn blank(s: &Shape) -> Shape {
    let mut s = s.clone();
    if let Shape::Text { text, .. } | Shape::Callout { text, .. } = &mut s {
        text.clear();
    }
    s
}

fn describe(a: &Annot) -> (Icon, String) {
    let (icon, kind, text) = match &a.shape {
        Shape::Line { .. } => (Icon::Line, "Line", ""),
        Shape::Arrow { .. } => (Icon::Arrow, "Arrow", ""),
        Shape::Rect { .. } => (Icon::Rect, "Rectangle", ""),
        Shape::Text { text, .. } => (Icon::Text, "Text", text.as_str()),
        Shape::Callout { text, .. } => (Icon::Callout, "Callout", text.as_str()),
    };
    (icon, if text.trim().is_empty() { kind.into() } else { text.split_whitespace().collect::<Vec<_>>().join(" ") })
}

pub fn channel_icon(c: &Channel) -> Icon {
    if c.dim > 1 { Icon::Picture } else if c.sparse { Icon::Dips } else { Icon::Curve }
}

fn heading_icon(name: &str) -> Icon {
    match name {
        "Header" | "Footer" | "Top" => Icon::Header,
        "Tool string" => Icon::Tools,
        "Well sketch" => Icon::Sketch,
        "Remarks" | "Disclaimer" => Icon::Remarks,
        "Parameters" | "Depth summary" | "Job events" | "Calibrations" => Icon::Table,
        n if n.starts_with("Log ") => Icon::Track,
        n if n.contains("Pass") => Icon::Curve,
        _ => Icon::Remarks,
    }
}

fn grid(ui: &mut Ui, rows: &[(&str, String)]) {
    egui::Grid::new("facts").num_columns(2).spacing([14.0, 5.0]).show(ui, |ui| {
        for (k, v) in rows {
            ui.weak(*k);
            ui.label(v);
            ui.end_row();
        }
    });
}

fn combo<T: PartialEq + Copy>(ui: &mut Ui, name: &str, v: &mut T, all: &[(T, &str)]) {
    ui.label(name);
    let now = all.iter().find(|a| a.0 == *v).map(|a| a.1).unwrap_or("");
    egui::ComboBox::from_id_salt(name).selected_text(now).width(150.0).show_ui(ui, |ui| {
        for (x, n) in all {
            ui.selectable_value(v, *x, *n);
        }
    });
    ui.end_row();
}

fn color(ui: &mut Ui, name: &str, v: &mut Option<pds_core::scene::Rgb>, none: &str) {
    ui.label(name);
    let now = annot::COLORS.iter().find(|c| Some(c.1) == *v).map(|c| c.0).unwrap_or(if v.is_none() { none } else { "Other" });
    egui::ComboBox::from_id_salt(name).selected_text(now).width(150.0).show_ui(ui, |ui| {
        ui.selectable_value(v, None, none);
        for (n, c) in annot::COLORS {
            ui.selectable_value(v, Some(c), n);
        }
    });
    ui.end_row();
}

/// What a channel holds: its facts, and for a curve a small plot.
pub fn channel_ui(ui: &mut Ui, c: &Channel, unit: &str) {
    ui.heading(&c.name);
    if !c.desc.is_empty() && c.desc != c.name {
        ui.label(&c.desc);
    }
    let values = || c.data.iter().flat_map(|d| d.1.iter().copied()).filter(|v| v.is_finite());
    let (mut lo, mut hi, mut sum, mut n) = (f32::MAX, f32::MIN, 0.0f64, 0usize);
    for v in values() {
        (lo, hi, sum, n) = (lo.min(v), hi.max(v), sum + v as f64, n + 1);
    }
    let mut rows = vec![("Unit", if c.unit.is_empty() { "–".to_string() } else { c.unit.clone() })];
    if let (Some(a), Some(b)) = (c.data.first(), c.data.last()) {
        rows.push(("Range", format!("{:.2} – {:.2} {unit}", a.0, b.0)));
    }
    rows.push(("Samples", if c.dim > 1 { format!("{} × {}", c.data.len(), c.dim) } else { c.data.len().to_string() }));
    if n > 0 {
        rows.push(("Lowest", format!("{lo}")));
        rows.push(("Highest", format!("{hi}")));
        rows.push(("Average", format!("{:.4}", sum / n as f64)));
    }
    if let Some((a, b, log)) = c.scale {
        rows.push(("Plotted", format!("{a} – {b}{}", if log { ", logarithmic" } else { "" })));
    }
    grid(ui, &rows);
    if c.dim > 1 || c.data.len() < 2 || n == 0 {
        return;
    }
    ui.add_space(8.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().min(320.0), 360.0), Sense::hover());
    let v = ui.visuals();
    let p = ui.painter_at(r);
    p.rect_filled(r, 2.0, v.extreme_bg_color);
    p.rect_stroke(r, 2.0, v.widgets.noninteractive.bg_stroke, StrokeKind::Inside);
    let (a, b, log) = c.scale.filter(|s| s.0 != s.1).unwrap_or((lo as f64, (hi as f64).max(lo as f64 + 1e-9), false));
    let f = |v: f64| if log { v.max(1e-9).log10() } else { v };
    let (d0, d1) = (c.data[0].0, c.data[c.data.len() - 1].0);
    let at = |d: &(f64, Vec<f32>)| {
        let x = (f(*d.1.first()? as f64) - f(a)) / (f(b) - f(a));
        x.is_finite().then(|| pos2(r.left() + r.width() * x.clamp(-0.02, 1.02) as f32, r.top() + r.height() * ((d.0 - d0) / (d1 - d0).max(1e-9)) as f32))
    };
    let step = (c.data.len() / 1500).max(1);
    let st = Stroke::new(1.2, accent(ui));
    let mut run = vec![];
    for d in c.data.iter().step_by(step) {
        match at(d) {
            Some(p) if c.sparse => {
                ui.painter().circle_filled(p, 2.0, st.color);
            }
            Some(p) => run.push(p),
            None => {
                p.add(EShape::line(std::mem::take(&mut run), st));
            }
        }
    }
    p.add(EShape::line(run, st));
    let tag = |at, al, t: String, c: Color32| p.text(at, al, t, FontId::proportional(11.0), c);
    tag(r.left_top() + vec2(4.0, 3.0), Align2::LEFT_TOP, format!("{d0:.1}"), v.weak_text_color());
    tag(r.left_bottom() + vec2(4.0, -3.0), Align2::LEFT_BOTTOM, format!("{d1:.1}"), v.weak_text_color());
}
