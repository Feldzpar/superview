//! The Create tab: a new PDS log from data, section by section, on templates.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Color32, DragValue, TextEdit, Ui};
use pds_core::catalog;
use pds_core::compose::{self, Built, PALETTES, PATTERNS};
use pds_core::create::*;
use pds_core::data::{LogData, Section};
use pds_core::scene::{Fill, Item, Rgb, Stroke};
use pds_core::{FontLibrary, FontSet, Scene};

use crate::ribbon::Icon;
use crate::settings::user_file;
use crate::sys::{self, Instant};
use crate::theme::warn;
use crate::tree::{self, Hit, Row};


/// What a chosen file is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Want {
    Data,
    Logo,
    Picture(usize),
    Template,
}

impl Want {
    /// Name and endings for file dialogs.
    pub fn filter(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Want::Data => ("Log data", &["las", "dlis", "csv", "txt", "prn", "asc", "pds"]),
            Want::Logo | Want::Picture(_) => ("Pictures", &["png", "jpg", "jpeg"]),
            Want::Template => ("Superview templates", &["json"]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pick {
    /// The log as a whole.
    Log,
    Well,
    Data,
    Section(usize),
    Channel(usize, usize),
    Part(usize),
    /// A run, tool, pipe or track of a section.
    Item(usize, usize),
    /// Something drawn in a track.
    Trace(usize, usize, usize),
    Note(usize, usize),
}

/// Saving a template.
pub struct Naming {
    name: String,
    group: String,
    whole: bool,
    /// Keep the well information too.
    well: bool,
}

type Job = sys::thread::JoinHandle<(Plan, usize, Built, Result<Scene, String>)>;

pub struct Create {
    pub plan: Plan,
    files: Vec<String>,
    data: Arc<Vec<Section>>,
    /// Counts changes of the data.
    version: usize,
    pick: Pick,
    /// Objects of the tree that show what they hold.
    open: HashSet<Pick>,
    built: Option<(Plan, usize)>,
    /// The plan as it was last seen, and since when.
    seen: (Plan, Instant),
    job: Option<Job>,
    pub pds: Vec<u8>,
    places: Vec<(usize, f32, f32)>,
    notes: Vec<String>,
    past: Vec<Plan>,
    future: Vec<Plan>,
    mine: Vec<Plan>,
    naming: Option<Naming>,
    pub want: Want,
    /// A file is to be chosen for `want`.
    pub choose: bool,
    /// Page coordinate to show.
    pub go: Option<f32>,
    /// Asks the app for a part of the open log (only what is in view?), or with `usize::MAX` for
    /// its data.
    pub cut: Option<(usize, bool)>,
}

impl Create {
    pub fn new() -> Create {
        let read = |n: &str| user_file(n).and_then(|p| sys::fs::read_to_string(p).ok()).unwrap_or_default();
        let plan = Plan::from_json(&read("create.txt")).unwrap_or_else(|_| templates().remove(0));
        Create {
            seen: (plan.clone(), Instant::now()),
            plan,
            files: vec![],
            data: Arc::default(),
            version: 0,
            pick: Pick::Well,
            open: [Pick::Data].into(),
            built: None,
            job: None,
            pds: vec![],
            places: vec![],
            notes: vec![],
            past: vec![],
            future: vec![],
            mine: Plan::list(&read("templates.txt")),
            naming: None,
            want: Want::Data,
            choose: false,
            go: None,
            cut: None,
        }
    }

    /// Name for the new file.
    pub fn name(&self) -> String {
        let n: String = self.plan.get("WN").chars().map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' }).collect();
        if n.trim().is_empty() { "New log".into() } else { n.trim().into() }
    }

    fn ask(&mut self, want: Want) {
        (self.want, self.choose) = (want, true);
    }

    /// Is the built file as the plan says?
    pub fn ready(&self) -> bool {
        self.built.as_ref().is_some_and(|b| b.0 == self.plan && b.1 == self.version)
    }

    /// Keep up with the plan: builds it when it has changed, and gives the new log when it is done.
    pub fn tick(&mut self, ctx: &egui::Context, set: FontSet) -> Option<Result<Scene, String>> {
        if self.seen.0 != self.plan {
            self.seen = (self.plan.clone(), Instant::now());
        }
        let mut out = None;
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            if let Some(Ok((plan, version, built, scene))) = self.job.take().map(|j| j.join()) {
                if let Some((old, _)) = self.built.take() {
                    if old != plan {
                        self.future.clear();
                        self.past.push(old);
                        if self.past.len() > 60 {
                            self.past.remove(0);
                        }
                    }
                }
                if let Some(p) = user_file("create.txt") {
                    let _ = sys::fs::create_dir_all(p.parent().unwrap_or(&p));
                    let _ = sys::fs::write(p, plan.to_json());
                }
                self.built = Some((plan, version));
                (self.pds, self.places, self.notes) = (built.pds, built.parts, built.notes);
                out = Some(scene);
            }
        }
        if !self.ready() && self.job.is_none() {
            // not while something is being typed or dragged
            if self.built.is_none() || self.seen.1.elapsed() >= Duration::from_millis(350) {
                let (plan, data, version) = (self.plan.clone(), self.data.clone(), self.version);
                self.job = Some(sys::thread::spawn(move || {
                    let mut fonts = FontLibrary::new(set);
                    let built = compose::build(&plan, &data, &mut fonts, None);
                    let scene = pds_core::load(&built.pds, &mut fonts).map_err(|e| e.to_string());
                    (plan, version, built, scene)
                }));
            }
        }
        if !self.ready() || self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        if out.is_some() {
            // the window changes with the new log: a click needs to find it as it is now
            ctx.request_repaint();
        }
        out
    }

    pub fn can_undo(&self, redo: bool) -> bool {
        !if redo { &self.future } else { &self.past }.is_empty()
    }

    pub fn undo(&mut self, redo: bool) {
        let (from, to) = if redo { (&mut self.future, &mut self.past) } else { (&mut self.past, &mut self.future) };
        if let Some(p) = from.pop() {
            to.push(std::mem::replace(&mut self.plan, p));
            // this is not a new change, but the log must be built again
            self.built = Some((self.plan.clone(), usize::MAX));
            if matches!(self.pick, Pick::Part(_) | Pick::Item(..) | Pick::Trace(..) | Pick::Note(..)) && self.place().is_none() {
                self.pick = Pick::Log;
            }
        }
    }

    /// A file chosen for `want`.
    pub fn take(&mut self, name: &str, bytes: &[u8], fonts: &mut FontLibrary) -> Result<(), String> {
        match std::mem::replace(&mut self.want, Want::Data) {
            Want::Data => self.add_data(name, pds_core::import::read(bytes, fonts)?),
            Want::Logo => self.plan.logo = Some(Picture { png: png(bytes, 700)?, ..Picture::default() }),
            Want::Picture(i) => {
                if let Some(Part { kind: Kind::Picture(p), .. }) = self.plan.parts.get_mut(i) {
                    p.png = png(bytes, 1640)?;
                }
            }
            Want::Template => {
                let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
                let mut new = Plan::list(text);
                if new.is_empty() {
                    new.push(Plan::from_json(text)?);
                }
                self.mine.extend(new);
                self.keep();
            }
        }
        Ok(())
    }

    pub fn add_data(&mut self, name: &str, log: LogData) {
        let stem = PathBuf::from(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(name.into());
        self.plan.learn(&log);
        let mut data = (*self.data).clone();
        data.retain(|s| !s.name.starts_with(&format!("{stem}: ")) && s.name != stem);
        let one = log.sections.len() == 1;
        for mut s in log.sections {
            pds_core::import::pads(&mut s);
            s.name = if one { stem.clone() } else { format!("{stem}: {}", s.name) };
            // sections of a log may have the same name
            let (base, mut n) = (s.name.clone(), 2);
            while data.iter().any(|d| d.name == s.name) {
                s.name = format!("{base} ({n})");
                n += 1;
            }
            data.push(s);
        }
        self.files.retain(|f| *f != stem);
        self.files.push(stem);
        self.data = Arc::new(data);
        self.version += 1;
        self.pick = Pick::Data;
    }

    /// Save the user's templates.
    fn keep(&self) {
        if let Some(p) = user_file("templates.txt") {
            let _ = sys::fs::create_dir_all(p.parent().unwrap_or(&p));
            let all: Vec<String> = self.mine.iter().map(Plan::to_json).collect();
            let _ = sys::fs::write(p, format!("[{}]", all.join(",\n")));
        }
    }

    /// Put sections after the selected one, or before the footer.
    fn insert(&mut self, parts: Vec<Part>) {
        let end = self.plan.parts.iter().rposition(|p| matches!(p.kind, Kind::Footer(_))).unwrap_or(self.plan.parts.len());
        let at = self.part().map(|i| i + 1).unwrap_or(end);
        for (k, mut p) in parts.into_iter().enumerate() {
            // a log without curves starts with those of the data
            if let Kind::Log(l) = &mut p.kind {
                if let (true, Some(s)) = (l.tracks.iter().all(|t| t.traces.is_empty()), self.data.first()) {
                    l.tracks = arrange(s);
                }
            }
            self.plan.parts.insert(at + k, p);
        }
        self.select(Pick::Part(at));
    }

    // --- menus of the ribbon --------------------------------------------------------------

    pub fn new_menu(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
            let (mut pick, mut gone) = (None, None);
            ui.weak("Schlumberger layout");
            for t in templates().into_iter().filter(|t| t.group == "Whole logs") {
                if ui.button(&t.name).on_hover_text("Start a new log from this template. The well information stays.").clicked() {
                    pick = Some(t);
                }
            }
            ui.separator();
            ui.weak("My templates");
            for (i, t) in self.mine.iter().enumerate().filter(|t| t.1.parts.len() != 1) {
                ui.horizontal(|ui| {
                    if ui.button(&t.name).clicked() {
                        pick = Some(t.clone());
                    }
                    if ui.small_button("✖").on_hover_text("Delete this template").clicked() {
                        gone = Some(i);
                    }
                });
            }
            if ui.button("Open a template file…").clicked() {
                self.ask(Want::Template);
            }
            ui.separator();
            if ui.button("Empty log").clicked() {
                pick = Some(Plan { parts: vec![], ..Plan::default() });
            }
            if let Some(i) = gone {
                self.mine.remove(i);
                self.keep();
            }
            if let Some(mut t) = pick {
                for f in self.plan.well.iter().filter(|f| !f.value.is_empty()) {
                    if t.get(&f.key).is_empty() {
                        t.set(&f.key, &f.value);
                    }
                }
                t.logo = t.logo.or(self.plan.logo.clone());
                self.plan = t;
                self.pick = Pick::Log;
                self.open = [Pick::Data].into();
            }
        });
    }

    pub fn add_menu(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
            let mut add = None;
            for (name, tip, kind) in Kind::all() {
                if ui.button(name).on_hover_text(tip).clicked() {
                    add = Some(vec![Part::new(kind)]);
                }
            }
            let mine = self.mine.iter().enumerate().filter(|t| t.1.parts.len() == 1).map(|(i, t)| (Some(i), t.clone()));
            let mut all: Vec<(Option<usize>, Plan)> = templates().into_iter().filter(|t| t.group != "Whole logs").map(|t| (None, t)).chain(mine).collect();
            all.sort_by_key(|t| t.1.group.clone());
            let (mut group, mut gone) = (String::new(), None);
            for (i, t) in all {
                if t.group != group {
                    ui.separator();
                    ui.weak(&t.group);
                    group = t.group.clone();
                }
                ui.horizontal(|ui| {
                    if ui.button(&t.name).clicked() {
                        add = Some(t.parts);
                    }
                    if i.is_some() && ui.small_button("✖").on_hover_text("Delete this template").clicked() {
                        gone = i;
                    }
                });
            }
            if let Some(i) = gone {
                self.mine.remove(i);
                self.keep();
            }
            if let Some(p) = add {
                self.insert(p);
            }
        });
    }

    pub fn start_naming(&mut self) {
        let part = self.part().map(|i| &self.plan.parts[i]);
        let name = part.map(|p| p.name.clone()).unwrap_or(self.plan.name.clone());
        self.naming = Some(Naming { name, group: "My sections".into(), whole: part.is_none(), well: false });
    }

    /// The dialog for saving a template; gives a file to save, if asked for one.
    pub fn naming_dialog(&mut self, ctx: &egui::Context) -> Option<(String, String)> {
        let mut n = self.naming.take()?;
        let (mut open, mut done, mut file) = (true, false, false);
        let part = self.part().map(|i| self.plan.parts[i].clone());
        egui::Window::new("Save Template").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            egui::Grid::new("naming").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                ui.label("Name");
                ui.add(TextEdit::singleline(&mut n.name).desired_width(220.0));
                ui.end_row();
                ui.label("What");
                ui.vertical(|ui| {
                    ui.radio_value(&mut n.whole, true, "The whole log");
                    match &part {
                        Some(p) => {
                            ui.radio_value(&mut n.whole, false, format!("Only \"{}\"", p.name));
                        }
                        None => n.whole = true,
                    }
                });
                ui.end_row();
                if n.whole {
                    ui.label("Well");
                    ui.checkbox(&mut n.well, "With the well information");
                } else {
                    ui.label("Group");
                    ui.add(TextEdit::singleline(&mut n.group).desired_width(220.0));
                }
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.add_enabled_ui(!n.name.trim().is_empty(), |ui| {
                ui.horizontal(|ui| {
                    done = ui.button("Save").clicked();
                    file = ui.button("Save to a file…").on_hover_text("To use it on another computer").clicked();
                });
            });
        });
        if !done && !file {
            self.naming = open.then_some(n);
            return None;
        }
        let mut t = self.plan.clone();
        t.name = n.name.trim().into();
        t.group = if n.whole { "My logs".into() } else { n.group.trim().into() };
        if let (false, Some(p)) = (n.whole, part) {
            t = Plan { name: t.name, group: t.group, parts: vec![p], ..Plan::default() };
        }
        if !n.well {
            for f in t.well.iter_mut().filter(|f| f.key != "SRVC" && f.key != "SYSTEM") {
                f.value = WELL.iter().find(|w| w.0 == f.key).map(|w| w.2.to_string()).unwrap_or_default();
            }
        }
        if file {
            return Some((format!("{}.json", t.name), t.to_json()));
        }
        self.mine.retain(|m| m.name != t.name || (m.parts.len() == 1) != (t.parts.len() == 1));
        self.mine.push(t);
        self.keep();
        None
    }

    // --- objects and their properties -------------------------------------------------------

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The section that is selected, or that holds what is selected.
    fn part(&self) -> Option<usize> {
        match self.pick {
            Pick::Part(i) | Pick::Item(i, _) | Pick::Trace(i, _, _) | Pick::Note(i, _) => Some(i).filter(|i| *i < self.plan.parts.len()),
            _ => None,
        }
    }

    fn select(&mut self, p: Pick) {
        self.pick = p;
        // it must show in the tree
        if let Some(i) = self.part() {
            if !matches!(p, Pick::Part(_)) {
                self.open.insert(Pick::Part(i));
            }
            if let Pick::Trace(_, t, _) = p {
                self.open.insert(Pick::Item(i, t));
            }
        }
    }

    /// The tree; true when something was chosen.
    pub fn tree(&mut self, ui: &mut Ui) -> bool {
        let name = if self.plan.name.is_empty() { "New log" } else { &self.plan.name };
        let mut hits: Vec<(Pick, Hit)> = vec![];
        let (open, pick) = (&self.open, self.pick);
        let is = |p: Pick| Some(open.contains(&p));
        let mut row = |p: Pick, r: Row| hits.extend(tree::show(ui, Row { on: p == pick, ..r }).map(|h| (p, h)));
        row(Pick::Log, Row::new(0, Icon::Template, name));
        row(Pick::Well, Row { tip: "Used in the header, titles and footer", ..Row::new(1, Icon::Well, "Well information") });
        let n = self.data.len();
        let note = if n == 0 { "none loaded".to_string() } else { self.files.join(", ") };
        row(Pick::Data, Row { open: if n > 0 { is(Pick::Data) } else { None }, note: &note, ..Row::new(1, Icon::Data, "Data") });
        if n > 0 && open.contains(&Pick::Data) {
            for (i, s) in self.data.iter().enumerate() {
                let p = Pick::Section(i);
                let r = s.range();
                let note = format!("{:.0} – {:.0} {}", r.0, r.1, s.unit);
                row(p, Row { open: is(p), note: &note, ..Row::new(2, Icon::Track, &s.name) });
                if open.contains(&p) {
                    for (k, c) in s.channels.iter().enumerate() {
                        row(Pick::Channel(i, k), Row { note: &c.unit, tip: &c.desc, ..Row::new(3, crate::panes::channel_icon(c), &c.name) });
                    }
                }
            }
        }
        for (i, part) in self.plan.parts.iter().enumerate() {
            let p = Pick::Part(i);
            let many = match &part.kind {
                Kind::Header(h) => h.runs.len(),
                Kind::Tools(t) => t.tools.len(),
                Kind::Sketch(s) => s.pipes.len(),
                Kind::Log(l) => l.tracks.len() + l.notes.len(),
                _ => 0,
            };
            let warn = part.on && self.notes.iter().any(|n| n.starts_with(&format!("{}: ", part.name)));
            let r = Row { open: if many > 0 { is(p) } else { None }, dim: !part.on, warn, eye: Some(part.on), tip: part.kind.label(), ..Row::new(1, icon(&part.kind), &part.name) };
            row(p, r);
            if many == 0 || !open.contains(&p) {
                continue;
            }
            let dim = !part.on;
            match &part.kind {
                Kind::Header(h) => (0..h.runs.len()).for_each(|k| row(Pick::Item(i, k), Row { dim, ..Row::new(2, Icon::Remarks, &format!("Run {}", k + 1)) })),
                Kind::Tools(t) => {
                    for (k, x) in t.tools.iter().enumerate() {
                        let kind = catalog::describe(x).0;
                        row(Pick::Item(i, k), Row { dim, note: &kind, ..Row::new(2, group_icon(&x.name), &x.name) });
                    }
                }
                Kind::Sketch(s) => {
                    for (k, x) in s.pipes.iter().enumerate() {
                        let what = What::ALL.iter().find(|w| w.0 == x.what).map(|w| w.1).unwrap_or("");
                        let note = format!("{}\"  {} – {} {}", x.od, x.top, x.bottom, s.unit);
                        row(Pick::Item(i, k), Row { dim, note: &note, ..Row::new(2, Icon::Cased, what) });
                    }
                }
                Kind::Log(l) => {
                    for (k, t) in l.tracks.iter().enumerate() {
                        let p = Pick::Item(i, k);
                        let what = Grid::ALL.iter().find(|g| g.0 == t.grid).map(|g| g.1).unwrap_or("");
                        row(p, Row { open: if t.traces.is_empty() { None } else { is(p) }, dim, note: what, ..Row::new(2, Icon::Track, &format!("Track {}", k + 1)) });
                        if open.contains(&p) {
                            for (j, x) in t.traces.iter().enumerate() {
                                let (icon, what) = match x.draw {
                                    Draw::Fill => (Icon::Shading, "shading"),
                                    Draw::Image => (Icon::Picture, "image"),
                                    Draw::Dips => (Icon::Dips, "dips"),
                                    _ => (Icon::Curve, ""),
                                };
                                let name = x.channel.split(',').next().unwrap_or("").trim();
                                row(Pick::Trace(i, k, j), Row { dim, note: what, ..Row::new(3, icon, if name.is_empty() { "(no channel)" } else { name }) });
                            }
                        }
                    }
                    for (k, x) in l.notes.iter().enumerate() {
                        row(Pick::Note(i, k), Row { dim, note: "note", ..Row::new(2, Icon::Callout, &x.text) });
                    }
                }
                _ => {}
            }
        }
        if self.plan.parts.is_empty() {
            ui.weak("No sections yet. Add some with Add Section.");
        }
        let mut picked = false;
        for (p, h) in hits {
            match (h, p) {
                (Hit::Eye, Pick::Part(i)) => self.plan.parts[i].on ^= true,
                (Hit::Fold, _) => {
                    if !self.open.remove(&p) {
                        self.open.insert(p);
                    }
                }
                _ => {
                    let before = self.part();
                    self.select(p);
                    picked = true;
                    if self.part() != before {
                        self.show_part();
                    }
                }
            }
        }
        picked
    }

    /// Show the selected section in the log.
    fn show_part(&mut self) {
        let i = self.part();
        self.go = self.places.iter().find(|p| Some(p.0) == i).map(|p| p.1).or(self.go);
    }

    /// Place of the selected object among its like, and how many there are.
    fn place(&self) -> Option<(usize, usize)> {
        let part = |i: usize| self.plan.parts.get(i).map(|p| &p.kind);
        let at = match self.pick {
            Pick::Part(i) => (i, self.plan.parts.len()),
            Pick::Item(i, k) => match part(i)? {
                Kind::Header(h) => (k, h.runs.len()),
                Kind::Tools(t) => (k, t.tools.len()),
                Kind::Sketch(s) => (k, s.pipes.len()),
                Kind::Log(l) => (k, l.tracks.len()),
                _ => return None,
            },
            Pick::Trace(i, t, k) => match part(i)? {
                Kind::Log(l) => (k, l.tracks.get(t)?.traces.len()),
                _ => return None,
            },
            Pick::Note(i, k) => match part(i)? {
                Kind::Log(l) => (k, l.notes.len()),
                _ => return None,
            },
            _ => return None,
        };
        Some(at).filter(|p| p.0 < p.1)
    }

    fn change(&mut self, a: Act) {
        let Some((k, _)) = self.place() else { return };
        let parts = &mut self.plan.parts;
        let pick = match self.pick {
            Pick::Part(i) => {
                let at = apply(parts, i, a);
                if let (Act::Copy, Some(n)) = (a, at) {
                    parts[n].name += " (2)";
                }
                at.map(Pick::Part).unwrap_or(Pick::Log)
            }
            Pick::Item(i, _) => {
                let at = match &mut parts[i].kind {
                    Kind::Header(h) => {
                        let at = apply(&mut h.runs, k, a);
                        h.more |= h.runs.len() > 2;
                        at
                    }
                    Kind::Tools(t) => apply(&mut t.tools, k, a),
                    Kind::Sketch(s) => apply(&mut s.pipes, k, a),
                    Kind::Log(l) => apply(&mut l.tracks, k, a),
                    _ => None,
                };
                at.map(|n| Pick::Item(i, n)).unwrap_or(Pick::Part(i))
            }
            Pick::Trace(i, t, _) => match &mut parts[i].kind {
                Kind::Log(l) => apply(&mut l.tracks[t].traces, k, a).map(|n| Pick::Trace(i, t, n)).unwrap_or(Pick::Item(i, t)),
                _ => return,
            },
            Pick::Note(i, _) => match &mut parts[i].kind {
                Kind::Log(l) => apply(&mut l.notes, k, a).map(|n| Pick::Note(i, n)).unwrap_or(Pick::Part(i)),
                _ => return,
            },
            _ => return,
        };
        self.select(pick);
    }

    /// A tool for the string, after the selected one.
    pub fn add_tool(&mut self, e: Option<&catalog::Entry>) {
        let here = self.part().filter(|i| matches!(self.plan.parts[*i].kind, Kind::Tools(_)));
        let first = self.plan.parts.iter().position(|p| matches!(p.kind, Kind::Tools(_)));
        let i = match here.or(first) {
            Some(i) => i,
            None => {
                // after the header and the remarks
                let at = self.plan.parts.iter().rposition(|p| matches!(p.kind, Kind::Header(_) | Kind::Remarks(_))).map(|i| i + 1).unwrap_or(0);
                self.plan.parts.insert(at, Part::new(Kind::Tools(Tools { tools: vec![], ..Tools::default() })));
                at
            }
        };
        let Kind::Tools(t) = &mut self.plan.parts[i].kind else { return };
        let k = match self.pick {
            Pick::Item(j, k) if j == i => (k + 1).min(t.tools.len()),
            _ => t.tools.len(),
        };
        let run = k.checked_sub(1).and_then(|k| t.tools.get(k)).map(|t| t.run).unwrap_or(1);
        t.tools.insert(k, match e {
            Some(e) => e.tool(t.unit == "FT", run),
            None => Tool { run, ..Tool::default() },
        });
        self.select(Pick::Item(i, k));
        self.show_part();
    }

    /// The tools of a group, for its menu on the ribbon.
    pub fn tool_menu(&mut self, ui: &mut Ui, group: &str) {
        let mut add = None;
        let tall = (ui.ctx().content_rect().height() - 190.0).clamp(160.0, 620.0);
        egui::ScrollArea::vertical().max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
            for e in catalog::TOOLS.iter().filter(|e| e.group == group) {
                if tool_row(ui, e).clicked() {
                    add = Some(e);
                }
            }
        });
        if let Some(e) = add {
            self.add_tool(Some(e));
        }
    }

    pub fn properties(&mut self, ui: &mut Ui, open_log: bool) {
        if let Some((k, n)) = self.place() {
            ui.horizontal(|ui| {
                let run = matches!(self.pick, Pick::Item(i, _) if matches!(self.plan.parts[i].kind, Kind::Header(_)));
                let mut act = None;
                for (a, text, tip, on) in [
                    (Act::Up, "⏶", "Move up", k > 0),
                    (Act::Down, "⏷", "Move down", k + 1 < n),
                    (Act::Copy, "Copy", "The same once more", !run || n < 4),
                    (Act::Delete, "Delete", "Take it out (Ctrl+Z brings it back)", !run || n > 1),
                ] {
                    if ui.add_enabled(on, egui::Button::new(text).min_size(egui::vec2(26.0, 22.0))).on_hover_text(tip).clicked() {
                        act = Some(a);
                    }
                }
                if let Pick::Part(i) = self.pick {
                    ui.checkbox(&mut self.plan.parts[i].on, "Shown").on_hover_text("Part of the log, or left out");
                }
                if let Some(a) = act {
                    self.change(a);
                }
            });
            ui.add_space(4.0);
        }
        egui::ScrollArea::vertical().id_salt(("properties", self.pick)).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 8.0);
            let data = self.data.clone();
            match self.pick {
                Pick::Log => self.log_ui(ui),
                Pick::Well => self.well_ui(ui),
                Pick::Data => self.data_ui(ui, open_log),
                Pick::Section(i) => {
                    if let Some(s) = data.get(i) {
                        let r = s.range();
                        ui.heading(&s.name);
                        ui.label(format!("{:.2} – {:.2} {}, every {:.4}", r.0, r.1, s.unit, s.step()));
                        ui.label(format!("{} channels", s.channels.len()));
                    }
                }
                Pick::Channel(i, k) => {
                    if let Some((s, c)) = data.get(i).and_then(|s| Some((s, s.channels.get(k)?))) {
                        crate::panes::channel_ui(ui, c, &s.unit);
                    }
                }
                _ if self.place().is_none() => {}
                Pick::Part(i) => self.part_ui(ui, i, open_log),
                Pick::Item(i, k) => match &mut self.plan.parts[i].kind {
                    Kind::Header(h) => run_ui(ui, &mut h.runs[k]),
                    Kind::Tools(t) => {
                        let feet = t.unit == "FT";
                        tool_ui(ui, &mut t.tools[k], feet);
                    }
                    Kind::Sketch(s) => pipe_ui(ui, &mut s.pipes[k], &s.unit),
                    Kind::Log(l) => {
                        if let Some(j) = track_ui(ui, &mut l.tracks[k], &l.data, &data) {
                            self.select(Pick::Trace(i, k, j));
                        }
                    }
                    _ => {}
                },
                Pick::Trace(i, t, k) => {
                    if let Kind::Log(l) = &mut self.plan.parts[i].kind {
                        let names = channels(&data, &l.data);
                        trace_ui(ui, &mut l.tracks[t].traces[k], &names);
                    }
                }
                Pick::Note(i, k) => {
                    if let Kind::Log(l) = &mut self.plan.parts[i].kind {
                        let n = &mut l.notes[k];
                        area(ui, "Text", "", &mut n.text, 2);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("At depth");
                            number(ui, &mut n.depth, 0.5);
                            ui.label("from the left");
                            inches(ui, &mut n.x, 0.0, 8.0);
                        });
                    }
                }
            }
        });
    }

    fn log_ui(&mut self, ui: &mut Ui) {
        line(ui, "Name", &mut self.plan.name);
        ui.add_space(4.0);
        ui.weak("Choose an object in the tree to change it. The ribbon adds sections and tools.");
        if !self.notes.is_empty() {
            ui.add_space(6.0);
            ui.strong("Could not be drawn");
            for n in &self.notes {
                ui.colored_label(warn(ui), n);
            }
        }
    }

    fn well_ui(&mut self, ui: &mut Ui) {
        ui.weak("Used in the header, titles and footer. In any text, {WN} stands for the well and {CN} for the company.");
        let mut logo = false;
        egui::Grid::new("well").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
            for f in &mut self.plan.well {
                let name = WELL.iter().find(|w| w.0 == f.key).map(|w| w.1).unwrap_or(&f.name);
                ui.label(name).on_hover_text(format!("{{{}}}", f.key));
                ui.add(TextEdit::singleline(&mut f.value).desired_width(f32::INFINITY));
                ui.end_row();
            }
            ui.label("Logo").on_hover_text("Shown in place of the service company's name");
            ui.horizontal(|ui| {
                logo = ui.button("Choose…").clicked();
                if self.plan.logo.is_some() && ui.button("Remove").clicked() {
                    self.plan.logo = None;
                }
            });
            ui.end_row();
        });
        if logo {
            self.ask(Want::Logo);
        }
    }

    fn data_ui(&mut self, ui: &mut Ui, open_log: bool) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Load a file…").on_hover_text("LAS, DLIS, CSV, text tables, or another PDS log").clicked() {
                self.ask(Want::Data);
            }
            if ui.add_enabled(open_log, egui::Button::new("From the open log")).on_hover_text("The data of the log on the Home tab").clicked() {
                self.cut = Some((usize::MAX, false));
            }
            if !self.files.is_empty() && ui.button("Remove all").clicked() {
                self.files.clear();
                self.data = Arc::default();
                self.version += 1;
            }
        });
        if self.files.is_empty() {
            ui.label("LAS, DLIS, CSV and other text tables can be loaded, and other PDS logs.");
        }
        for s in self.data.iter() {
            let r = s.range();
            ui.label(format!("{}   {:.1} – {:.1} {}, {} channels", s.name, r.0, r.1, s.unit, s.channels.len()));
        }
    }

    fn part_ui(&mut self, ui: &mut Ui, i: usize, open_log: bool) {
        let data = self.data.clone();
        let (mut want, mut cut, mut tool, mut more) = (None, None, None, None);
        let part = &mut self.plan.parts[i];
        for n in self.notes.iter().filter_map(|n| n.strip_prefix(&format!("{}: ", part.name))) {
            ui.colored_label(warn(ui), n);
        }
        line(ui, "Name", &mut part.name);
        match &mut part.kind {
            Kind::Header(h) => {
                ui.checkbox(&mut h.more, "Second page, with room for runs 3 and 4");
                if h.runs.len() < 4 && ui.button("Add a run").clicked() {
                    h.runs.push(run());
                    h.more |= h.runs.len() > 2;
                    more = Some(Pick::Item(i, h.runs.len() - 1));
                }
            }
            Kind::Remarks(r) => remarks_ui(ui, r),
            Kind::Tools(t) => tool = tools_ui(ui, t),
            Kind::Sketch(s) => {
                if sketch_ui(ui, s) {
                    let last = s.pipes.last().cloned().unwrap_or_default();
                    s.pipes.push(Pipe { name: String::new(), ..last });
                    more = Some(Pick::Item(i, s.pipes.len() - 1));
                }
            }
            Kind::Banner(b) => {
                area(ui, "Title", "", &mut b.title, 2);
                line(ui, "Below it", &mut b.sub);
            }
            Kind::Log(l) => match log_ui(ui, l, &data) {
                Some(Add::Track) => {
                    let left = l.tracks.iter().map(|t| t.right).fold(0.0, f32::max);
                    let left = if left > 1550.0 { 1150.0 } else { left };
                    l.tracks.push(Track { left, right: 1650.0, ..Track::default() });
                    more = Some(Pick::Item(i, l.tracks.len() - 1));
                }
                Some(Add::Note(depth)) => {
                    l.notes.push(Note { depth, x: 700.0, text: "Note".into() });
                    more = Some(Pick::Note(i, l.notes.len() - 1));
                }
                None => {}
            },
            Kind::Table(t) => {
                line(ui, "Title", &mut t.title);
                line(ui, "Column names", &mut t.head);
                area(ui, "Rows", "Cells are separated by |. Rows copied from Excel work too. A row with one cell is a heading.", &mut t.rows, 12);
                if t.rows.contains('\t') {
                    t.rows = t.rows.replace('\t', " | ");
                }
                ui.checkbox(&mut t.lines, "Lines between all cells");
            }
            Kind::Graph(g) => graph_ui(ui, g, &data),
            Kind::Picture(p) => {
                if ui.button("Choose a picture…").on_hover_text("PNG or JPEG").clicked() {
                    want = Some(Want::Picture(i));
                }
                line(ui, "Title", &mut p.title);
                ui.horizontal(|ui| {
                    ui.label("Width on paper");
                    inches(ui, &mut p.width, 0.0, 8.2);
                    ui.weak("0 = its own size");
                });
            }
            Kind::Comment(c) => {
                line(ui, "Title", &mut c.title);
                area(ui, "Text", "", &mut c.text, 10);
                ui.checkbox(&mut c.boxed, "With a frame");
            }
            Kind::Copied(c) => {
                ui.label("Takes a part of the log that is open on the Home tab, such as its tool sketch or a calibration.");
                ui.add_enabled_ui(open_log, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Take what is in view").on_hover_text("The part of the log now on screen on the Home tab").clicked() {
                            cut = Some((i, true));
                        }
                        if ui.button("Take all of it").clicked() {
                            cut = Some((i, false));
                        }
                    });
                });
                if !open_log {
                    ui.weak("Open a log on the Home tab first.");
                }
                if !c.source.is_empty() {
                    ui.weak(format!("From {}", c.source));
                }
            }
            Kind::Footer(f) => area(ui, "Text in the white box", "", &mut f.text, 4),
        }
        if let Some(p) = more {
            self.select(p);
        }
        if let Some(e) = tool {
            self.add_tool(e);
        }
        self.cut = cut.or(self.cut);
        if let Some(w) = want {
            self.ask(w);
        }
    }

    /// A part of the open log for a section.
    pub fn put_cut(&mut self, i: usize, source: String, pds: Vec<u8>) {
        if let Some(Part { kind: Kind::Copied(c), .. }) = self.plan.parts.get_mut(i) {
            (c.source, c.pds) = (source, pds);
        }
    }
}

