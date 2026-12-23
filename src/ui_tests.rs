//! Tests for the Slint windows, run on a headless backend.

use crate::search::MAX_QUERY;
use crate::ui::{Row, SearchWindow, SettingsWindow, Theme, WelcomeWindow};
use i_slint_backend_testing::init_no_event_loop;
use slint::{
    platform::{Key, WindowEvent},
    private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleRole, AccessibleStringProperty, ComplexText, ItemRc, SimpleText,
        WindowInner,
    },
    Color, ComponentHandle, LogicalPosition, ModelRc, SharedString, VecModel,
};
use std::{cell::RefCell, fmt::Debug, ops::ControlFlow, rc::Rc};

fn search_window(rows: usize) -> SearchWindow {
    let ui = SearchWindow::new().unwrap();
    ui.set_rows(app_rows(rows));
    ui.show().unwrap();
    ui
}

fn app_rows(count: usize) -> ModelRc<Row> {
    let row = |i| Row { title: format!("App {i}").into(), action_hint: "Open".into(), ..Default::default() };
    ModelRc::new(VecModel::from_iter((0..count).map(row)))
}

/// Text of any length works too, and arrives like a paste.
fn press(ui: &impl ComponentHandle, key: impl Into<SharedString>) {
    let text = key.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text });
}

fn click(ui: &impl ComponentHandle, x: f32, y: f32) {
    let (position, button) = (LogicalPosition::new(x, y), slint::platform::PointerEventButton::Left);
    ui.window().dispatch_event(WindowEvent::PointerMoved { position });
    ui.window().dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window().dispatch_event(WindowEvent::PointerReleased { position, button });
}

/// A log for callbacks to write to and tests to read.
fn log<T: 'static>() -> (Rc<RefCell<Vec<T>>>, impl Fn(T) + Clone) {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let sink = calls.clone();
    (calls, move |call| sink.borrow_mut().push(call))
}

/// `top` over an opaque `bottom`, blended the way the renderer and the desktop do it.
fn over(top: Color, bottom: Color) -> Color {
    let alpha = top.alpha() as f32 / 255.;
    let mix = |t: u8, b: u8| (t as f32 * alpha + b as f32 * (1. - alpha)).round() as u8;
    Color::from_rgb_u8(
        mix(top.red(), bottom.red()),
        mix(top.green(), bottom.green()),
        mix(top.blue(), bottom.blue()),
    )
}

