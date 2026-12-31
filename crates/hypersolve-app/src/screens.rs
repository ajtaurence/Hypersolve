//! The whole window in a few states, driven by clicks and rendered without a window,
//! to look at the layout: `cargo test -p hypersolve-app screens -- --ignored` writes
//! them to `target/screens/`.

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use hypersolve_core::Move;
use hypersolve_core::notation::parse_sequence;
use hypersolve_core::stickers::Painting;

use crate::app::App;
use crate::panels::paths::PathList;
use crate::problem::Problem;

fn harness() -> Harness<'static, App> {
    Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_eframe(|cc| App::new(cc))
}

fn settle(h: &mut Harness<'_, App>) {
    for _ in 0..8 {
        h.step();
    }
}

fn save(h: &mut Harness<'_, App>, name: &str) {
    settle(h);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screens");
    std::fs::create_dir_all(&dir).unwrap();
    let image = h.render().expect("rendered");
    image.save(dir.join(format!("{name}.png"))).unwrap();
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    settle(h);
}

fn finish(h: &mut Harness<'_, App>) {
    while h.state().searching() {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    settle(h);
}

/// The window without solvers, so nothing is loaded.
fn plain() -> Harness<'static, App> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_eframe(|cc| App::new(cc));
    let solver = &mut h.state_mut().settings().solver;
    (solver.fast, solver.optimal) = (false, false);
    settle(&mut h);
    h
}

/// Types into an end's box in place of what is there.
fn retype(h: &mut Harness<'_, App>, end: usize, text: &str) {
    h.get_all_by_role(egui::accesskit::Role::TextInput)
        .nth(end)
        .unwrap()
        .click();
    settle(h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    settle(h);
    h.get_all_by_role(egui::accesskit::Role::TextInput)
        .nth(end)
        .unwrap()
        .type_text(text);
    settle(h);
}

/// Text that isn't twists must not start a search for the twists before it.
#[test]
fn unreadable_twists_are_not_searched() {
    let mut h = plain();
    let find = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
        settle(h);
        h.query_by_label("Paths between the two states show up here.")
            .is_none()
    };
    retype(&mut h, 0, "RU IF2");
    assert_eq!(h.state_mut().problem().from.twists.len(), 2);
    retype(&mut h, 0, "RU IF2 Q");
    assert!(h.query_by_label("From: the twists can't be read").is_some());
    assert!(!find(&mut h));
    // It goes along when the ends are swapped.
    h.state_mut().problem().to.twists = parse_sequence("UF").unwrap();
    settle(&mut h);
    click(&mut h, "⇄");
    assert!(h.query_by_label("To: the twists can't be read").is_some());
    // Shortening either end would replace it.
    for shorten in h.get_all_by_label("Shorten") {
        assert!(shorten.accesskit_node().is_disabled());
    }
    retype(&mut h, 1, "RU IF2 LB");
    assert!(find(&mut h));
}

/// A scramble is checked by comparing its twists with its seed.
#[test]
fn a_scramble_is_checked_against_its_seed() {
    const SAME: &str = "From and To are the same state";
    let line = include_str!("../../hypersolve/tests/fixtures/scrambles.txt")
        .lines()
        .find(|l| !l.starts_with('#'))
        .unwrap();
    let mut fields = line.splitn(3, ' ');
    let (seed, twists) = (fields.next().unwrap(), fields.nth(1).unwrap());

    let mut h = plain();
    assert!(h.query_by_label(SAME).is_some());
    h.get_all_by_label("Random").nth(1).unwrap().click();
    settle(&mut h);
    retype(&mut h, 0, twists);
    assert!(h.query_by_label(SAME).is_none());
    // To's boxes are its seed, then its twists.
    retype(&mut h, 1, seed);
    assert!(h.query_by_label(SAME).is_some());
    retype(&mut h, 1, "0g");
    assert!(h.query_by_label(SAME).is_none());
    assert!(h.query_by_label("To: the seed can't be read").is_some());
    // A new one replaces what can't be read.
    click(&mut h, "New");
    assert!(h.query_by_label("To: the seed can't be read").is_none());

    // Text that can't be read hides results for what was read before it.
    let find = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
        settle(h);
    };
    find(&mut h);
    assert!(h.query_by_label("Distance").is_some());
    retype(&mut h, 1, "0g");
    assert!(h.query_by_label("Distance").is_none());

    // It is forgotten once out of sight.
    h.get_all_by_label("Solved").nth(1).unwrap().click();
    settle(&mut h);
    h.get_all_by_label("Random").nth(1).unwrap().click();
    settle(&mut h);
    assert!(h.query_by_label("To: the seed can't be read").is_none());
}