/// Command line: template (a name or a file), data files, and the log to write.
#[cfg(not(target_arch = "wasm32"))]
pub fn command(args: &[String]) -> Result<(), String> {
    let [template, data @ .., out] = args else { return Err("a template and an output file are needed".into()) };
    let mut c = Create::new();
    c.plan = match std::fs::read_to_string(template) {
        Ok(t) => Plan::from_json(&t)?,
        Err(_) => c.mine.iter().cloned().chain(templates()).find(|t| t.name.eq_ignore_ascii_case(template)).ok_or(format!("there is no template called {template}"))?,
    };
    let mut fonts = FontLibrary::new(FontSet::Original);
    for f in data {
        let bytes = std::fs::read(f).map_err(|e| format!("{f}: {e}"))?;
        c.take(f, &bytes, &mut fonts).map_err(|e| format!("{f}: {e}"))?;
    }
    let built = compose::build(&c.plan, &c.data, &mut fonts, None);
    built.notes.iter().for_each(|n| println!("{n}"));
    std::fs::write(out, built.pds).map_err(|e| format!("{out}: {e}"))
}

/// A picture as PNG, no wider than it can be printed.
fn png(bytes: &[u8], most: u32) -> Result<Vec<u8>, String> {
    use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, PremultipliedColorU8, Transform};
    let pm = if bytes.starts_with(&[0xff, 0xd8]) {
        let mut d = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
        let px = d.decode().map_err(|e| format!("the picture can't be read: {e:?}"))?;
        let (w, h) = d.dimensions().ok_or("the picture has no size")?;
        let n = px.len() / (w * h).max(1);
        let mut pm = Pixmap::new(w as u32, h as u32).ok_or("the picture has no size")?;
        for (p, c) in pm.pixels_mut().iter_mut().zip(px.chunks(n.max(1))) {
            let c = if n >= 3 { [c[0], c[1], c[2]] } else { [c[0]; 3] };
            *p = PremultipliedColorU8::from_rgba(c[0], c[1], c[2], 255).expect("opaque");
        }
        pm
    } else {
        Pixmap::decode_png(bytes).map_err(|_| "the picture must be a PNG or JPEG file")?
    };
    let k = most as f32 / pm.width() as f32;
    if k >= 1.0 {
        return pm.encode_png().map_err(|e| e.to_string());
    }
    let mut out = Pixmap::new(most, ((pm.height() as f32 * k) as u32).max(1)).ok_or("the picture has no size")?;
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..PixmapPaint::default() };
    out.draw_pixmap(0, 0, pm.as_ref(), &paint, Transform::from_scale(k, k), None);
    out.encode_png().map_err(|e| e.to_string())
}