/// WCAG contrast ratio.
fn contrast(a: Color, b: Color) -> f32 {
    let luminance = |c: Color| {
        let linear = |v: u8| {
            let v = v as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.red()) + 0.7152 * linear(c.green()) + 0.0722 * linear(c.blue())
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn text_is_readable_over_white_and_black() {
    init_no_event_loop();
    let ui = SearchWindow::new().unwrap();
    let theme = ui.global::<Theme>();
    for (mode, live) in [(1, true), (1, false), (2, true), (2, false)] {
        theme.set_mode(mode);
        theme.set_live(live);
        assert_eq!(theme.get_dark(), mode == 2);
        for behind in [Color::from_rgb_u8(255, 255, 255), Color::from_rgb_u8(0, 0, 0)] {
            let panel = over(theme.get_tint(), behind);
            let selected = over(theme.get_highlight(), panel);
            for (name, text, under) in [
                ("text", theme.get_text(), panel),
                ("text-dim", theme.get_text_dim(), panel),
                ("text, selected", theme.get_text(), selected),
                ("text-selected-dim", theme.get_text_selected_dim(), selected),
            ] {
                assert_eq!(text.alpha(), 255, "{name} must be opaque for this sum to hold");
                let ratio = contrast(text, under);
                assert!(ratio >= 4.5, "{name}: {ratio:.2}, mode {mode}, live {live}, over {behind:?}");
            }
        }
    }
}

#[test]
fn live_is_see_through_and_solid_is_nearly_opaque() {
    init_no_event_loop();
    let ui = SearchWindow::new().unwrap();
    let theme = ui.global::<Theme>();
    for mode in [1, 2] {
        theme.set_mode(mode);
        theme.set_live(true);
        assert!(theme.get_tint().alpha() < 190);
        theme.set_live(false);
        assert!(theme.get_tint().alpha() > 240);
    }
}

#[test]
fn system_theme_is_followed_again_after_an_override() {
    init_no_event_loop();
    let ui = SearchWindow::new().unwrap();
    let theme = ui.global::<Theme>();
    let system = theme.get_dark();
    for mode in [1, 2, 0] {
        theme.set_mode(mode);
        slint::platform::update_timers_and_animations();
    }
    assert_eq!(theme.get_dark(), system);
}

#[test]
fn height_grows_with_rows() {
    init_no_event_loop();
    let sizes = [0, 1, 8].map(|rows| search_window(rows).window().size());
    assert_eq!(sizes.map(|size| size.width), [640; 3]);
    assert!(sizes[0].height < 80, "only the search box: {sizes:?}");
    assert!(sizes[0].height < sizes[1].height && sizes[1].height < sizes[2].height, "{sizes:?}");
}

#[test]
fn arrows_move_and_stop_at_ends() {
    init_no_event_loop();
    let ui = search_window(3);
    let after = |key| {
        press(&ui, key);
        ui.get_selected()
    };
    assert_eq!([after(Key::UpArrow), after(Key::DownArrow), after(Key::DownArrow)], [0, 1, 2]);
    assert_eq!([after(Key::DownArrow), after(Key::UpArrow)], [2, 1]);
    ui.set_rows(app_rows(0));
    ui.set_selected(0);
    press(&ui, Key::DownArrow);
    assert_eq!(ui.get_selected(), 0);
}

#[test]
fn enter_submits_selected() {
    init_no_event_loop();
    let ui = search_window(3);
    let (calls, record) = log();
    ui.on_submitted(record);
    press(&ui, Key::DownArrow);
    press(&ui, Key::Return);
    assert_eq!(*calls.borrow(), [1]);
    ui.set_rows(app_rows(0));
    press(&ui, Key::Return);
    assert_eq!(calls.borrow().len(), 2, "also without rows, because an answer may be on its way");
}

#[test]
fn one_row_stays_selected_when_rows_shrink() {
    init_no_event_loop();
    let ui = search_window(8);
    let (calls, record) = log();
    ui.on_submitted(record);
    let highlighted = || {
        let mut rows = Vec::new();
        visit(&ui, |item| {
            if item.accessible_role() == AccessibleRole::ListItem {
                let selected = item.accessible_string_property(AccessibleStringProperty::ItemSelected);
                rows.push(selected.unwrap() == "true");
            }
        });
        rows
    };
    ui.set_selected(6);
    ui.set_rows(app_rows(3));
    assert_eq!(highlighted(), [false, false, true]);
    press(&ui, Key::Return);
    assert_eq!(*calls.borrow(), [2]);
    press(&ui, Key::UpArrow);
    assert_eq!(highlighted(), [false, true, false]);
    ui.set_selected(6);
    press(&ui, Key::DownArrow);
    assert_eq!(highlighted(), [false, false, true]);
}

#[test]
fn long_units_and_labels_are_cut_before_the_answer() {
    init_no_event_loop();
    let ui = search_window(0);
    // Left and right edges of the title, unit, label and hint, for those that are there.
    let edges = |unit: &str, label: &str| {
        let texts = ["1234.5678", unit, label, "Copy"].map(SharedString::from);
        let [title, unit, label, action_hint] = texts.clone();
        let row = Row { title, unit, label, action_hint, ..Default::default() };
        ui.set_rows(ModelRc::new(VecModel::from_iter([row])));
        let mut found = Vec::new();
        visit(&ui, |item| {
            let text = (item.downcast::<ComplexText>().map(|text| text.as_pin_ref().text()))
                .or_else(|| item.downcast::<SimpleText>().map(|text| text.as_pin_ref().text()));
            if text.is_some_and(|text| !text.is_empty() && texts.contains(&text)) {
                let area = item.geometry();
                let left = item.map_to_window(area.origin).x;
                found.push((left, left + area.width()));
            }
        });
        found
    };
    let short = edges("m", "");
    assert_eq!(short.len(), 3);
    let long = "wide ".repeat(40);
    for (unit, label) in [(&*long, ""), ("", &*long), (&*long, "Hex"), (&*long, &*long.replace('w', "s"))] {
        let found = edges(unit, label);
        assert_eq!(found.len(), 2 + [unit, label].iter().filter(|text| !text.is_empty()).count());
        assert_eq!(found[0], short[0], "the answer is whole: {found:?}");
        assert_eq!(found.last(), short.last(), "the hint stays in place: {found:?}");
        assert!(found.is_sorted_by(|a, b| a.0 < a.1 && a.1 < b.0), "side by side: {found:?}");
    }
}

#[test]
fn click_activates_the_row_under_it() {
    init_no_event_loop();
    let ui = search_window(3);
    let (calls, record) = log();
    ui.on_activated(record);
    click(&ui, 320., ui.window().size().height as f32 - 20.);
    assert_eq!(*calls.borrow(), [2]);
}

#[test]
fn escape_dismisses() {
    init_no_event_loop();
    let ui = search_window(0);
    let (calls, record) = log();
    ui.on_dismissed(move || record(()));
    press(&ui, Key::Escape);
    assert_eq!(calls.borrow().len(), 1);
}

#[test]
fn typing_emits_query() {
    init_no_event_loop();
    let ui = search_window(0);
    let (calls, record) = log();
    ui.on_query_changed(record);
    for key in ["f", "i", "é"] {
        press(&ui, key);
    }
    press(&ui, Key::Tab);
    press(&ui, Key::Backspace);
    assert_eq!(*calls.borrow(), ["f", "fi", "fié", "fi"]);
    assert_eq!(ui.get_query(), "fi");
}

#[test]
fn huge_paste_is_ignored() {
    init_no_event_loop();
    let ui = search_window(0);
    let (calls, record) = log();
    ui.on_query_changed(record);
    press(&ui, "é".repeat(MAX_QUERY));
    press(&ui, "x".repeat(100_000));
    assert_eq!(ui.get_query(), "é".repeat(MAX_QUERY));
    press(&ui, Key::Backspace);
    press(&ui, "z");
    assert_eq!(ui.get_query(), "é".repeat(MAX_QUERY - 1) + "z");
    assert_eq!(calls.borrow().len(), 3);
}

#[test]
fn reset_clears_text_and_selection() {
    init_no_event_loop();
    let ui = search_window(3);
    press(&ui, "f");
    press(&ui, Key::DownArrow);
    ui.invoke_reset();
    assert_eq!((ui.get_query().as_str(), ui.get_selected()), ("", 0));
    press(&ui, "g");
    assert_eq!(ui.get_query(), "g", "the box still has the focus");
}

/// Every item in the window. Goes through Slint's private item tree,
/// because the testing crate's own search needs debug info from the build script.
fn visit(ui: &impl ComponentHandle, mut see: impl FnMut(&ItemRc)) {
    let root = ItemRc::new_root(WindowInner::from_pub(ui.window()).component());
    root.visit_descendants(|item| {
        see(item);
        ControlFlow::<()>::Continue(())
    });
}

/// Every control's role and name.
fn controls(ui: &impl ComponentHandle) -> Vec<(AccessibleRole, String)> {
    let mut found = Vec::new();
    visit(ui, |item| {
        let role = item.accessible_role();
        if item.is_visible() && !matches!(role, AccessibleRole::None | AccessibleRole::Text) {
            let name = item.accessible_string_property(AccessibleStringProperty::Label);
            found.push((role, name.unwrap_or_default().to_string()));
        }
    });
    found
}

fn assert_named(controls: &[(AccessibleRole, impl AsRef<str> + Debug)], at_least: usize) {
    assert!(controls.len() >= at_least, "{controls:?}");
    assert!(controls.iter().all(|(_, name)| !name.as_ref().trim().is_empty()), "{controls:?}");
}

#[test]
fn controls_have_accessible_names() {
    init_no_event_loop();
    let search = SearchWindow::new().unwrap();
    let hex =
        Row { title: "0xff".into(), label: "Hex".into(), action_hint: "Copy".into(), ..Default::default() };
    let app =
        Row { title: "Firefox".into(), action_hint: "Open".into(), has_icon: true, ..Default::default() };
    search.set_rows(ModelRc::new(VecModel::from_iter([hex, app])));
    search.show().unwrap();
    let found = controls(&search);
    assert_named(&found, 4);
    let names: Vec<_> = found
        .iter()
        .filter(|(role, _)| *role == AccessibleRole::ListItem)
        .map(|(_, name)| name.as_str())
        .collect();
    assert_eq!(names, ["Hex 0xff", "Firefox"]);

    for supported in [true, false] {
        let settings = SettingsWindow::new().unwrap();
        settings.set_hotkey_supported(supported);
        settings.show().unwrap();
        assert_named(&controls(&settings), 8);

        let welcome = WelcomeWindow::new().unwrap();
        welcome.set_hotkey_supported(supported);
        welcome.show().unwrap();
        assert_named(&controls(&welcome), 3);
    }
}

#[test]
fn settings_choices_apply_at_once() {
    init_no_event_loop();
    let ui = SettingsWindow::new().unwrap();
    ui.show().unwrap();
    let (calls, record) = log();
    let weak = ui.as_weak();
    ui.on_changed(move || {
        let ui = weak.unwrap();
        record((ui.get_theme(), ui.get_solid(), ui.get_autostart()));
    });
    let choose = |name: &str| {
        let root = ItemRc::new_root(WindowInner::from_pub(ui.window()).component());
        let found = root.visit_descendants(|item| {
            let label = item.accessible_string_property(AccessibleStringProperty::Label);
            if label.is_some_and(|label| label == name) {
                item.accessible_action(&AccessibilityAction::Default);
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });
        assert!(found.is_some(), "no control named {name}");
    };
    for name in ["Dark", "Solid", "Automatic", "Start Cmd+Space when I log in"] {
        choose(name);
    }
    assert_eq!(*calls.borrow(), [(2, false, false), (2, true, false), (2, false, false), (2, false, true)]);
}

#[test]
fn recorder_sends_only_whole_combinations() {
    init_no_event_loop();
    let ui = SettingsWindow::new().unwrap();
    ui.set_hotkey_supported(true);
    ui.show().unwrap();
    let (calls, record) = log();
    ui.on_key_pressed(move |text, ctrl, alt, shift, meta| record((text.to_string(), ctrl, alt, shift, meta)));
    let hold_control = |text: &str| {
        ui.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Control.into() });
        press(&ui, text);
        ui.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Control.into() });
    };
    press(&ui, Key::Tab);
    hold_control("j");
    assert!(calls.borrow().is_empty(), "not recording yet");
    press(&ui, " ");
    press(&ui, "k");
    assert!(calls.borrow().is_empty(), "a plain key is not a shortcut");
    hold_control("k");
    hold_control("l");
    assert_eq!(*calls.borrow(), [("k".to_string(), true, false, false, false)]);
}

#[test]
fn one_click_starts_recording_and_a_new_shortcut_ends_it() {
    init_no_event_loop();
    let ui = SettingsWindow::new().unwrap();
    ui.set_hotkey_supported(true);
    ui.show().unwrap();
    let (calls, record) = log();
    ui.on_key_pressed(move |text, _, _, _, _| record(text.to_string()));
    let hold_control = |text: &str| {
        ui.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Control.into() });
        press(&ui, text);
        ui.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Control.into() });
    };
    click(&ui, 280., 89.);
    hold_control("k");
    assert_eq!(*calls.borrow(), ["k"]);
    click(&ui, 280., 89.);
    ui.set_hotkey_label("Super+Space".into());
    slint::platform::update_timers_and_animations();
    hold_control("l");
    assert_eq!(*calls.borrow(), ["k"], "set by one of the buttons meanwhile");
}

#[test]
fn welcome_preselects_by_layout_count() {
    init_no_event_loop();
    for (layouts, accel) in [(1, "<Super>space"), (2, "<Control>space")] {
        let ui = WelcomeWindow::new().unwrap();
        ui.set_layouts(layouts);
        assert_eq!(ui.get_accel(), accel);
    }
}