/// Undoing typing in a box doesn't bring back what the other box held.
#[test]
fn what_was_typed_goes_along_with_a_swap() {
    let mut h = plain();
    retype(&mut h, 0, "RU");
    retype(&mut h, 1, "LF IF2");
    click(&mut h, "⇄");
    h.get_all_by_role(egui::accesskit::Role::TextInput)
        .next()
        .unwrap()
        .click();
    settle(&mut h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    settle(&mut h);
    // It goes back to before what it has now was typed.
    assert!(h.state_mut().problem().from.twists.is_empty());
}

/// Showing the other end, swapping and shortening keep an end's edits undoable.
#[test]
fn edits_can_be_undone_after_looking_elsewhere() {
    let mut h = plain();
    let undo = |h: &mut Harness<'_, App>| {
        h.get_by_label("Undo").click();
        settle(h);
    };
    let show = |h: &mut Harness<'_, App>, end: &str| {
        h.get_by_role_and_label(egui::accesskit::Role::Button, end)
            .click();
        settle(h);
    };
    let twists = |h: &mut Harness<'_, App>| {
        let p = h.state_mut().problem();
        [&p.from, &p.to].map(|e| e.twists.len())
    };
    h.state_mut().problem().from.twists = parse_sequence("RU IF2").unwrap();
    settle(&mut h);
    h.state_mut().problem().from.twists = parse_sequence("RU IF2 LB").unwrap();
    settle(&mut h);
    show(&mut h, "To");
    show(&mut h, "From");
    undo(&mut h);
    assert_eq!(twists(&mut h), [2, 0]);

    // Where the caret is.
    h.key_press(egui::Key::ArrowLeft);
    settle(&mut h);
    assert!(h.query_by_label("From after 1 of its 2 twists").is_some());

    h.get_all_by_label("Shorten").next().unwrap().click();
    settle(&mut h);
    assert_eq!(twists(&mut h), [0, 2]);
    show(&mut h, "From");
    undo(&mut h);
    assert_eq!(twists(&mut h), [2, 2]);

    // The histories go along when the ends are swapped.
    undo(&mut h);
    assert_eq!(twists(&mut h), [0, 2]);
    click(&mut h, "⇄");
    assert_eq!(twists(&mut h), [2, 0]);
    show(&mut h, "To");
    h.get_by_label("Redo").click();
    settle(&mut h);
    assert_eq!(twists(&mut h), [2, 2]);
}

/// Tab goes through the paths found, past those in view.
#[test]
fn the_keyboard_reaches_every_path() {
    let paths: Vec<Vec<Move>> = (0..200u8)
        .map(|i| vec![Move::new(i % 92).unwrap(), Move::new(i / 92).unwrap()])
        .collect();
    let last = paths[199].clone();
    let mut list = PathList::default();
    let mut picked = None;
    let mut h = Harness::builder()
        .with_size(egui::vec2(300.0, 200.0))
        .build_ui(|ui| {
            let shown = list.ui(ui, &Problem::default(), &paths, None);
            picked = shown.or(picked.take());
        });
    // Copy all, then the paths.
    for _ in 0..=200 {
        h.key_press(egui::Key::Tab);
        for _ in 0..3 {
            h.step();
        }
    }
    h.key_press(egui::Key::Enter);
    h.step();
    drop(h);
    assert_eq!(picked, Some(last));
}

/// Drags the view halfway round.
fn half_turn(h: &mut Harness<'_, App>) {
    let half = std::f32::consts::PI;
    h.state_mut()
        .settings()
        .camera
        .drag([half, 0.0].into(), 1.0);
}