// --- pieces of the settings -------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Act {
    Up,
    Down,
    Delete,
    Copy,
}

/// Where the item is afterwards.
fn apply<T: Clone>(list: &mut Vec<T>, i: usize, a: Act) -> Option<usize> {
    match a {
        Act::Up => list.swap(i, i - 1),
        Act::Down => list.swap(i, i + 1),
        Act::Delete => {
            list.remove(i);
            return None;
        }
        Act::Copy => list.insert(i + 1, list[i].clone()),
    }
    Some(match a { Act::Up => i - 1, _ => i + 1 })
}

fn label(ui: &mut Ui, text: &str) {
    ui.allocate_ui_with_layout(egui::vec2(110.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(110.0);
        ui.label(text);
    });
}

fn line(ui: &mut Ui, name: &str, v: &mut String) {
    ui.horizontal(|ui| {
        label(ui, name);
        ui.add(TextEdit::singleline(v).desired_width(f32::INFINITY));
    });
}

fn area(ui: &mut Ui, name: &str, tip: &str, v: &mut String, rows: usize) {
    ui.label(name);
    if !tip.is_empty() {
        ui.weak(tip);
    }
    ui.add(TextEdit::multiline(v).desired_width(f32::INFINITY).desired_rows(rows));
}

fn choice<T: PartialEq + Copy>(ui: &mut Ui, id: &str, v: &mut T, all: &[(T, &str)], width: f32) {
    let now = all.iter().find(|a| a.0 == *v).map(|a| a.1).unwrap_or("");
    egui::ComboBox::from_id_salt(id).selected_text(now).width(width).show_ui(ui, |ui| {
        for (x, name) in all {
            ui.selectable_value(v, *x, *name);
        }
    });
}

