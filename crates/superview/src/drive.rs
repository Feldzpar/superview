//! Scripted input for testing the real window: set SUPERVIEW_SCRIPT to a text file with one
//! command per line. Does nothing otherwise.
//!
//! ```text
//! wait <frames>          click <x> <y>            double <x> <y>
//! move <x> <y>           drag <x0> <y0> <x1> <y1> type <text>
//! key [ctrl+]<Name>      copy | cut | paste       shot <file.png>    quit
//! ```

use std::collections::VecDeque;

use eframe::egui::{self, pos2, Event, Key, Modifiers, PointerButton, Pos2};

enum Step {
    Events(Vec<Event>),
    Shot(String),
    Quit,
}

pub struct Driver {
    steps: VecDeque<Step>,
    waiting_for: Option<String>,
}

impl Driver {
    pub fn from_env() -> Option<Driver> {
        let text = crate::sys::fs::read_to_string(std::env::var_os("SUPERVIEW_SCRIPT")?).ok()?;
        let mut steps = VecDeque::new();
        let idle = |s: &mut VecDeque<Step>, n: usize| (0..n).for_each(|_| s.push_back(Step::Events(vec![])));
        let button = |p: Pos2, pressed: bool| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for line in text.lines() {
            let (cmd, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
            let n: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            let at = |i: usize| pos2(n.get(i).copied().unwrap_or(0.0), n.get(i + 1).copied().unwrap_or(0.0));
            match cmd {
                "wait" => idle(&mut steps, n.first().copied().unwrap_or(1.0) as usize),
                "move" => steps.push_back(Step::Events(vec![Event::PointerMoved(at(0))])),
                "click" | "double" => {
                    steps.push_back(Step::Events(vec![Event::PointerMoved(at(0))]));
                    for _ in 0..if cmd == "double" { 2 } else { 1 } {
                        steps.push_back(Step::Events(vec![button(at(0), true)]));
                        steps.push_back(Step::Events(vec![button(at(0), false)]));
                    }
                }
                "drag" => {
                    let (a, b) = (at(0), at(2));
                    steps.push_back(Step::Events(vec![Event::PointerMoved(a)]));
                    steps.push_back(Step::Events(vec![button(a, true)]));
                    for i in 1..=6 {
                        steps.push_back(Step::Events(vec![Event::PointerMoved(a + (b - a) * (i as f32 / 6.0))]));
                    }
                    steps.push_back(Step::Events(vec![button(b, false)]));
                }
                "type" => steps.push_back(Step::Events(vec![Event::Text(rest.to_string())])),
                "copy" => steps.push_back(Step::Events(vec![Event::Copy])),
                "cut" => steps.push_back(Step::Events(vec![Event::Cut])),
                "paste" => steps.push_back(Step::Events(vec![Event::Paste("text".into())])),
                "key" => {
                    let (ctrl, name) = match rest.strip_prefix("ctrl+") {
                        Some(n) => (true, n),
                        None => (false, rest),
                    };
                    if let Some(key) = Key::from_name(name) {
                        let modifiers = if ctrl { Modifiers { ctrl: true, command: true, ..Modifiers::NONE } } else { Modifiers::NONE };
                        for pressed in [true, false] {
                            steps.push_back(Step::Events(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]));
                        }
                    }
                }
                "shot" => {
                    idle(&mut steps, 25); // let hover and popup animations settle
                    steps.push_back(Step::Shot(rest.to_string()));
                }
                "quit" => steps.push_back(Step::Quit),
                _ => {}
            }
            idle(&mut steps, 2);
        }
        Some(Driver { steps, waiting_for: None })
    }

    /// Feed the next step into this frame's input.
    pub fn frame(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        ctx.request_repaint();
        // the real mouse must not disturb a scripted run
        raw.events.retain(|e| matches!(e, Event::Screenshot { .. }));
        raw.focused = true;
        if let Some(file) = &self.waiting_for {
            for e in &raw.events {
                if let Event::Screenshot { image, .. } = e {
                    if let Ok(f) = crate::sys::fs::File::create(file) {
                        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), image.width() as u32, image.height() as u32);
                        enc.set_color(png::ColorType::Rgba);
                        if let Ok(mut w) = enc.write_header() {
                            let data: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                            let _ = w.write_image_data(&data);
                        }
                    }
                    self.waiting_for = None;
                    break;
                }
            }
            return;
        }
        match self.steps.pop_front() {
            Some(Step::Events(ev)) => {
                if let Some(Event::Key { modifiers, .. }) = ev.first() {
                    raw.modifiers = *modifiers;
                }
                raw.events.extend(ev);
            }
            Some(Step::Shot(file)) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
                self.waiting_for = Some(file);
            }
            Some(Step::Quit) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            None => {}
        }
    }
}
