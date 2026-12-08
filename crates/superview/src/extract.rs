//! Extract Data: the log's curves as CSV, PRN, LAS or DLIS.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, Ui};
use pds_core::data::LogData;
use pds_core::datafile::{self, Arrays, DataFormat, Heading, Preview, Request};
use pds_core::{FontLibrary, FontSet};

/// The Extract tab: what the open log holds, and how it will be saved.
pub struct Extract {
    /// The log it was read from.
    pub path: PathBuf,
    pub log: LogData,
    pub req: Request,
    /// Section whose channels, range and step are shown.
    section: usize,
    range: (f64, f64),
    step: f64,
    preview: Option<(Request, Preview)>,
}

/// The data in a PDS file.
pub fn read(path: &Path) -> Result<LogData, String> {
    let bytes = crate::sys::fs::read(path).map_err(|e| e.to_string())?;
    let (data, _) = pds_core::write::split(&bytes);
    let mut fonts = FontLibrary::new(FontSet::Original);
    let (scene, raw) = pds_core::load_raw(&data, &mut fonts).map_err(|e| e.to_string())?;
    let log = pds_core::data::extract(&scene, &raw);
    if log.sections.is_empty() { Err("this log holds no curves, only drawings and text".into()) } else { Ok(log) }
}

/// Write a request's files next to `out`. Returns their names.
pub fn save(log: &LogData, req: &Request, out: &Path) -> Result<Vec<String>, String> {
    let stem = out.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let files = datafile::write(log, req);
    if files.is_empty() {
        return Err("there is no data in that range".into());
    }
    let mut names = vec![];
    for (suffix, data) in files {
        let name = format!("{stem}{suffix}.{}", req.format.ext());
        crate::sys::fs::write(out.with_file_name(&name), data).map_err(|e| format!("{name}: {e}"))?;
        names.push(name);
    }
    Ok(names)
}

/// Formats, what their icons say, and what they are good for.
pub const FORMATS: [(DataFormat, &str, &str); 5] = [
    (DataFormat::Las2, "LAS", "Curves with well information. Read by nearly all well log software."),
    (DataFormat::Las3, "LAS", "Like LAS 2.0, and keeps arrays together."),
    (DataFormat::Dlis, "DLIS", "Binary. Keeps arrays, images and every channel's own sampling."),
    (DataFormat::Csv, "CSV", "Comma separated table for Excel."),
    (DataFormat::Prn, "PRN", "Table in columns of equal width."),
];

/// Well information: key in the log, name.
pub const WELL: [(&str, &str); 9] = [
    ("CN", "Company"),
    ("WN", "Well"),
    ("FN", "Field"),
    ("LOC", "Location"),
    ("PROV", "Province"),
    ("NATI", "Country"),
    ("SRVC", "Service company"),
    ("DATE", "Log date"),
    ("UWID", "Well ID"),
];

/// A line of a settings grid.
fn row(ui: &mut Ui, label: &str, tip: &str, add: impl FnOnce(&mut Ui)) {
    ui.label(label).on_hover_text(tip);
    ui.horizontal(add);
    ui.end_row();
}

fn choice<T: PartialEq + Copy>(ui: &mut Ui, id: &str, value: &mut T, all: &[(T, &str)]) {
    let now = all.iter().find(|a| a.0 == *value).map(|a| a.1).unwrap_or("");
    egui::ComboBox::from_id_salt(id).selected_text(now).width(150.0).show_ui(ui, |ui| {
        for (v, name) in all {
            ui.selectable_value(value, *v, *name);
        }
    });
}

impl Extract {
    /// `last`: the tab as it was with the log before, whose settings stay.
    pub fn new(path: PathBuf, mut log: LogData, last: Option<Extract>) -> Extract {
        // the part with the most data
        let size = |i: &usize| log.sections[*i].channels.iter().map(|c| c.data.len()).sum::<usize>();
        let best = (0..log.sections.len()).max_by_key(size).unwrap_or(0);
        for (k, _) in WELL {
            if !log.info.iter().any(|i| i.0 == k) {
                log.info.push((k.into(), if k == "SRVC" { "Schlumberger".into() } else { String::new() }));
            }
        }
        let mut req = last.map(|l| l.req).unwrap_or_else(|| Request::new(DataFormat::Las2));
        req.section = Some(best);
        req.rename.clear();
        let mut d = Extract { path, log, req, section: best, range: (0.0, 0.0), step: 1.0, preview: None };
        d.pick(best);
        d
    }

    fn pick(&mut self, i: usize) {
        self.section = i;
        (self.range, self.step) = self.full();
        self.req.skip.clear();
    }