fn named(ui: &mut Ui, id: &str, v: &mut String, all: &[&str], width: f32) {
    egui::ComboBox::from_id_salt(id).selected_text(v.as_str()).width(width).show_ui(ui, |ui| {
        for n in all {
            ui.selectable_value(v, n.to_string(), *n);
        }
    });
}

/// Page units shown in inches.
fn inches(ui: &mut Ui, v: &mut f32, from: f32, to: f32) {
    let mut i = *v / 200.0;
    if ui.add(DragValue::new(&mut i).speed(0.02).range(from..=to).max_decimals(2).suffix(" in")).changed() {
        *v = (i * 200.0).round();
    }
}

fn number(ui: &mut Ui, v: &mut f64, speed: f64) {
    ui.add(DragValue::new(v).speed(speed).max_decimals(5));
}

/// A depth, or no limit.
fn limit(ui: &mut Ui, name: &str, v: &mut Option<f64>, other: f64) {
    let mut on = v.is_some();
    if ui.checkbox(&mut on, name).changed() {
        *v = on.then_some(other);
    }
    if let Some(v) = v {
        number(ui, v, 1.0);
    }
}

/// Which of the loaded data: empty = whichever has the curves.
fn source(ui: &mut Ui, v: &mut String, data: &[Section]) {
    ui.horizontal(|ui| {
        label(ui, "Data");
        egui::ComboBox::from_id_salt("source").selected_text(if v.is_empty() { "Automatic".to_string() } else { v.clone() }).width(200.0).show_ui(ui, |ui| {
            ui.selectable_value(v, String::new(), "Automatic");
            for s in data {
                ui.selectable_value(v, s.name.clone(), &s.name);
            }
        });
    });
}

