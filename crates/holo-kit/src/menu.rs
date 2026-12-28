//! The small menu of a character mod. What is chosen here (but for on and off) is written into the
//! settings file, and read from there like any other change.

use std::cell::RefCell;
use std::rc::Rc;

use viper::face_morph::{self, Expression};
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::{Error, Game, Result};

use crate::character::{model_label, Character, Lead};
use crate::glue;

const MAIN: u32 = 1;
const MODELS: u32 = 2;
const FACES: u32 = 3;
const GESTURES: u32 = 4;

pub struct CharacterMenu {
    of: Rc<RefCell<Character>>,
    /// The files on the models page.
    files: Vec<String>,
    /// The expressions on the faces page: those the model on now can show.
    faces: Vec<&'static Expression>,
}

impl CharacterMenu {
    pub fn new(of: Rc<RefCell<Character>>) -> Self {
        Self { of, files: Vec::new(), faces: Vec::new() }
    }

    fn main(&self) -> Vec<Row> {
        let c = self.of.borrow();
        let lead = model_label(c.lead.model);
        let he = c.lead.he;
        let mut rows = vec![
            Row::toggle(c.lead.name, c.enabled).description(format!("Whether {lead} is drawn as {}. Until the game is closed; the switch for good is in PengVIn's Mods tab.", c.lead.name)),
            Row::submenu("Outfit").detail(label(c.lead, &c.glb)).description("Changes at once. Every .glb file in the mod's models folder can be chosen."),
            if face_morph::has_shapes() {
                Row::submenu("Facial expression").detail(face_morph::shown().label).description("Stays until another is chosen. Blinking and talking go on.")
            } else {
                Row::action("Facial expression").detail("not with this model").description("There are no face shapes (a .morph file) beside this model.")
            },
            Row::toggle("Hair, ears and clothes move", viper::skin_slots::PHYSICS.load(std::sync::atomic::Ordering::Relaxed)),
            Row::toggle("Sits down when bored", crate::temper::SITS.load(std::sync::atomic::Ordering::Relaxed)).description(format!("After a minute and a half of standing about. {} gets up at the first touch of the controls.", if he { "He" } else { "She" })),
            Row::toggle(if he { "His own small sounds" } else { "Her own small sounds" }, crate::sounds::VOLUME.load(std::sync::atomic::Ordering::Relaxed) > 0).description(if he { "His boots, sitting down. How loud: `sounds` in the settings file." } else { "Her boots, the swish of her tail, sitting down, combing. How loud: `sounds` in the settings file." }),
            if crate::look::HAS_MIAMI.load(std::sync::atomic::Ordering::Relaxed) {
                Row::toggle("Miami mode", crate::look::MIAMI.load(std::sync::atomic::Ordering::Relaxed)).description("Made for the light down here: shine on the hair, warmer skin, soft shadows. Gone for a moment while it is put on.")
            } else {
                Row::action("Miami mode").detail("not with this model").description("There is no .miami.tex and .miami.surf beside this model.")
            },
        ];
        // (Last: the rows are told apart by their number, and these two by one being a page and the other a switch.)
        if !viper::skin_slots::GESTURES.lock().is_empty() {
            rows.push(Row::submenu("Gestures").description("What to do now. Only standing still, with nothing in hand."));
        }
        if crate::character::wagon_there() {
            rows.push(Row::toggle("Comes along with the wagon", c.companion.wanted).description("While the other lead is played."));
        }
        rows
    }

    fn choose(&self, g: &Game<'_>, key: &str, value: &str) {
        if !self.of.borrow_mut().write_setting(key, value) {
            let _ = g.notify("The settings file could not be written");
        }
    }

    fn refresh(&self, menu: &mut Menu) {
        let rows = self.main();
        if let Some(p) = menu.page_mut() {
            let rows = match p.id {
                MAIN => rows,
                FACES => face_rows(&self.faces),
                _ => return,
            };
            if p.rows != rows {
                p.set_rows(rows);
            }
        }
    }
}