    /// Range and step of the section, in the unit asked for.
    fn full(&self) -> ((f64, f64), f64) {
        let s = &self.log.sections[self.section];
        let k = datafile::depth_factor(&s.unit, self.req.unit);
        let r = s.range();
        ((r.0 * k, r.1 * k), s.step() * k)
    }

    /// The request as it stands.
    pub fn request(&self) -> Request {
        let mut r = self.req.clone();
        (r.range, r.step) = (None, None);
        if r.section.is_some() {
            let (range, step) = self.full();
            r.range = (self.range != range).then_some(self.range);
            r.step = (self.step != step).then_some(self.step);
        } else {
            r.skip.clear();
        }
        r
    }

    /// The whole table, tab separated.
    pub fn copy(&self) -> String {
        let mut r = self.request();
        r.section = Some(r.section.unwrap_or(0));
        (r.format, r.sep) = (DataFormat::Csv, '\t');
        datafile::write(&self.log, &r).pop().map(|f| String::from_utf8_lossy(&f.1).into_owned()).unwrap_or_default()
    }

    /// Show a section.
    pub fn show(&mut self, i: usize) {
        if i < self.log.sections.len() && self.req.section != Some(i) {
            self.req.section = Some(i);
            self.pick(i);
        }
    }

    pub fn settings(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            egui::CollapsingHeader::new("Depth").default_open(true).show(ui, |ui| self.depth(ui));
            egui::CollapsingHeader::new("Channels").default_open(true).show(ui, |ui| self.channels(ui));
            egui::CollapsingHeader::new("Values").default_open(true).show(ui, |ui| self.values(ui));
            egui::CollapsingHeader::new("Well information").default_open(false).show(ui, |ui| {
                egui::Grid::new("well").num_columns(2).show(ui, |ui| {
                    for (k, name) in WELL {
                        let Some(i) = self.log.info.iter_mut().find(|i| i.0 == k) else { continue };
                        row(ui, name, "", |ui| {
                            ui.add(egui::TextEdit::singleline(&mut i.1).desired_width(190.0));
                        });
                    }
                });
            });
            ui.add_space(6.0);
            ui.weak("Values are read from the plot: as fine as 1/200 inch across the track.");
        });
    }

    fn depth(&mut self, ui: &mut Ui) {
        let title = |s: &pds_core::data::Section| {
            let r = s.range();
            format!("{}   {:.1} to {:.1} {}", s.name, r.0, r.1, s.unit)
        };
        if self.log.sections.len() > 1 {
            let now = self.req.section.map(|i| title(&self.log.sections[i])).unwrap_or("All sections".into());
            let mut to = None;
            egui::ComboBox::from_id_salt("section").selected_text(now).width(ui.available_width().min(320.0)).truncate().show_ui(ui, |ui| {
                if ui.selectable_label(self.req.section.is_none(), "All sections").clicked() {
                    self.req.section = None;
                }
                for (i, s) in self.log.sections.iter().enumerate() {
                    if ui.selectable_label(self.req.section == Some(i), title(s)).clicked() {
                        to = Some(i);
                    }
                }
            });
            if let Some(i) = to {
                self.req.section = Some(i);
                self.pick(i);
            }
        } else {
            ui.label(title(&self.log.sections[0]));
        }
        let own = self.log.sections[self.section].unit.clone();
        let dlis = self.req.format == DataFormat::Dlis;
        egui::Grid::new("depth").num_columns(2).show(ui, |ui| {
            if own == "m" || own == "ft" {
                row(ui, "Unit", "Depths can be changed to the other unit", |ui| {
                    let was = datafile::depth_factor(&own, self.req.unit);
                    let mut feet = self.req.unit.unwrap_or(&own) == "ft";
                    ui.radio_value(&mut feet, false, "metres");
                    ui.radio_value(&mut feet, true, "feet");
                    self.req.unit = match (feet, own.as_str()) {
                        (true, "m") => Some("ft"),
                        (false, "ft") => Some("m"),
                        _ => None,
                    };
                    let k = datafile::depth_factor(&own, self.req.unit) / was;
                    if k != 1.0 {
                        self.range = (self.range.0 * k, self.range.1 * k);
                        self.step *= k;
                    }
                });
            }
            if self.req.section.is_none() {
                ui.label("");
                ui.label(if dlis { "All sections go into one file." } else { "Each section becomes a file of its own." });
                ui.end_row();
            } else {
                let (full, step) = self.full();
                let unit = format!(" {}", self.req.unit.unwrap_or(&own));
                row(ui, "From", "", |ui| {
                    ui.add(egui::DragValue::new(&mut self.range.0).range(full.0..=full.1).speed(0.5).max_decimals(3).suffix(&unit));
                    ui.label("to");
                    ui.add(egui::DragValue::new(&mut self.range.1).range(full.0..=full.1).speed(0.5).max_decimals(3).suffix(&unit));
                });
                if !dlis {
                    row(ui, "Every", "Distance between rows", |ui| {
                        ui.add(egui::DragValue::new(&mut self.step).range(0.001..=1000.0).speed(0.001).max_decimals(4).suffix(&unit));
                        if (self.range, self.step) != (full, step) && ui.small_button("Reset").clicked() {
                            (self.range, self.step) = (full, step);
                        }
                    });
                }
            }
            if !dlis {
                row(ui, "Order", "", |ui| {
                    ui.radio_value(&mut self.req.reverse, false, "down");
                    ui.radio_value(&mut self.req.reverse, true, "up (deepest first)");
                });
            }
        });
    }

    fn values(&mut self, ui: &mut Ui) {
        egui::Grid::new("values").num_columns(2).show(ui, |ui| {
            if self.req.format != DataFormat::Dlis {
                row(ui, "Between samples", "What a row gets that lies between two samples", |ui| {
                    choice(ui, "near", &mut self.req.nearest, &[(false, "Straight line"), (true, "Nearest sample")]);
                });
                row(ui, "Decimals", "Digits after the point", |ui| {
                    let mut auto = self.req.decimals.is_none();
                    if ui.checkbox(&mut auto, "automatic").changed() {
                        self.req.decimals = (!auto).then_some(4);
                    }
                    if let Some(d) = &mut self.req.decimals {
                        ui.add(egui::DragValue::new(d).range(0..=9));
                    }
                });
                row(ui, "Arrays", "Images, waveforms and distributions", |ui| {
                    choice(ui, "arrays", &mut self.req.arrays, &[(Arrays::All, "A column per value"), (Arrays::Mean, "Their average"), (Arrays::Skip, "Leave out")]);
                });
            }
            if self.req.format == DataFormat::Csv {
                row(ui, "Separator", "", |ui| {
                    choice(ui, "sep", &mut self.req.sep, &[(',', "Comma"), (';', "Semicolon"), ('\t', "Tab"), (' ', "Space")]);
                });
                row(ui, "Heading", "", |ui| {
                    choice(ui, "head", &mut self.req.heading, &[(Heading::Joined, "Name (unit)"), (Heading::Rows, "Names, then units"), (Heading::Names, "Names only"), (Heading::None, "None")]);
                });
            } else {
                row(ui, "Missing values", "Stands where a curve has no value", |ui| {
                    ui.add(egui::DragValue::new(&mut self.req.null).speed(0.0).max_decimals(4));
                });
            }
        });
    }

    fn channels(&mut self, ui: &mut Ui) {
        if self.req.section.is_none() {
            ui.label("All channels of all sections.");
            return;
        }
        let s = &self.log.sections[self.section];
        ui.horizontal(|ui| {
            ui.label(format!("{} of {}", s.channels.iter().filter(|c| !self.req.skip.contains(&c.name)).count(), s.channels.len()));
            if ui.small_button("All").clicked() {
                self.req.skip.clear();
            }
            if ui.small_button("None").clicked() {
                self.req.skip = s.channels.iter().map(|c| c.name.clone()).collect();
            }
            if !self.req.rename.is_empty() && ui.small_button("Own names").clicked() {
                self.req.rename.clear();
            }
        });
        for c in &s.channels {
            ui.horizontal(|ui| {
                let mut on = !self.req.skip.contains(&c.name);
                let tip = match c.scale {
                    Some((a, b, log)) => format!("{}\nPlotted from {a} to {b}{}", c.desc, if log { ", logarithmic" } else { "" }),
                    None => c.desc.clone(),
                };
                if ui.checkbox(&mut on, "").on_hover_text(&tip).changed() {
                    if on {
                        self.req.skip.remove(&c.name);
                    } else {
                        self.req.skip.insert(c.name.clone());
                    }
                }
                let own = (c.name.clone(), c.unit.clone());
                let mut now = self.req.rename.get(&c.name).cloned().unwrap_or(own.clone());
                ui.add_enabled_ui(on, |ui| {
                    ui.add_sized([130.0, 20.0], egui::TextEdit::singleline(&mut now.0)).on_hover_text(&tip);
                    ui.add_sized([64.0, 20.0], egui::TextEdit::singleline(&mut now.1).hint_text("unit"));
                });
                if c.dim > 1 {
                    ui.weak(format!("× {}", c.dim));
                }
                if now == own {
                    self.req.rename.remove(&c.name);
                } else {
                    self.req.rename.insert(c.name.clone(), now);
                }
            });
        }
    }

    pub fn table(&mut self, ui: &mut Ui) {
        let req = self.request();
        if self.preview.as_ref().is_none_or(|p| p.0 != req) {
            self.preview = Preview::new(&self.log, &req).map(|p| (req, p));
        }
        let Some((_, p)) = &self.preview else { return };
        let (w, h, n) = (92.0, 18.0, p.columns());
        ui.horizontal(|ui| {
            ui.strong(format!("{} rows, {} columns", p.rows(), n));
            if self.req.section.is_none() && self.log.sections.len() > 1 {
                ui.weak("(first section)");
            }
        });
        let font = egui::FontId::monospace(12.0);
        let color = ui.visuals().text_color();
        let (head, line) = (ui.visuals().faint_bg_color, ui.visuals().widgets.noninteractive.bg_stroke);
        let back = ui.visuals().panel_fill;
        egui::ScrollArea::both().auto_shrink([false, false]).show_viewport(ui, |ui, view| {
            ui.set_min_size(egui::vec2(n as f32 * w, (p.rows() + 2) as f32 * h + 4.0));
            let o = ui.min_rect().min;
            let paint = ui.painter().clone();
            let cols = (view.min.x / w) as usize..(((view.max.x / w) as usize) + 1).min(n);
            let cell = |x: usize, y: f32, t: &str, c: Color32| {
                let r = egui::Rect::from_min_size(egui::pos2(o.x + x as f32 * w, y), egui::vec2(w - 8.0, h));
                let t = if t.chars().count() > 11 { format!("{}…", t.chars().take(10).collect::<String>()) } else { t.to_string() };
                paint.text(r.right_center(), egui::Align2::RIGHT_CENTER, t, font.clone(), c);
            };
            let first = (view.min.y / h) as usize;
            for r in first..(first + (view.height() / h) as usize + 1).min(p.rows()) {
                let y = o.y + (r + 2) as f32 * h + 4.0;
                if r % 2 == 1 {
                    paint.rect_filled(egui::Rect::from_min_size(egui::pos2(o.x + view.min.x, y), egui::vec2(view.width(), h)), 0.0, head);
                }
                cols.clone().for_each(|c| cell(c, y, &p.cell(r, c), color));
            }
            // the heading stays in sight
            let top = o.y + view.min.y;
            paint.rect_filled(egui::Rect::from_min_size(egui::pos2(o.x + view.min.x, top), egui::vec2(view.width(), 2.0 * h + 2.0)), 0.0, back);
            paint.hline(o.x + view.min.x..=o.x + view.max.x, top + 2.0 * h + 2.0, line);
            for c in cols {
                let (name, unit) = p.head(c);
                cell(c, top, name, color);
                cell(c, top + h, unit, color.gamma_multiply(0.6));
            }
        });
    }
}