/// Drags the puzzle a quarter turn round with the pointer.
fn drag_quarter_turn(h: &mut Harness<'_, App>) {
    let speed = h.state_mut().settings().controls.orbit_speed;
    let from = egui::pos2(300.0, 450.0);
    let events = [0.0, 45.0, 90.0].map(|angle| from + egui::vec2(angle / speed, 0.0));
    h.drag_at(events[0]);
    h.step();
    for at in events {
        h.hover_at(at);
        h.step();
    }
    h.drop_at(events[2]);
    settle(h);
}

/// Orbiting while painting leaves no rotation in the twists.
#[test]
fn turning_a_painting_records_nothing() {
    let mut h = plain();
    let solved = hypersolve_core::Puzzle::SOLVED.stickers();
    h.state_mut().problem().from.painting = solved.map(Some);
    h.get_all_by_label("Painted").next().unwrap().click();
    settle(&mut h);
    click(&mut h, "Paint");
    half_turn(&mut h);
    settle(&mut h);
    click(&mut h, "Twist");
    assert!(h.state_mut().problem().from.twists.is_empty());
    // While twisting, it does.
    drag_quarter_turn(&mut h);
    let turned = h.state_mut().problem().from.twists.clone();
    assert_eq!(turned.len(), 1);
    // Unless there are twists after the caret.
    h.key_press(egui::Key::ArrowLeft);
    settle(&mut h);
    drag_quarter_turn(&mut h);
    assert_eq!(h.state_mut().problem().from.twists, turned);
    // Going on past the first turn, the next is another edit.
    h.key_press(egui::Key::End);
    settle(&mut h);
    drag_quarter_turn(&mut h);
    assert_ne!(h.state_mut().problem().from.twists, turned);
    click(&mut h, "Undo");
    assert_eq!(h.state_mut().problem().from.twists, turned);
}

/// Twists typed while the painting under them isn't finished are kept.
#[test]
fn twists_can_change_under_an_unfinished_painting() {
    let mut h = plain();
    let uf = parse_sequence("UF").unwrap();
    h.state_mut().problem().from.twists = parse_sequence("RU").unwrap();
    settle(&mut h);
    h.get_all_by_label("Painted").next().unwrap().click();
    settle(&mut h);
    h.state_mut().problem().from.twists.clone_from(&uf);
    settle(&mut h);
    for end in ["To", "From"] {
        h.get_by_role_and_label(egui::accesskit::Role::Button, end)
            .click();
        settle(&mut h);
    }
    let solved = hypersolve_core::Puzzle::SOLVED.stickers();
    h.state_mut().problem().from.painting = solved.map(Some);
    settle(&mut h);
    click(&mut h, "Twist");
    assert_eq!(h.state_mut().problem().from.twists, uf);
}

/// Either end may be left partly open, and twisted like that.
#[test]
fn an_end_can_be_painted_in_part() {
    let mut h = plain();
    let solved = hypersolve_core::Puzzle::SOLVED.stickers();
    let some: Painting = std::array::from_fn(|i| (i < 16).then(|| solved[i]));
    let find = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
        settle(h);
    };
    h.get_all_by_label("Painted").nth(1).unwrap().click();
    settle(&mut h);
    assert!(h.query_by_label("To: Nothing is painted yet").is_some());
    h.state_mut().problem().to.painting = some;
    settle(&mut h);
    let done = "From and To already match";
    assert!(h.query_by_label(done).is_some());
    click(&mut h, "Twist");
    h.state_mut().problem().to.twists = parse_sequence("RU").unwrap();
    settle(&mut h);
    assert!(h.query_by_label(done).is_none());
    find(&mut h);
    assert!(h.query_by_label("Distance").is_some());
    // Another goal needs another search.
    h.get_by_role_and_label(egui::accesskit::Role::Button, "To")
        .click();
    settle(&mut h);
    // With twists after it, they are what is shown.
    assert!(h.query_by_label("To before its 1 twist").is_none());
    click(&mut h, "Paint");
    assert!(h.query_by_label("To before its 1 twist").is_some());
    h.state_mut().problem().to.painting[..4].fill(None);
    settle(&mut h);
    assert!(h.query_by_label("Distance").is_none());

    // So may From, or both.
    click(&mut h, "⇄");
    find(&mut h);
    assert!(h.query_by_label("Distance").is_some());
    let p = h.state_mut().problem();
    p.to = p.from.clone();
    settle(&mut h);
    assert!(h.query_by_label(done).is_some());
    h.state_mut().problem().to.twists = parse_sequence("LF").unwrap();
    settle(&mut h);
    find(&mut h);
    assert!(h.query_by_label("Distance").is_some());
}

