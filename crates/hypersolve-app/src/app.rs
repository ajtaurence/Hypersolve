//! The window: the two ends of the problem along the top, the puzzle and its timeline
//! in the middle, and the search on the right.

use eframe::egui;
use hypersolve_core::Move;
use serde::{Deserialize, Serialize};

use crate::panels::ends::{self, Ends};
use crate::panels::facts::Details;
use crate::panels::paint::PaintPanel;
use crate::panels::paths::PathList;
use crate::panels::{results, settings, timeline::Timeline, undo_redo_keys};
use crate::problem::{Base, End, Problem, Query, after};
use crate::render::geometry::{Camera, Look, Projection, Style};
use crate::render::widget::{Controls, PuzzleView, View};
use crate::search::{self, Limits, Search, SolverSettings};
use crate::state::{Session, count_twists as twists, format_twists};

/// Settings kept between runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub camera: Camera,
    pub projection: Projection,
    pub style: Style,
    pub controls: Controls,
    pub solver: SolverSettings,
    pub limits: Limits,
}

impl Settings {
    fn view(&mut self) -> View<'_> {
        View {
            camera: &mut self.camera,
            projection: &self.projection,
            style: &self.style,
            controls: &self.controls,
        }
    }
}

const PROBLEM_KEY: &str = "problem";

/// What the puzzle in the middle shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// An end, being edited.
    End(End),
    /// A path from one end to the other, being played.
    Path,
}

impl Shown {
    /// Which of [`App::sessions`] it is.
    fn index(self) -> usize {
        match self {
            Shown::End(end) => end as usize,
            Shown::Path => End::ALL.len(),
        }
    }
}