/// The expressions, the one she has marked.
fn face_rows(faces: &[&'static Expression]) -> Vec<Row> {
    faces.iter().map(|e| Row::action(e.label).detail(if e.id == face_morph::shown().id { "chosen" } else { "" })).collect()
}

/// What an outfit is called; a file of the user's own by its name.
fn label(lead: &Lead, file: &str) -> String {
    lead.outfits.iter().find(|o| o.1.eq_ignore_ascii_case(file)).map_or_else(|| file.to_string(), |o| o.0.to_string())
}

/// The model files, the lead's own outfits first.
fn models(lead: &Lead) -> Vec<String> {
    let Some(dir) = glue::model_path("").and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
    let mut v: Vec<String> = dir.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.to_ascii_lowercase().ends_with(".glb") && !n.starts_with("Cart06")).collect();
    v.sort_by_key(|n| (lead.outfits.iter().position(|o| o.1.eq_ignore_ascii_case(n)).unwrap_or(usize::MAX), n.to_ascii_lowercase()));
    v
}

impl MenuHandler for CharacterMenu {
    fn open(&mut self, g: &Game<'_>) -> Result<Page> {
        if glue::menu_elsewhere() || !self.of.borrow().is_meant(g) {
            return Err(Error::Busy);
        }
        glue::menu_is_open(true);
        Ok(Page::new(MAIN, self.of.borrow().lead.name, self.main()))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        match event {
            Event::Toggled { page: MAIN, row: 0, on } => self.of.borrow_mut().set_enabled(g, on),
            Event::Toggled { page: MAIN, row: 3, on } => self.choose(g, "physics", if on { "true" } else { "false" }),
            Event::Toggled { page: MAIN, row: 4, on } => self.choose(g, "sits", if on { "true" } else { "false" }),
            Event::Toggled { page: MAIN, row: 5, on } => self.choose(g, "sounds", if on { "0.6" } else { "false" }),
            Event::Toggled { page: MAIN, row: 6, on } => self.choose(g, "miami", if on { "true" } else { "false" }),
            Event::Toggled { page: MAIN, row: 7.., on } => self.choose(g, "cart_companion", if on { "true" } else { "false" }),
            Event::Selected { page: MAIN, row: 1 } => {
                let lead = self.of.borrow().lead;
                self.files = models(lead);
                let rows = if self.files.is_empty() { vec![Row::action("No models there")] } else { self.files.iter().map(|f| Row::action(label(lead, f))).collect() };
                menu.push(Page::new(MODELS, "Outfit", rows));
            }
            Event::Selected { page: MAIN, row: 2 } if face_morph::has_shapes() => {
                self.faces = face_morph::offered();
                let mut page = Page::new(FACES, "Facial expression", face_rows(&self.faces));
                page.select(self.faces.iter().position(|e| e.id == face_morph::shown().id).unwrap_or(0));
                menu.push(page);
            }
            Event::Selected { page: MAIN, row: 7 } => {
                let rows = viper::skin_slots::GESTURES.lock().iter().map(|n| Row::action(n.0.as_str())).collect();
                menu.push(Page::new(GESTURES, "Gestures", rows));
            }
            Event::Selected { page: GESTURES, row } => {
                use std::sync::atomic::Ordering::Relaxed;
                use viper::skin_slots::{STYLE_ARMS, STYLE_WEIGHT, WISH};
                if STYLE_WEIGHT.load(Relaxed) == 0 || STYLE_ARMS.load(Relaxed) == 0 {
                    g.notify("Not now: only standing on the ground, with nothing in hand")?;
                } else {
                    WISH.store(row as u32 + 1, Relaxed);
                }
            }
            Event::Selected { page: MODELS, row } => {
                if let Some(f) = self.files.get(row) {
                    self.choose(g, "model", &format!("\"{f}\""));
                    g.notify(&label(self.of.borrow().lead, f))?;
                }
            }
            Event::Selected { page: FACES, row } => {
                if let Some(e) = self.faces.get(row) {
                    self.choose(g, "facial_preset", &format!("\"{}\"", e.id));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn closed(&mut self, _: &Game<'_>) {
        glue::menu_is_open(false);
    }

    fn tick(&mut self, _: &Game<'_>, menu: &mut Menu) {
        if menu.is_open() {
            glue::menu_is_open(true);
        }
        self.refresh(menu);
    }
}