/// The path shown keeps up with how the ends are held.
#[test]
fn a_shown_path_follows_rotations() {
    let mut h = plain();
    let solved = hypersolve_core::Puzzle::SOLVED.stickers();
    let to = &mut h.state_mut().problem().to;
    to.base = crate::problem::Base::Painted;
    to.painting = std::array::from_fn(|i| (i < 4).then(|| solved[i]));
    h.state_mut().problem().from.twists = parse_sequence("xy").unwrap();
    settle(&mut h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
    settle(&mut h);
    let from = |h: &mut Harness<'_, App>| h.state_mut().shown_state().stickers();
    let before = from(&mut h);
    h.state_mut().problem().from.twists = parse_sequence("yx").unwrap();
    settle(&mut h);
    assert_ne!(from(&mut h), before);
    assert!(h.query_by_label("Distance").is_some());
}

/// A path found is played from From to what To looks like, however the ends are held.
#[test]
fn a_found_path_leads_from_one_end_to_the_other() {
    let mut h = plain();
    let solved = hypersolve_core::Puzzle::SOLVED.stickers();
    let twists = |s: &str| parse_sequence(s).unwrap();
    let p = h.state_mut().problem();
    for e in [&mut p.from, &mut p.to] {
        e.base = crate::problem::Base::Painted;
        e.painting = std::array::from_fn(|i| (i < 32).then(|| solved[i]));
    }
    p.to.twists = twists("RU xy");
    settle(&mut h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
    settle(&mut h);
    let query = h.state_mut().problem().query().unwrap();
    let crate::problem::Query::Between(from, to) = query else {
        panic!("{query:?}");
    };
    let towards = from.towards(&to);
    let does = |m: &Move| {
        let moved = hypersolve_core::Puzzle::SOLVED;
        towards.start(&moved.after(&[m.twist()])).is_some()
    };
    let path = [Move::all().find(does).expect("one twist does it")];
    h.state_mut().find_path(&path);
    settle(&mut h);
    let ends = |h: &mut Harness<'_, App>| {
        h.key_press(egui::Key::Home);
        settle(h);
        let start = h.state_mut().shown_colors();
        h.key_press(egui::Key::End);
        settle(h);
        let end = h.state_mut().shown_state().stickers();
        let p = h.state_mut().problem();
        assert_eq!(start, p.from.look().unwrap());
        for (want, got) in p.to.look().unwrap().iter().zip(end) {
            assert!(want.is_none_or(|c| c == got));
        }
        end
    };
    let before = ends(&mut h);
    h.state_mut().problem().to.twists = twists("RU yx");
    settle(&mut h);
    assert!(h.query_by_label("Continue from here").is_some());
    assert_ne!(ends(&mut h), before);
    h.state_mut().problem().from.twists = twists("zw");
    h.state_mut().problem().to.twists = twists("RU");
    settle(&mut h);
    ends(&mut h);
}

/// Typing a number isn't cut short by a line above it that comes and goes with the number.
#[test]
fn a_limit_keeps_the_keyboard_while_it_is_typed() {
    let mut h = plain();
    assert!(h.query_by_label("From and To are the same state").is_some());
    h.state_mut().settings().limits.wanted = 5;
    settle(&mut h);
    let at = h
        .get_all_by_role(egui::accesskit::Role::SpinButton)
        .next()
        .unwrap()
        .rect()
        .center();
    for pressed in [true, false] {
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    settle(&mut h);
    for digit in ["1", "0", "0"] {
        h.event(egui::Event::Text(digit.to_owned()));
        settle(&mut h);
    }
    assert_eq!(h.state_mut().settings().limits.wanted, 100);
}

/// Right-clicks the line of twists.
fn timeline_menu(h: &mut Harness<'_, App>) {
    let line = egui::pos2(500.0, 787.0);
    h.event(egui::Event::PointerMoved(line));
    settle(h);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: line,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    settle(h);
}

/// Changing the timeline with twists selected.
#[test]
fn a_selection_goes_with_what_it_selected() {
    let mut h = plain();
    for twists in ["RU", "RU LF"] {
        h.state_mut().problem().from.twists = parse_sequence(twists).unwrap();
        settle(&mut h);
    }
    // The timeline's menu comes after the ends'.
    h.get_all_by_label("Edit ⏷").last().unwrap().click();
    settle(&mut h);
    click(&mut h, "Select all");
    click(&mut h, "Undo");
    assert_eq!(h.state_mut().problem().from.twists.len(), 1);
    // From the menu on the line itself, it gets longer.
    let selected = |h: &Harness<'_, App>| {
        let copy = h.get_by_label("Selection (Ctrl+C)");
        !copy.accesskit_node().is_disabled()
    };
    timeline_menu(&mut h);
    assert!(!selected(&h));
    click(&mut h, "Redo edit (Ctrl+Shift+Z)");
    assert_eq!(h.state_mut().problem().from.twists.len(), 2);
    // As many twists, but others.
    timeline_menu(&mut h);
    click(&mut h, "Select all");
    timeline_menu(&mut h);
    assert!(selected(&h));
    h.key_press(egui::Key::Escape);
    h.state_mut().problem().from.twists = parse_sequence("OB IR").unwrap();
    settle(&mut h);
    timeline_menu(&mut h);
    assert!(!selected(&h));
}

/// Shift-click after selecting everything in a timeline that got shorter.
#[test]
fn a_selection_can_be_changed_after_selecting_all() {
    let mut h = plain();
    let shift_click = |h: &mut Harness<'_, App>, x: f32| {
        let pos = egui::pos2(x, 787.0);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
        h.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::SHIFT,
            });
        }
        settle(h);
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    };
    h.state_mut().problem().from.twists = parse_sequence("RU LF OB IR UF").unwrap();
    settle(&mut h);
    shift_click(&mut h, 60.0);
    h.state_mut().problem().from.twists = parse_sequence("RU LF").unwrap();
    settle(&mut h);
    timeline_menu(&mut h);
    click(&mut h, "Select all");
    shift_click(&mut h, 60.0);
}

