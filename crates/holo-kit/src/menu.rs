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
const DEPRECATED: u32 = 5;

pub struct CharacterMenu {
    of: Rc<RefCell<Character>>,
    /// The files on the models page, and on the page of the deprecated ones.
    files: Vec<String>,
    old: Vec<String>,
    /// The expressions on the faces page: those the model on now can show.
    faces: Vec<&'static Expression>,
}

impl CharacterMenu {
    pub fn new(of: Rc<RefCell<Character>>) -> Self {
        Self { of, files: Vec::new(), old: Vec::new(), faces: Vec::new() }
    }

    fn main(&self) -> Vec<Row> {
        let c = self.of.borrow();
        let lead = model_label(c.lead.model);
        let he = c.lead.he;
        let mut rows = vec![
            Row::toggle(c.lead.name, c.enabled).description(format!("Whether {lead} is drawn as {}. Until the game is closed; {}.", c.lead.name, if viper_rt::win32::host_input() {
                "EngineHook's own play.cmd always starts without mods"
            } else {
                "the switch for good is in PengVIn's Mods tab"
            })),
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
                // (Which one is worn. The last row of the outfits is the way to the deprecated ones.)
                MODELS | DEPRECATED => {
                    let c = self.of.borrow();
                    let mut now = outfit_rows(c.lead, if p.id == MODELS { &self.files } else { &self.old }, &c.glb);
                    now.extend(p.rows.iter().skip(now.len()).cloned());
                    now
                }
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
    lead.outfits.iter().chain(lead.deprecated).find(|o| o.1.eq_ignore_ascii_case(file)).map_or_else(|| file.to_string(), |o| o.0.to_string())
}

/// The model files that are there: the lead's outfits, and the deprecated ones.
fn models(lead: &Lead) -> (Vec<String>, Vec<String>) {
    let Some(dir) = glue::model_path("").and_then(|d| std::fs::read_dir(d).ok()) else { return Default::default() };
    let v = dir.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.to_ascii_lowercase().ends_with(".glb") && !n.starts_with("Cart06")).collect();
    in_order(lead, v)
}

/// Both in the order the lead has them in; files without a name there are deprecated too, after the others.
fn in_order(lead: &Lead, files: Vec<String>) -> (Vec<String>, Vec<String>) {
    let at = |of: &[(&str, &str)], n: &str| of.iter().position(|o| o.1.eq_ignore_ascii_case(n));
    let (mut new, mut old): (Vec<_>, Vec<_>) = files.into_iter().partition(|n| at(lead.outfits, n).is_some());
    new.sort_by_key(|n| at(lead.outfits, n));
    old.sort_by_key(|n| (at(lead.deprecated, n).unwrap_or(usize::MAX), n.to_ascii_lowercase()));
    (new, old)
}

/// The rows for these files, the one that is worn marked.
fn outfit_rows(lead: &Lead, files: &[String], worn: &str) -> Vec<Row> {
    files.iter().map(|f| Row::action(label(lead, f)).detail(if f.eq_ignore_ascii_case(worn) { "worn" } else { "" })).collect()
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
                let (lead, worn) = { let c = self.of.borrow(); (c.lead, c.glb.clone()) };
                (self.files, self.old) = models(lead);
                let mut rows = outfit_rows(lead, &self.files, &worn);
                if !self.old.is_empty() {
                    let worn = self.old.iter().any(|f| f.eq_ignore_ascii_case(&worn));
                    rows.push(Row::submenu("Deprecated").detail(if worn { "worn" } else { "" }).description("Older models that the ones above have replaced, and any other files in the models folder."));
                }
                if rows.is_empty() {
                    rows.push(Row::action("No models there"));
                }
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
            Event::Selected { page: MODELS, row } if row == self.files.len() && !self.old.is_empty() => {
                let c = self.of.borrow();
                menu.push(Page::new(DEPRECATED, "Deprecated", outfit_rows(c.lead, &self.old, &c.glb)));
            }
            Event::Selected { page: page @ (MODELS | DEPRECATED), row } => {
                if let Some(f) = if page == MODELS { &self.files } else { &self.old }.get(row) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outfits_come_in_the_leads_order_and_the_rest_is_deprecated() {
        let lead = Lead { outfits: &[("Fine", "B.glb"), ("Plain", "A.glb")], deprecated: &[("Old", "Z.glb")], ..crate::character::tests::HOLO };
        let files = ["test2.glb", "a.glb", "Z.glb", "B.glb", "Test1.glb"].map(String::from).to_vec();
        let (new, old) = in_order(&lead, files);
        assert_eq!(new, ["B.glb", "a.glb"]);
        assert_eq!(old, ["Z.glb", "Test1.glb", "test2.glb"]);
        assert_eq!([&new[1], &old[0], &old[1]].map(|f| label(&lead, f)), ["Plain", "Old", "Test1.glb"]);
        // One of the lead's files that isn't there is simply left out.
        assert_eq!(in_order(&lead, vec!["A.glb".into()]), (vec!["A.glb".to_string()], vec![]));
    }
}