/// Command line: in.pds out.ext [section=N] [from=X to=Y] [step=S] [channels=A,B] [las=3]
pub fn command(args: &[String]) -> Result<(), String> {
    let (Some(inp), Some(out)) = (args.first(), args.get(1)) else { return Err("a log and an output file are needed".into()) };
    let opt = |k: &str| args[2..].iter().filter_map(|a| a.split_once('=')).find(|a| a.0 == k).map(|a| a.1);
    let num = |k: &str| opt(k).map(|v| v.parse::<f64>().map_err(|_| format!("not a number: {v}"))).transpose();
    let ext = Path::new(out).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let format = match ext.as_str() {
        "las" if opt("las").is_some_and(|v| v.starts_with('3')) => DataFormat::Las3,
        e => DataFormat::ALL.into_iter().find(|f| f.ext() == e).ok_or(format!("unknown output type .{e}"))?,
    };
    let log = read(Path::new(inp))?;
    let mut req = Request::new(format);
    if let Some(n) = num("section")? {
        let i = n as usize;
        if i < 1 || i > log.sections.len() {
            return Err(format!("the log has sections 1 to {}", log.sections.len()));
        }
        req.section = Some(i - 1);
    }
    req.step = num("step")?;
    if let (None, None) = (num("from")?, num("to")?) {
    } else {
        req.range = Some((num("from")?.unwrap_or(f64::MIN), num("to")?.unwrap_or(f64::MAX)));
    }
    if let Some(list) = opt("channels") {
        let keep: Vec<&str> = list.split(',').collect();
        req.skip = log.sections.iter().flat_map(|s| &s.channels).map(|c| c.name.clone()).filter(|n| !keep.contains(&n.as_str())).collect();
    }
    save(&log, &req, Path::new(out)).map(|n| n.iter().for_each(|n| println!("{n}")))
}