/// Painting can start from what an end looks like, and be undone.
#[test]
fn paintings_are_made_copied_and_undone() {
    let mut h = plain();
    let state = |h: &mut Harness<'_, App>| h.state_mut().problem().from.look();
    h.state_mut().problem().from.twists = parse_sequence("RU LF").unwrap();
    settle(&mut h);
    let scrambled = state(&mut h);
    h.get_all_by_label("Edit ⏷").next().unwrap().click();
    settle(&mut h);
    click(&mut h, "Make into a painting");
    assert_eq!(state(&mut h), scrambled);
    assert!(h.state_mut().problem().from.twists.is_empty());
    assert!(h.query_by_label("64 painted").is_some());

    click(&mut h, "Copy To");
    let solved = hypersolve_core::Puzzle::SOLVED.stickers();
    assert_eq!(state(&mut h), Some(solved.map(Some)));
    click(&mut h, "Erase all");
    assert!(h.query_by_label("0 painted").is_some());
    click(&mut h, "Undo");
    assert_eq!(state(&mut h), Some(solved.map(Some)));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    settle(&mut h);
    assert_eq!(state(&mut h), scrambled);
    // Each end has its own.
    click(&mut h, "⇄");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "To")
        .click();
    settle(&mut h);
    click(&mut h, "Redo");
    let to = h.state_mut().problem().to.look();
    assert_eq!(to, Some(solved.map(Some)));
}