/// A channel's name, typed or chosen.
fn channel(ui: &mut Ui, id: &str, v: &mut String, names: &[String], extra: &[&str], width: f32) {
    let tip = "Channel, or several names separated by commas: the first one the data has is shown";
    ui.add(TextEdit::singleline(v).id_salt((id, 1)).desired_width(width)).on_hover_text(tip);
    egui::ComboBox::from_id_salt((id, 2)).selected_text("").width(16.0).height(320.0).show_ui(ui, |ui| {
        for n in extra.iter().copied().chain(names.iter().map(|n| n.as_str())) {
            if ui.selectable_label(v == n, n).clicked() {
                *v = n.to_string();
            }
        }
        if names.is_empty() {
            ui.weak("No data loaded");
        }
    });
}

fn channels(data: &[Section], of: &str) -> Vec<String> {
    let mut v: Vec<String> = data.iter().filter(|s| of.is_empty() || s.name == of).flat_map(|s| s.channels.iter().map(|c| c.name.clone())).collect();
    v.sort();
    v.dedup();
    v
}

/// The catalogue's drawing of a tool.
fn tool_picture(ui: &Ui, r: egui::Rect, shape: Shape) {
    let tall = 260.0;
    let k = r.height() / tall;
    let dark = ui.visuals().dark_mode;
    let tone = |c: Rgb| {
        let f = |v: u8| if dark { (232.0 - v as f32 * 0.72) as u8 } else { v };
        Color32::from_rgb(f(c.0), f(c.1), f(c.2))
    };
    // patterns are too fine to see at this size
    let fill = |f: &Option<Fill>| f.as_ref().map(|f| tone(if f.pattern.is_some() { Rgb(165, 165, 165) } else { f.color })).unwrap_or(Color32::TRANSPARENT);
    let st = |s: &Stroke| egui::Stroke::new((s.width * k).max(0.8), tone(s.color));
    let at = |p: (f32, f32)| r.center_top() + egui::vec2(p.0, p.1) * k;
    let p = ui.painter();
    for item in compose::tool_items(shape, 0.0, 0.0, tall) {
        match item {
            Item::Line { a, b, stroke } => {
                p.line_segment([at(a), at(b)], st(&stroke));
            }
            Item::Polyline { pts, stroke, .. } => {
                p.add(egui::Shape::line(pts.into_iter().map(at).collect(), st(&stroke)));
            }
            Item::Polygon { pts, fill: f, stroke } => {
                p.add(egui::Shape::convex_polygon(pts.into_iter().map(at).collect(), fill(&f), stroke.as_ref().map(st).unwrap_or_default()));
            }
            Item::Rect { x, y, w, h, fill: f, stroke } => {
                let b = egui::Rect::from_min_max(at((x, y)), at((x + w, y + h)));
                p.rect(b, 0.0, fill(&f), stroke.as_ref().map(st).unwrap_or_default(), egui::StrokeKind::Middle);
            }
            _ => {}
        }
    }
}