pub struct App {
    settings: Settings,
    problem: Problem,
    shown: Shown,
    /// Painting the shown end's start, rather than twisting it.
    painting: bool,
    /// The twists of each end, with what can be undone, and those of the path.
    sessions: [Session; 3],
    search: Option<Search>,
    /// The path in the session, when one is shown.
    loaded: Option<Vec<Move>>,
    /// The problem it was written out for, since the same moves can need another rotation.
    loaded_for: Problem,
    /// Its colors, if From is open.
    look: Option<Look>,
    /// The path chosen from the list; the shortest until one is.
    picked: Option<Vec<Move>>,
    ends: Ends,
    timeline: Timeline,
    view: PuzzleView,
    paint: PaintPanel,
    details: Details,
    paths: PathList,
    details_of: Option<End>,
    help: bool,
    settings_open: bool,
    settings_page: settings::Page,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        search::set_context(&cc.egui_ctx);
        // Arrows (←, →) aren't in the default proportional font: fall back to Hack.
        let mut fonts = egui::FontDefinitions::default();
        if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            family.push("Hack".to_owned());
        }
        cc.egui_ctx.set_fonts(fonts);
        let storage = cc.storage;
        let mut app = App {
            settings: storage
                .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
                .unwrap_or_default(),
            problem: storage
                .and_then(|s| eframe::get_value(s, PROBLEM_KEY))
                .unwrap_or_default(),
            shown: Shown::End(End::From),
            painting: false,
            sessions: Default::default(),
            search: None,
            loaded: None,
            loaded_for: Problem::default(),
            look: None,
            picked: None,
            ends: Ends::default(),
            timeline: Timeline::default(),
            view: PuzzleView::default(),
            paint: PaintPanel::default(),
            details: Details::default(),
            paths: PathList::default(),
            details_of: None,
            help: false,
            settings_open: false,
            settings_page: settings::Page::default(),
        };
        if app.settings.solver.preload {
            search::preload(&app.settings.solver);
        }
        for end in End::ALL {
            let twists = &end.of(&app.problem).twists;
            app.sessions[end as usize].set_history(twists, twists.len());
        }
        app.show(app.shown);
        app
    }

    fn session(&self) -> &Session {
        &self.sessions[self.shown.index()]
    }

    fn session_mut(&mut self) -> &mut Session {
        &mut self.sessions[self.shown.index()]
    }

    /// Shows an end or the path, with the caret at the end of an end's twists, and at
    /// the start of a path.
    fn show(&mut self, what: Shown) {
        self.shown = what;
        self.timeline = Timeline::default();
        match what {
            Shown::End(end) => {
                let e = end.of(&self.problem);
                // Paint first.
                self.painting = e.base == Base::Painted && e.twists.is_empty();
                self.follow(end);
                let s = self.session_mut();
                s.jump(s.timeline().len());
                self.view.settle(&self.settings.camera);
            }
            Shown::Path => {
                self.painting = false;
                self.view.finish_all();
                self.load_path();
            }
        }
    }

    /// Brings an end's session in line with the problem, by an edit that can be undone. If
    /// there is no state to twist, it has to be painted.
    fn follow(&mut self, end: End) {
        let e = end.of(&self.problem);
        let s = &mut self.sessions[end as usize];
        match e.shown_start() {
            Ok(start) => s.set_start(start, e.base.name()),
            Err(_) => self.painting = true,
        }
        s.edit_to(&e.twists);
    }

    /// Puts the path to show in the session, at its start: From alone until there is
    /// one.
    fn load_path(&mut self) {
        self.loaded = self.path();
        self.loaded_for = self.problem.clone();
        let from = &self.problem.from;
        let Ok(start) = from.shown_start() else {
            return;
        };
        self.look = from.open_start().map(Look::painted);
        let mut session = Session::starting_at(after(start, &from.twists), "From");
        let route = self.loaded.as_ref().map(|m| self.problem.route(m));
        if let Some(Ok((start, path))) = route {
            self.look = self.problem.filled_in(&start);
            session.set_start(start, "From");
            session.set_history(&path, 0);
        }
        *self.session_mut() = session;
    }

    /// The path chosen, or the shortest found.
    fn path(&self) -> Option<Vec<Move>> {
        match &self.picked {
            Some(m) => Some(m.clone()),
            None => self.search.as_ref()?.status().paths.first().cloned(),
        }
    }

    /// What to search, or why the problem isn't ready for that.
    fn query(&self) -> Result<Query, String> {
        match self.ends.unreadable(&self.problem) {
            Some(e) => Err(e),
            None => self.problem.query(),
        }
    }

    fn find(&mut self) {
        let Ok(query) = self.query() else {
            return;
        };
        let s = &self.settings;
        // Stop the old search before starting the new one.
        self.search = None;
        self.search = Some(Search::start(query, &s.solver, &s.limits));
        self.picked = None;
        self.show(Shown::Path);
    }

    /// Whether the shown twists can be edited.
    fn editable(&self) -> bool {
        matches!(self.shown, Shown::End(_)) && !self.painting && self.start_error().is_none()
    }

    /// Why the shown end has no state to twist, if it hasn't.
    fn start_error(&self) -> Option<String> {
        match self.shown {
            Shown::End(end) => end.of(&self.problem).shown_start().err(),
            Shown::Path => None,
        }
    }

    /// The colors to show in place of a solved puzzle's, if an open end is shown or the path
    /// starts from one.
    fn look(&self) -> Option<Look> {
        match self.shown {
            Shown::End(end) => end.of(&self.problem).open_start().map(Look::painted),
            Shown::Path => self.look.clone(),
        }
    }

    /// Whether what is shown is a solved puzzle, rather than one with blanks.
    fn is_solved(&self) -> bool {
        let blank = self.look().is_some_and(|l| l.painting.contains(&None));
        !self.painting && !blank && self.session().is_solved()
    }

    /// Brings the session in line with the problem and search, which may have changed
    /// since last frame.
    fn sync(&mut self) {
        // Results answer the problem they were found for, however it is held.
        if let Some(s) = &self.search
            && self.problem.query().as_ref() != Ok(&s.query)
        {
            self.search = None;
            self.picked = None;
            if self.shown == Shown::Path {
                self.show(Shown::End(End::From));
            }
        }
        match self.shown {
            Shown::End(end) => {
                self.painting &= end.of(&self.problem).base == Base::Painted;
                self.follow(end);
            }
            Shown::Path => {
                if self.problem != self.loaded_for {
                    self.load_path();
                } else if self.path() != self.loaded {
                    // A shorter path arrived. It can wait if this one is being played.
                    if self.session().cursor() > 0 || self.timeline.playing {
                        self.picked.clone_from(&self.loaded);
                    } else {
                        self.load_path();
                    }
                }
            }
        }
    }

    /// Writes edits made in the view, timeline or by keys back into the end.
    fn write_back(&mut self) {
        if let Shown::End(end) = self.shown
            && self.editable()
        {
            let twists = self.sessions[end as usize].timeline();
            twists.clone_into(&mut end.of_mut(&mut self.problem).twists);
        }
    }

    /// Continues from the path's current step: it becomes From.
    fn use_step_as_from(&mut self) {
        let done = self.session().twists().to_vec();
        self.problem.from.twists.extend(done);
        self.show(Shown::End(End::From));
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Hypersolve");
            ui.separator();
            if ui
                .selectable_label(self.settings_open, "⚙ Settings")
                .clicked()
            {
                self.settings_open = !self.settings_open;
            }
            if ui
                .selectable_label(self.help, "❓ Help")
                .on_hover_text("F1")
                .clicked()
            {
                self.help = !self.help;
            }
        });
    }

    /// The line above the puzzle: what it shows, and what can be done with it.
    fn caption(&mut self, ui: &mut egui::Ui) {
        let session = self.session();
        let done = twists(session.twists());
        let all = twists(session.timeline());
        let at_end = !session.can_step_forward();
        ui.horizontal(|ui| {
            match self.shown {
                Shown::End(end) => {
                    let name = end.name();
                    let after = &end.of(&self.problem).twists;
                    ui.strong(if self.painting && !after.is_empty() {
                        // They aren't in the painting.
                        match twists(after) {
                            0 => format!("{name} before its rotation"),
                            1 => format!("{name} before its 1 twist"),
                            n => format!("{name} before its {n} twists"),
                        }
                    } else if self.painting || at_end {
                        name.to_owned()
                    } else if done < all {
                        format!("{name} after {done} of its {all} twists")
                    } else {
                        format!("{name} before its last rotation")
                    });
                    if end.of(&self.problem).base == Base::Painted {
                        ui.separator();
                        ui.selectable_value(&mut self.painting, true, "Paint");
                        ui.add_enabled_ui(self.start_error().is_none(), |ui| {
                            let twist = ui.selectable_value(&mut self.painting, false, "Twist");
                            if twist.changed() {
                                // Turning the camera to paint isn't a rotation.
                                self.view.settle(&self.settings.camera);
                            }
                        });
                    }
                }
                Shown::Path if self.loaded.is_none() => {
                    ui.strong("From");
                }
                Shown::Path => {
                    let s = if all == 1 { "" } else { "s" };
                    ui.strong(format!("Path, {all} twist{s}"));
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(format_twists(self.session().timeline()));
                    }
                    if ui
                        .button("Continue from here")
                        .on_hover_text("Add the twists so far to From")
                        .clicked()
                    {
                        self.use_step_as_from();
                    }
                }
            }
            if self.is_solved() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.colored_label(egui::Color32::from_rgb(80, 200, 120), "Solved");
                });
            }
        });
    }

    fn shortcuts(&mut self, ui: &egui::Ui) {
        use egui::{Key, Modifiers as M};
        if ui.input_mut(|i| i.consume_key(M::NONE, Key::F1)) {
            self.help = !self.help;
        }
        if ui.input_mut(|i| i.consume_key(M::COMMAND, Key::Enter)) {
            self.find();
        }
        if ui.ctx().egui_wants_keyboard_input() || self.painting {
            return;
        }
        let editable = self.editable();
        let s = &mut self.sessions[self.shown.index()];
        let t = &mut self.timeline;
        let edited = ui.input_mut(|i| {
            let mut edited = false;
            let forward = i.consume_key(M::NONE, Key::ArrowRight);
            let back = i.consume_key(M::NONE, Key::ArrowLeft);
            if forward || back {
                t.playing = false;
            }
            if back {
                s.step_back();
            }
            if forward {
                s.step_forward();
            }
            if editable {
                let (undo, redo) = undo_redo_keys(i);
                let backspace = i.consume_key(M::NONE, Key::Backspace);
                let delete = i.consume_key(M::NONE, Key::Delete);
                edited = undo || redo || backspace || delete;
                if edited {
                    t.playing = false;
                }
                if undo {
                    s.undo();
                }
                if redo {
                    s.redo();
                }
                if (backspace || delete) && !t.delete_selection(s) {
                    if backspace {
                        s.delete_before();
                    } else {
                        s.delete_after();
                    }
                }
            }
            if i.consume_key(M::NONE, Key::Home) {
                t.playing = false;
                s.jump(0);
            }
            if i.consume_key(M::NONE, Key::End) {
                t.playing = false;
                s.jump(s.timeline().len());
            }
            if i.consume_key(M::NONE, Key::Space) {
                t.toggle_play(s);
            }
            edited
        });
        let copy = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        if copy && let Some(text) = t.selection_text(s) {
            ui.ctx().copy_text(text);
        }
        if edited {
            // Before the ends are drawn, and may be typed in.
            self.write_back();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(ui);

        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        let shown = match self.shown {
            Shown::End(end) => Some(end),
            Shown::Path => None,
        };
        let action = egui::Panel::top("ends")
            .show(ui, |ui| {
                ui.add_space(4.0);
                let a = self.ends.ui(ui, &mut self.problem, shown);
                ui.add_space(4.0);
                a
            })
            .inner;
        match action {
            Some(ends::Action::Show(end)) => self.show(Shown::End(end)),
            Some(ends::Action::Swap) => {
                self.problem.swap();
                self.sessions.swap(0, 1);
                self.paint.swap();
                self.show(Shown::End(End::From));
            }
            Some(ends::Action::Shorten(end)) => {
                self.problem.shorten(end);
                self.find();
            }
            Some(ends::Action::Reach(end)) => {
                self.problem.reach(end);
                self.find();
            }
            Some(ends::Action::Details(end)) => self.details_of = Some(end),
            None => {}
        }

        // Before the results, which must be for the problem as it is now.
        self.sync();
        let query = self.query();
        let action = egui::Panel::right("search")
            .resizable(true)
            .default_size(300.0)
            .min_size(230.0)
            .show(ui, |ui| {
                results::ui(
                    ui,
                    &self.problem,
                    query,
                    &mut self.settings,
                    self.search.as_ref(),
                    self.picked.as_deref(),
                    &mut self.paths,
                )
            })
            .inner;
        match action {
            Some(results::Action::Find) => self.find(),
            Some(results::Action::Stop) => {
                if let Some(s) = &self.search {
                    s.stop();
                }
            }
            Some(results::Action::Pick(m)) => {
                self.picked = Some(m);
                self.show(Shown::Path);
            }
            None => {}
        }

        let editable = self.editable();
        self.timeline.editable = editable;
        if !self.painting && (editable || !self.session().timeline().is_empty()) {
            egui::Panel::bottom("timeline")
                .resizable(false)
                .show(ui, |ui| {
                    self.timeline.ui(ui, &mut self.sessions[self.shown.index()])
                });
        }
        let look = self.look();
        egui::CentralPanel::default().show(ui, |ui| {
            self.caption(ui);
            if let (Shown::End(end), true) = (self.shown, self.painting) {
                let other = end.other();
                let other = (other.name(), other.of(&self.problem).look());
                let e = end.of_mut(&mut self.problem);
                self.paint.ui(
                    ui,
                    end,
                    other,
                    &mut e.painting,
                    &mut e.live_fill,
                    self.settings.view(),
                );
                return;
            }
            let (view, session) = (self.settings.view(), &mut self.sessions[self.shown.index()]);
            self.view.ui(ui, session, view, editable, look.as_ref());
        });
        if self.painting {
            self.timeline.playing = false;
        }
        self.timeline.tick(
            &ctx,
            &mut self.sessions[self.shown.index()],
            self.view.is_idle(),
        );
        self.write_back();
        self.windows(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
        eframe::set_value(storage, PROBLEM_KEY, &self.problem);
    }
}

impl App {
    /// The Settings, Details and Help windows.
    fn windows(&mut self, ctx: &egui::Context) {
        egui::Window::new("Settings")
            .collapsible(false)
            .open(&mut self.settings_open)
            .default_width(420.0)
            .default_height(600.0)
            .vscroll(true)
            .show(ctx, |ui| {
                settings::ui(ui, &mut self.settings, &mut self.settings_page)
            });
        if let Some(end) = self.details_of {
            let mut open = true;
            egui::Window::new(format!("Details of {}", end.name()))
                .id(egui::Id::unique("details window"))
                .collapsible(false)
                .open(&mut open)
                .show(ctx, |ui| self.details.ui(ui, end.of(&self.problem)));
            if !open {
                self.details_of = None;
            }
        }
        crate::panels::help::window(ctx, &mut self.help);
    }
}

/// Helpers for `screens.rs`.
#[cfg(test)]
impl App {
    pub fn problem(&mut self) -> &mut Problem {
        &mut self.problem
    }

    pub fn shown_state(&self) -> hypersolve_core::oracle::Oracle {
        *self.session().oracle()
    }

    pub fn searching(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(|s| s.status().is_running())
    }

    /// Has the search find `path`.
    pub fn find_path(&self, path: &[Move]) {
        self.search.as_ref().expect("a search").add(path);
    }

    /// The stickers of the shown puzzle, with those that are pale left out.
    pub fn shown_colors(&self) -> hypersolve_core::stickers::Painting {
        let look = self.look();
        let colors = self.session().oracle();
        let pale = |i| look.as_ref().is_some_and(|l| l.pale[i]);
        let mut out = [None; 64];
        for (i, color) in hypersolve_core::oracle::Oracle::SOLVED
            .stickers()
            .into_iter()
            .enumerate()
        {
            out[hypersolve_core::stickers::place(colors, i)] = (!pale(i)).then_some(color);
        }
        out
    }

    pub fn settings(&mut self) -> &mut Settings {
        &mut self.settings
    }
}