#[test]
#[ignore = "renders with wgpu and loads solver tables; writes target/screens"]
fn screens() {
    let mut h = harness();
    h.state_mut().settings().limits.time = Some(3.0);
    save(&mut h, "1-start");

    // Solve a scramble.
    h.state_mut().problem().from.twists = parse_sequence("RU IF2 LB UO DF RB OU IR").unwrap();
    save(&mut h, "2-from");
    click(&mut h, "Find paths");
    finish(&mut h);
    assert!(h.query_by_label("Continue from here").is_some());
    h.key_press(egui::Key::End);
    save(&mut h, "3-solved");
    // The two ends' choices, and the caption saying the puzzle is solved.
    assert_eq!(h.get_all_by_label("Solved").count(), 3);

    // Continue from the third step.
    h.key_press(egui::Key::Home);
    for _ in 0..3 {
        settle(&mut h);
        h.key_press(egui::Key::ArrowRight);
    }
    settle(&mut h);
    click(&mut h, "Continue from here");
    assert_eq!(h.state_mut().problem().from.twists.len(), 11);

    // Shorten a sequence, and swap back.
    h.state_mut().problem().from.twists = parse_sequence("RU RU UF UB LF OB2 LF'").unwrap();
    settle(&mut h);
    h.get_all_by_label("Shorten").next().unwrap().click();
    settle(&mut h);
    finish(&mut h);
    save(&mut h, "4-shortened");

    // More paths than there is time for.
    h.state_mut().settings().limits.wanted = 1000;
    h.state_mut().settings().limits.time = Some(1.0);
    h.state_mut().problem().to.twists = parse_sequence("RU IF2 LB UO DF").unwrap();
    settle(&mut h);
    click(&mut h, "Find paths");
    finish(&mut h);
    save(&mut h, "4b-more");
    h.state_mut().settings().limits.wanted = 1;

    // Paint, then details and settings.
    h.get_all_by_label("Painted").next().unwrap().click();
    save(&mut h, "5-paint");
    h.get_all_by_label("Random").next().unwrap().click();
    settle(&mut h);
    click(&mut h, "Find paths");
    finish(&mut h);
    save(&mut h, "6-random");

    // Two cells' colors, from the same random state.
    h.get_all_by_label("Painted").nth(1).unwrap().click();
    settle(&mut h);
    click(&mut h, "As solved");
    save(&mut h, "9-goal-blank");
    let solved = hypersolve_core::Puzzle::SOLVED.stickers();
    h.state_mut().problem().to.painting = std::array::from_fn(|i| (i % 4 == 3).then(|| solved[i]));
    save(&mut h, "9a-goal");
    h.state_mut().problem().to.twists = parse_sequence("RU").unwrap();
    settle(&mut h);
    click(&mut h, "Twist");
    save(&mut h, "9b-goal-twisted");
    click(&mut h, "Find paths");
    finish(&mut h);
    h.key_press(egui::Key::End);
    save(&mut h, "9c-goal-path");

    // An algorithm for a pattern: the I cell's pieces but for one sticker each.
    h.state_mut().problem().to = Default::default();
    let state =
        hypersolve_core::Puzzle::SOLVED.after(&parse_sequence("OB LU OF2 LD OR LB2 UF").unwrap());
    let from = &mut h.state_mut().problem().from;
    from.base = crate::problem::Base::Painted;
    from.painting = std::array::from_fn(|i| (i % 8 != 1).then(|| state.stickers()[i]));
    from.painting[32..].fill(None);
    settle(&mut h);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "From")
        .click();
    save(&mut h, "9d-pattern");
    click(&mut h, "Find paths");
    finish(&mut h);
    save(&mut h, "9e-pattern-path");
    h.key_press(egui::Key::End);
    save(&mut h, "9f-pattern-end");

    // To a pattern: only what is painted, on the same stickers.
    let to = &mut h.state_mut().problem().to;
    to.base = crate::problem::Base::Painted;
    to.painting = std::array::from_fn(|i| (i < 32 && i % 4 != 2).then(|| solved[i]));
    settle(&mut h);
    click(&mut h, "Find paths");
    finish(&mut h);
    h.key_press(egui::Key::End);
    save(&mut h, "9g-between");

    click(&mut h, "⚙ Settings");
    save(&mut h, "7-settings");

    click(&mut h, "❓ Help");
    save(&mut h, "8-help");
}