/// A tool of the catalogue: its drawing, name and kind.
fn tool_row(ui: &mut Ui, e: &catalog::Entry) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 60.0), egui::Sense::click());
    if !ui.is_rect_visible(r) {
        return resp;
    }
    if resp.hovered() {
        ui.painter().rect_filled(r, 4.0, crate::ribbon::accent(ui).gamma_multiply(0.15));
    }
    tool_picture(ui, egui::Rect::from_min_size(r.min + egui::vec2(4.0, 4.0), egui::vec2(46.0, 52.0)), e.shape);
    let (p, v) = (ui.painter(), ui.visuals());
    let text = |t: &str, size: f32, y: f32, c: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(t.into(), egui::FontId::proportional(size), c);
        job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 66.0);
        let g = p.layout_job(job);
        p.galley(r.min + egui::vec2(60.0, y), g, c);
    };
    text(e.code(), 14.0, 7.0, v.strong_text_color());
    text(e.kind, 12.5, 25.0, v.text_color());
    text(&format!("{:.2} m", e.length), 11.0, 42.0, v.weak_text_color());
    let name = format!("{} {}", e.code(), e.kind);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
    resp.on_hover_text(e.text)
}

/// Groups of the catalogue: name there, name on the ribbon, icon.
pub const GROUPS: [(&str, &str, Icon); 8] = [
    ("Heads, telemetry and joints", "Heads", Icon::CableHead),
    ("Gamma ray, neutron and density", "Nuclear", Icon::Nuclear),
    ("Resistivity", "Resistivity", Icon::Resistivity),
    ("Sonic and seismic", "Sonic", Icon::Sonic),
    ("Borehole images and geometry", "Imaging", Icon::Imaging),
    ("Magnetic resonance and spectroscopy", "NMR", Icon::Magnet),
    ("Pressures and samples", "Sampling", Icon::Sampling),
    ("Cased hole and cement", "Cased Hole", Icon::Cased),
];

