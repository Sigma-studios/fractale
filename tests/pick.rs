//! The window as another app's file dialog (`--pick`), driven headless.

mod common;

use egui::Key;
use egui_kittest::kittest::Queryable;
use fractale::model::pick::{Filter, Mode, Pattern, Request};
use fractale::ui::pick::PickUi;
use std::path::PathBuf;

fn picker(s: &common::Scratch, req: Request) -> common::H<'static> {
    let mut h = common::window(&s.0);
    common::listed(&mut h);
    h.state_mut().set_pick(PickUi::new(req));
    h.run_steps(2);
    h
}

fn done(h: &common::H) -> Option<Vec<PathBuf>> {
    h.state().pick.as_ref().unwrap().done.as_ref().map(|a| a.paths.clone())
}

#[test]
fn opening_a_file_picks_it_and_filters_hide_the_rest() {
    let s = common::Scratch::new("pick-open");
    let png = s.file("a.png", 10);
    s.file("b.txt", 10);
    let req = Request { filters: vec![Filter { name: "PNG".into(), patterns: vec![Pattern::Glob("*.png".into())] }], filter: Some(0), ..Default::default() };
    let mut h = picker(&s, req);
    assert_eq!(h.state().explorer.files.len(), 1, "b.txt is filtered out");
    h.get_by_label("a.png").click();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(done(&h), Some(vec![png]));
    assert!(h.state().opened.is_empty(), "nothing launched");
}

#[test]
fn saving_over_a_file_asks_first() {
    let s = common::Scratch::new("pick-save");
    let old = s.file("old.txt", 10);
    let mut h = picker(&s, Request { mode: Mode::Save, name: "old.txt".into(), ..Default::default() });
    h.get_by_label("Save").click();
    h.run_steps(2);
    assert_eq!(done(&h), None);
    assert!(h.state().pick.as_ref().unwrap().replace.is_some());
    h.get_by_label("Replace").click();
    h.run_steps(2);
    assert_eq!(done(&h), Some(vec![old]));
}

#[test]
fn saving_a_new_name() {
    let s = common::Scratch::new("pick-save-new");
    s.dir("docs");
    let mut h = picker(&s, Request { mode: Mode::Save, name: "docs/new.txt".into(), ..Default::default() });
    h.get_by_label("Save").click();
    h.run_steps(2);
    assert_eq!(done(&h), Some(vec![s.0.join("docs/new.txt")]));
}

#[test]
fn a_folder_dialog_takes_the_open_folder() {
    let s = common::Scratch::new("pick-folder");
    s.dir("inner");
    let mut h = picker(&s, Request { directory: true, ..Default::default() });
    h.get_by_label("Select").click();
    h.run_steps(2);
    assert_eq!(done(&h), Some(vec![s.0.clone()]));
}

#[test]
fn escape_cancels() {
    let s = common::Scratch::new("pick-cancel");
    s.file("a.txt", 1);
    let mut h = picker(&s, Request::default());
    h.key_press(Key::Escape);
    h.run_steps(2);
    let p = h.state().pick.as_ref().unwrap();
    assert!(p.cancelled && p.done.is_none());
}