pub fn group_icon(tool: &str) -> Icon {
    let g = catalog::lookup(tool).map(|e| e.group).unwrap_or("");
    GROUPS.iter().find(|x| x.0 == g).map(|x| x.2).unwrap_or(Icon::Tools)
}

fn icon(k: &Kind) -> Icon {
    match k {
        Kind::Header(_) | Kind::Footer(_) => Icon::Header,
        Kind::Remarks(_) | Kind::Comment(_) => Icon::Remarks,
        Kind::Tools(_) => Icon::Tools,
        Kind::Sketch(_) => Icon::Sketch,
        Kind::Banner(_) => Icon::Title,
        Kind::Log(_) => Icon::Track,
        Kind::Table(_) => Icon::Table,
        Kind::Graph(_) => Icon::Graph,
        Kind::Picture(_) => Icon::Picture,
        Kind::Copied(_) => Icon::Log,
    }
}

fn run_ui(ui: &mut Ui, run: &mut [Field]) {
    egui::Grid::new("run").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        for f in run {
            ui.label(&f.key);
            ui.add(TextEdit::singleline(&mut f.value).desired_width(f32::INFINITY));
            ui.end_row();
        }
    });
}

fn remarks_ui(ui: &mut Ui, r: &mut Remarks) {
    line(ui, "Heading", &mut r.title);
    area(ui, "Remarks", "", &mut r.text, 8);
    ui.horizontal(|ui| {
        ui.label("Empty lines after them");
        ui.add(DragValue::new(&mut r.spare).range(0..=60));
    });
    area(ui, "Disclaimer", "Leave it empty for a log without one.", &mut r.disclaimer, 4);
    for k in 0..2 {
        egui::CollapsingHeader::new(format!("Run {}: services and intervals", k + 1)).id_salt(k).show(ui, |ui| {
            area(ui, "Other services", "One per line.", &mut r.services[k], 3);
            for (n, v) in ["Service order", "Program version", "Fluid level"].into_iter().zip(&mut r.orders[k]) {
                line(ui, n, v);
            }
            area(ui, "Logged intervals", "Name | start | stop, one per line.", &mut r.intervals[k], 3);
        });
    }
}

/// Gives the tool to add (Some(None) = one that is not in the catalogue).
fn tools_ui(ui: &mut Ui, t: &mut Tools) -> Option<Option<&'static catalog::Entry>> {
    ui.horizontal(|ui| {
        label(ui, "Lengths in");
        named(ui, "unit", &mut t.unit, &["M", "FT"], 60.0);
    });
    line(ui, "Largest diameter", &mut t.diameter);
    area(ui, "Surface equipment", "One per line.", &mut t.surface, 2);
    ui.checkbox(&mut t.kinds, "Kind of tool below its name");
    ui.checkbox(&mut t.table, "List of tool descriptions");
    ui.add_space(6.0);
    ui.strong("Add a tool");
    let id = ui.id().with("find tool");
    let mut find: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
    if ui.add(TextEdit::singleline(&mut find).hint_text("Search: neutron, CNT, resistivity…").desired_width(f32::INFINITY)).changed() {
        ui.data_mut(|d| d.insert_temp(id, find.clone()));
    }
    let find = find.trim().to_lowercase();
    let mut add = None;
    if find.is_empty() {
        ui.weak("Or choose one from the Tool String group on the ribbon.");
    } else {
        for e in catalog::TOOLS.iter().filter(|e| find.split_whitespace().all(|w| [e.group, e.codes, e.kind, e.text].iter().any(|t| t.to_lowercase().contains(w)))) {
            if tool_row(ui, e).clicked() {
                add = Some(Some(e));
            }
        }
    }
    if ui.button("Another tool").on_hover_text("One that is not in the catalogue").clicked() {
        add = Some(None);
    }
    add
}

fn tool_ui(ui: &mut Ui, x: &mut Tool, feet: bool) {
    let (kind, text) = catalog::describe(&Tool { kind: String::new(), text: String::new(), ..x.clone() });
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(92.0, 148.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 4.0, ui.visuals().extreme_bg_color);
        tool_picture(ui, r.shrink(8.0), x.shape);
        ui.vertical(|ui| {
            ui.label("Name");
            ui.add(TextEdit::singleline(&mut x.name).desired_width(f32::INFINITY));
            ui.label("Kind of tool");
            ui.add(TextEdit::singleline(&mut x.kind).hint_text(kind).desired_width(f32::INFINITY));
            ui.label("Drawn with");
            choice(ui, "shape", &mut x.shape, &Shape::ALL, (ui.available_width() - 10.0).max(80.0));
        });
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Length");
        ui.add(DragValue::new(&mut x.length).speed(0.02).range(0.0..=100.0).max_decimals(3).suffix(if feet { " ft" } else { " m" }));
        ui.label("Run");
        ui.add(DragValue::new(&mut x.run).range(1..=2));
    });
    if catalog::lookup(&x.name).is_some_and(|e| e.about && (e.tool(feet, 1).length - x.length).abs() < 0.001) {
        ui.colored_label(warn(ui), "Typical length: check it");
    }
    ui.label("Description");
    ui.add(TextEdit::multiline(&mut x.text).hint_text(text).desired_width(f32::INFINITY).desired_rows(3));
    line(ui, "Standoff", &mut x.standoff);
    area(ui, "Parts and serial numbers", "", &mut x.parts, 2);
    area(ui, "Sensors", "Name and height above the tool's bottom, as in: GR 0.6", &mut x.sensors, 2);
}

/// True when a pipe is to be added.
fn sketch_ui(ui: &mut Ui, s: &mut Sketch) -> bool {
    line(ui, "Title", &mut s.title);
    line(ui, "Note below", &mut s.note);
    ui.horizontal(|ui| {
        label(ui, "Depths in");
        named(ui, "unit", &mut s.unit, &["m", "ft"], 60.0);
    });
    ui.horizontal(|ui| {
        label(ui, "Height on paper");
        inches(ui, &mut s.height, 1.5, 40.0);
    });
    ui.button("Add a pipe, hole or plug").clicked()
}

fn pipe_ui(ui: &mut Ui, p: &mut Pipe, unit: &str) {
    egui::Grid::new("pipe").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("What");
        choice(ui, "what", &mut p.what, &What::ALL, 130.0);
        ui.end_row();
        for (n, v) in [("From", &mut p.top), ("To", &mut p.bottom)] {
            ui.label(n);
            ui.add(DragValue::new(v).speed(1.0).max_decimals(2).suffix(format!(" {unit}")));
            ui.end_row();
        }
        for (n, v) in [("Outer diameter", &mut p.od), ("Inner diameter", &mut p.id)] {
            ui.label(n);
            ui.add(DragValue::new(v).speed(0.05).range(0.0..=60.0).suffix(" in"));
            ui.end_row();
        }
        ui.label("Label");
        ui.add(TextEdit::singleline(&mut p.name).desired_width(f32::INFINITY));
        ui.end_row();
    });
}

enum Add {
    Track,
    Note(f64),
}

fn log_ui(ui: &mut Ui, l: &mut Log, data: &[Section]) -> Option<Add> {
    source(ui, &mut l.data, data);
    line(ui, "Format name", &mut l.format);
    let range = data.iter().find(|s| s.name == l.data).or(data.first()).map(|s| s.range()).unwrap_or((0.0, 100.0));
    ui.horizontal_wrapped(|ui| {
        ui.label("Scale 1:");
        ui.add(DragValue::new(&mut l.scale).speed(5.0).range(5.0..=20000.0));
        for s in [200.0, 500.0, 1000.0, 240.0, 600.0] {
            if ui.small_button(format!("{s}")).clicked() {
                l.scale = s;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        limit(ui, "From", &mut l.top, range.0.round());
        limit(ui, "To", &mut l.bottom, range.1.round());
    });
    ui.checkbox(&mut l.repeat, "Curve names again below the log");
    ui.add_space(6.0);
    let mut add = None;
    ui.horizontal_wrapped(|ui| {
        if ui.button("Add a track").clicked() {
            add = Some(Add::Track);
        }
        if ui.button("Add a note").on_hover_text("Text in a box, such as TD @ 2533 m").clicked() {
            add = Some(Add::Note(((range.0 + range.1) / 2.0).round()));
        }
    });
    let tip = "Replaces the tracks with the usual ones for every curve";
    if ui.add_enabled(!data.is_empty(), egui::Button::new("Arrange all curves of the data")).on_hover_text(tip).clicked() {
        if let Some(s) = data.iter().find(|s| s.name == l.data).or(data.iter().max_by_key(|s| s.channels.len())) {
            l.tracks = arrange(s);
        }
    }
    add
}

/// Gives the place of a curve that was added.
fn track_ui(ui: &mut Ui, t: &mut Track, source: &str, data: &[Section]) -> Option<usize> {
    egui::Grid::new("track").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Grid");
        choice(ui, "grid", &mut t.grid, &Grid::ALL, 130.0);
        ui.end_row();
        ui.label("From");
        inches(ui, &mut t.left, 0.0, 8.0);
        ui.end_row();
        ui.label("To");
        inches(ui, &mut t.right, 0.25, 8.25);
        t.right = t.right.max(t.left + 50.0);
        ui.end_row();
    });
    ui.add_space(6.0);
    let names = channels(data, source);
    let mut add = None;
    egui::ComboBox::from_id_salt("add").selected_text("Add a curve, image or dips").width(200.0).height(360.0).show_ui(ui, |ui| {
        if ui.selectable_label(false, "(empty)").clicked() {
            add = Some(Trace::default());
        }
        for n in &names {
            if ui.selectable_label(false, n).clicked() {
                add = data.iter().filter(|s| source.is_empty() || s.name == source).find_map(|s| find(s, n)).map(trace);
            }
        }
    });
    t.traces.push(add?);
    Some(t.traces.len() - 1)
}

fn trace_ui(ui: &mut Ui, x: &mut Trace, names: &[String]) {
    fn row(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
        ui.label(name);
        ui.horizontal(add);
        ui.end_row();
    }
    egui::Grid::new("trace").num_columns(2).spacing([10.0, 7.0]).show(ui, |ui| {
        row(ui, "Drawn as", |ui| choice(ui, "draw", &mut x.draw, &Draw::ALL, 110.0));
        row(ui, "Channel", |ui| channel(ui, "channel", &mut x.channel, names, &[], 110.0));
        match x.draw {
            Draw::Fill => {
                row(ui, "Up to", |ui| channel(ui, "other", &mut x.other, names, &["left", "right"], 110.0));
                row(ui, "Pattern", |ui| named(ui, "pattern", &mut x.pattern, &PATTERNS.iter().map(|p| p.0).collect::<Vec<_>>(), 130.0));
            }
            Draw::Dips => row(ui, "Azimuth", |ui| channel(ui, "other", &mut x.other, names, &[], 110.0)),
            Draw::Image => row(ui, "Colours", |ui| named(ui, "palette", &mut x.palette, &PALETTES.iter().map(|p| p.0).collect::<Vec<_>>(), 130.0)),
            _ => {
                row(ui, "Line", |ui| {
                    choice(ui, "dash", &mut x.dash, &Dash::ALL, 90.0);
                    ui.add(DragValue::new(&mut x.width).range(1.0..=12.0).speed(0.1).prefix("width "));
                });
                if x.draw == Draw::Curve {
                    row(ui, "", |ui| {
                        ui.checkbox(&mut x.wrap, "Wrap").on_hover_text("Parts beyond the scale come back in from the other side");
                    });
                }
            }
        }
        if x.draw != Draw::Image {
            row(ui, "Colour", |ui| {
                ui.color_edit_button_srgb(&mut x.color);
            });
        }
        if x.draw != Draw::Fill {
            row(ui, "Scale", |ui| {
                number(ui, &mut x.left, 0.1);
                ui.label("to");
                number(ui, &mut x.right, 0.1);
                if x.left == x.right {
                    ui.weak("from the data");
                }
            });
        }
        row(ui, "Heading", |ui| {
            ui.add(TextEdit::singleline(&mut x.name).hint_text("as in the data").desired_width(150.0));
        });
    });
}

fn graph_ui(ui: &mut Ui, g: &mut Graph, data: &[Section]) {
    line(ui, "Title", &mut g.title);
    ui.horizontal_wrapped(|ui| {
        choice(ui, "plot", &mut g.plot, &Plot::ALL, 100.0);
        ui.color_edit_button_srgb(&mut g.color);
        ui.label("Size");
        inches(ui, &mut g.width, 1.0, 7.2);
        ui.label("×");
        inches(ui, &mut g.height, 1.0, 20.0);
    });
    source(ui, &mut g.data, data);
    let names = channels(data, &g.data);
    let one = matches!(g.plot, Plot::Histogram | Plot::Rose);
    for (name, a) in [("Across", &mut g.x), ("Up", &mut g.y)].into_iter().take(if one { 1 } else { 2 }) {
        ui.push_id(name, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(name);
                channel(ui, "channel", &mut a.channel, &names, &[], 110.0);
                if g.plot != Plot::Rose {
                    number(ui, &mut a.from, 0.1);
                    ui.label("to");
                    number(ui, &mut a.to, 0.1);
                    ui.checkbox(&mut a.log, "Log");
                }
            });
        });
    }
    ui.horizontal_wrapped(|ui| {
        let r = data.first().map(|s| s.range()).unwrap_or((0.0, 100.0));
        limit(ui, "Depth from", &mut g.top, r.0.round());
        limit(ui, "to", &mut g.bottom, r.1.round());
    });
    area(ui, "Values of your own", "Two numbers per line, instead of the channels.", &mut g.values, 4);
}
