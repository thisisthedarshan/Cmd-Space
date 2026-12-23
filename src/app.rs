//! Joins the parts: start-up, windows, the search thread and commands from other copies.

use crate::{
    accel,
    config::{self, Config, Theme as ThemeChoice, Usage},
    icon::{self, Pixels},
    platform::{self, apps, autostart, channel, glass, hotkey, window, Glass},
    search::{self, Action, App, Hit},
    ui::{Row, SearchWindow, SettingsWindow, Theme, WelcomeWindow},
};
use slint::{
    winit_030::{winit, EventResult, WinitWindowAccessor},
    ComponentHandle, Image, ModelRc, VecModel,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    error::Error,
    panic::{catch_unwind, AssertUnwindSafe},
    path::PathBuf,
    process::{self, ExitCode},
    rc::Rc,
    sync::mpsc::{channel, Receiver, Sender, TryRecvError},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event::{MouseButton, WindowEvent},
};

const HELP: &str = "\
Cmd+Space: open apps and do math from the keyboard

  cmdspace                   start it, or show it if it is already running
  cmdspace toggle            show or hide it
  cmdspace settings          open the settings
  cmdspace reset-shortcuts   remove our shortcut and restore the original ones";

/// The search window's width in `ui/search.slint`.
const PANEL_WIDTH: f32 = 640.0;
const SOLID_RADIUS: f32 = 24.0;
/// The size of an icon in `ui/search.slint`.
const ICON_SIDE: f32 = 32.0;
/// More than the search box takes, 256 characters.
const MAX_PASTE: usize = 1024;
const PASTE_WAIT: Duration = Duration::from_millis(500);
const BUSY: &str = "Your last change is still being made. Please try again in a moment.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Command {
    Start,
    Toggle,
    Settings,
    ResetShortcuts,
    Version,
    Help,
    /// Not for users: how we start the copy that draws an icon.
    DrawIcon(u32),
}

fn parse_args(args: &[String]) -> Option<Command> {
    match args {
        [] => Some(Command::Start),
        [one] => match one.as_str() {
            "toggle" => Some(Command::Toggle),
            "settings" => Some(Command::Settings),
            "reset-shortcuts" => Some(Command::ResetShortcuts),
            "--version" | "-V" => Some(Command::Version),
            "--help" | "-h" => Some(Command::Help),
            _ => None,
        },
        [word, side] if word == icon::DRAW => side.parse().ok().map(Command::DrawIcon),
        _ => None,
    }
}

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let Some(command) = parse_args(&args) else {
        eprintln!("cmdspace: unknown command\n\n{HELP}");
        return ExitCode::from(2);
    };
    let result = match command {
        Command::Help => {
            println!("{HELP}");
            Ok(())
        }
        Command::Version => {
            println!("cmdspace {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::ResetShortcuts => reset_shortcuts().map_err(Into::into),
        Command::DrawIcon(side) => icon::draw(side).map_err(Into::into),
        Command::Start if channel::send("show") => Ok(()),
        Command::Toggle if channel::send("toggle") => Ok(()),
        Command::Settings if channel::send("settings") => Ok(()),
        first => run(first),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cmdspace: {error}");
            ExitCode::FAILURE
        }
    }
}

fn config_path() -> PathBuf {
    config::config_dir().join("config.json")
}

/// Gives the user's shortcuts back and remembers that we have none.
fn reset_shortcuts() -> Result<(), String> {
    hotkey::reset()?;
    if config_path().exists() {
        let config = Config { hotkey: String::new(), ..config::load(&config_path()) };
        config::save(&config_path(), &config).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Whether the search window is open, and whether losing focus should close it.
#[derive(Default)]
struct Showing {
    open: Cell<bool>,
    focused: Cell<bool>,
}

impl Showing {
    fn set(&self, open: bool) {
        self.open.set(open);
        self.focused.set(false);
    }

    /// True when the window should close. GNOME sends a stray "lost focus" just after
    /// showing, so only a loss that follows a gain counts.
    fn focus_changed(&self, gained: bool) -> bool {
        self.open.get() && self.focused.replace(gained && self.open.get()) && !gained
    }
}

/// Keeps answers in step with what was typed, because they arrive a moment later.
#[derive(Default)]
struct Answers {
    /// Number of the newest query.
    asked: Cell<u64>,
    /// Number of the query whose answer is on screen.
    shown: Cell<u64>,
    /// Enter was pressed before the newest answer arrived.
    enter: Cell<bool>,
}

impl Answers {
    /// Starts a new query and makes every earlier one out of date.
    fn ask(&self) -> u64 {
        self.enter.set(false);
        self.asked.set(self.asked.get() + 1);
        self.asked.get()
    }

    /// Whether to show this answer.
    fn accept(&self, query: u64) -> bool {
        let newest = query == self.asked.get();
        if newest {
            self.shown.set(query);
        }
        newest
    }

    /// Whether Enter may run the selected row now. If not, it is kept for the newest answer.
    fn enter(&self) -> bool {
        let ready = self.shown == self.asked;
        self.enter.set(!ready);
        ready
    }
}

enum Task {
    /// We were called: look for new apps if any folder changed, and draw icons this many pixels wide.
    Refresh(u32),
    Query(u64, String),
    Opened(String),
}

/// Lives on the search thread.
#[derive(Default)]
struct Searcher {
    apps: Vec<App>,
    stamp: Vec<Option<SystemTime>>,
    /// Icons by name. Finding and drawing one can take several milliseconds.
    icons: HashMap<String, Option<Pixels>>,
    /// Width and height of an icon in pixels. Zero until the window is there to tell.
    icon_side: u32,
    usage: Usage,
    usage_path: PathBuf,
}

impl Searcher {
    /// Handles tasks until the app ends. Only the newest waiting query is answered.
    fn run(mut self, tasks: Receiver<Task>, answer: impl Fn(u64, Vec<Hit>, Vec<Option<Pixels>>)) {
        loop {
            let first = match tasks.try_recv() {
                Ok(task) => task,
                Err(TryRecvError::Disconnected) => return,
                // Nothing to do: draw one more icon, or sleep until there is.
                Err(TryRecvError::Empty) => {
                    let missing = |app: &&App| self.icon_side > 0 && !self.icons.contains_key(&app.icon);
                    let unknown = self.apps.iter().find(missing);
                    if let Some(name) = unknown.map(|app| app.icon.clone()) {
                        self.icon(&name);
                        continue;
                    }
                    let Ok(task) = tasks.recv() else { return };
                    task
                }
            };
            let mut query = None;
            for task in std::iter::once(first).chain(tasks.try_iter()) {
                match task {
                    Task::Refresh(icon_side) => {
                        if icon_side != self.icon_side {
                            self.icon_side = icon_side;
                            self.icons.clear();
                        }
                        self.refresh();
                    }
                    Task::Query(id, text) => query = Some((id, text)),
                    Task::Opened(id) => self.opened(id),
                }
            }
            if let Some((id, text)) = query {
                let hits = search::search(&text, &self.apps, &self.usage, unix_now());
                let icons = hits.iter().map(|hit| match &hit.action {
                    Action::Open(app) => self.icon(&app.icon),
                    _ => None,
                });
                let icons = icons.collect();
                answer(id, hits, icons);
            }
        }
    }

    fn icon(&mut self, name: &str) -> Option<Pixels> {
        if !self.icons.contains_key(name) {
            let pixels = apps::icon(name)
                .and_then(|path| icon::load(&platform::this_program(), &path, self.icon_side));
            self.icons.insert(name.to_owned(), pixels);
        }
        self.icons[name].clone()
    }

    fn refresh(&mut self) {
        let stamp = apps::stamp();
        if stamp != self.stamp || self.apps.is_empty() {
            self.stamp = stamp;
            self.apps = apps::list();
            self.apps.retain(|app| app.id != "cmdspace.desktop");
            self.icons.clear();
        }
    }

    fn opened(&mut self, id: String) {
        let entry = self.usage.0.entry(id).or_default();
        entry.count = entry.count.saturating_add(1);
        entry.last = unix_now();
        if let Err(error) = config::save(&self.usage_path, &self.usage) {
            eprintln!("cmdspace: could not save usage history: {error}");
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

struct Ui {
    search: SearchWindow,
    settings: OnceCell<SettingsWindow>,
    welcome: RefCell<Option<WelcomeWindow>>,
    showing: Showing,
    hits: RefCell<Vec<Hit>>,
    answers: Answers,
    /// Waiting for the token it is opened with.
    opening: RefCell<Option<App>>,
    config: RefCell<Config>,
    glass: Cell<Glass>,
    /// Kept for as long as we run, because on X11 the copied text lives in this program.
    clipboard: RefCell<Option<arboard::Clipboard>>,
    /// True while shortcuts are being changed.
    busy: Cell<bool>,
    tasks: Sender<Task>,
}

thread_local!(static UI: OnceCell<Rc<Ui>> = const { OnceCell::new() });

/// Runs `job` on the UI thread. Safe to call from any thread.
fn on_ui(job: impl FnOnce(&Rc<Ui>) + Send + 'static) {
    // Fails only when the app is ending.
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = UI.with(|ui| ui.get().cloned()) {
            job(&ui);
        }
    });
}

/// Becomes the running copy.
fn run(first: Command) -> Result<(), Box<dyn Error>> {
    let search_window_made = Cell::new(false);
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_event_loop_builder(window::event_loop())
        .with_winit_window_attributes_hook(move |attributes| {
            if search_window_made.replace(true) {
                return attributes;
            }
            // Asking for a position at the start is what makes X11 desktops respect the later ones.
            attributes.with_position(PhysicalPosition::new(0, 0))
        })
        .select()?;
    slint::set_xdg_app_id("cmdspace")?;

    let word = match first {
        Command::Toggle => "toggle",
        Command::Settings => "settings",
        _ => "start",
    };
    if let Err(error) = channel::listen(|command| on_ui(move |ui| ui.command(command))) {
        // Another copy started a moment before us and may not be listening yet.
        let word = if word == "start" { "show" } else { word };
        let taken = (0..20).any(|_| {
            thread::sleep(Duration::from_millis(50));
            channel::send(word)
        });
        return if taken { Ok(()) } else { Err(error.into()) };
    }

    let (tasks, waiting) = channel();
    let ui = Rc::new(Ui {
        search: SearchWindow::new()?,
        settings: OnceCell::new(),
        welcome: RefCell::new(None),
        showing: Showing::default(),
        hits: RefCell::default(),
        answers: Answers::default(),
        opening: RefCell::default(),
        config: RefCell::new(config::load(&config_path())),
        glass: Cell::new(Glass::Solid),
        clipboard: RefCell::new(None),
        busy: Cell::new(false),
        tasks,
    });
    ui.connect_search();
    ui.apply_theme(ui.search.global::<Theme>());
    ui.refresh_glass();
    UI.with(|slot| slot.set(ui.clone()).ok());

    let usage_path = config::state_dir().join("usage.json");
    thread::spawn(move || {
        let work = move || {
            let mut searcher =
                Searcher { usage: config::load(&usage_path), usage_path, ..Searcher::default() };
            searcher.refresh();
            searcher.run(waiting, |id, hits, icons| on_ui(move |ui| ui.show_hits(id, hits, icons)));
        };
        if catch_unwind(AssertUnwindSafe(work)).is_err() {
            // Nothing could be found any more. The hotkey starts a new copy.
            process::exit(1);
        }
    });

    ui.command(word.into());
    slint::run_event_loop_until_quit()?;
    Ok(())
}

/// Centred, with the top edge a quarter of the way down the screen.
fn panel_position(
    screen: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    panel_width: f32,
) -> PhysicalPosition<i32> {
    let left = (size.width as f32 - panel_width) / 2.0;
    PhysicalPosition::new(screen.x + left.max(0.0) as i32, screen.y + (size.height / 4) as i32)
}

/// An app name as one plain line. Line breaks would draw over the next rows, and characters that are
/// invisible or turn the text around could make one app look like another.
fn plain(name: &str) -> String {
    let hidden = |c| {
        matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}' | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{2800}' | '\u{3164}' | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}')
    };
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    name.replace(breaks, " ").replace(hidden, "")
}

fn row(hit: &Hit, icon: Option<Pixels>) -> Row {
    Row {
        title: plain(&hit.title).into(),
        label: hit.label.as_str().into(),
        unit: hit.unit.as_str().into(),
        has_icon: icon.is_some(),
        icon: icon.map(Image::from_rgba8_premultiplied).unwrap_or_default(),
        action_hint: if matches!(hit.action, Action::Copy(_)) { "Copy" } else { "Open" }.into(),
    }
}

impl Ui {
    /// Runs a command as soon as the search window exists. At start-up that can take half a second,
    /// and a window that does not exist yet cannot be moved.
    fn command(self: &Rc<Self>, command: String) {
        let ui = self.clone();
        // Fails only when the app is ending.
        let _ = slint::spawn_local(async move {
            drop(ui.search.window().winit_window().await);
            let icon_side = (ICON_SIDE * ui.search.window().scale_factor()).round() as u32;
            let _ = ui.tasks.send(Task::Refresh(icon_side));
            if ui.welcome.borrow().is_some() || !config_path().exists() {
                return ui.show_welcome();
            }
            match command.as_str() {
                "toggle" if ui.showing.open.get() => ui.hide(),
                "toggle" | "show" => ui.show(),
                "settings" => ui.show_settings(),
                _ => {}
            }
        });
    }

    fn connect_search(self: &Rc<Self>) {
        let ui = Rc::downgrade(self);
        self.search.window().on_winit_window_event(move |_, event| {
            if matches!(event, WindowEvent::MouseInput { button: MouseButton::Middle, .. }) {
                // It pastes the selected text, and there is no way to check the length of that first.
                return EventResult::PreventDefault;
            }
            let Some(ui) = ui.upgrade() else { return EventResult::Propagate };
            match event {
                WindowEvent::Focused(gained) if ui.showing.focus_changed(*gained) => ui.hide(),
                WindowEvent::ActivationTokenDone { token, .. } => {
                    if let Some(app) = ui.opening.take() {
                        ui.open(app, Some(token.clone().into_raw()));
                    }
                }
                _ => {}
            }
            EventResult::Propagate
        });
        let ui = Rc::downgrade(self);
        self.search.on_query_changed(move |text| {
            if let Some(ui) = ui.upgrade() {
                let _ = ui.tasks.send(Task::Query(ui.answers.ask(), text.into()));
            }
        });
        let ui = Rc::downgrade(self);
        self.search.on_activated(move |index| {
            if let Some(ui) = ui.upgrade() {
                ui.activate(index as usize);
            }
        });
        self.search.on_refuses_paste(|| {
            // Slint would lay out the whole text before we could cut it. 30 MB takes 13 seconds and 3 GB.
            // On a thread, because a program that hangs would keep us waiting for its text.
            // shortcut: Slint then reads it again, so a hostile program can still give another text, or one
            // without end that fills the memory. It could
            // press keys here anyway. Insert the text we read if that ever changes.
            let (send, text) = channel();
            thread::spawn(move || {
                let _ = send.send(arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()));
            });
            !matches!(text.recv_timeout(PASTE_WAIT), Ok(Ok(text)) if text.len() <= MAX_PASTE)
        });
        let ui = Rc::downgrade(self);
        self.search.on_submitted(move |index| {
            if let Some(ui) = ui.upgrade() {
                if ui.answers.enter() {
                    ui.activate(index as usize);
                }
            }
        });
        let ui = Rc::downgrade(self);
        self.search.on_dismissed(move || {
            if let Some(ui) = ui.upgrade() {
                ui.hide();
            }
        });
    }

    fn show(self: &Rc<Self>) {
        let window = self.search.window();
        if !self.showing.open.get() {
            self.show_rows(Vec::new(), Vec::new());
            self.search.invoke_reset();
            let width = PANEL_WIDTH * window.scale_factor();
            window.with_winit_window(|window| {
                if let Some(screen) = window.primary_monitor().or_else(|| window.available_monitors().next())
                {
                    window.set_outer_position(panel_position(screen.position(), screen.size(), width));
                }
                window::before_show(window);
            });
            self.showing.set(true);
            if let Err(error) = self.search.show() {
                eprintln!("cmdspace: could not show the window: {error}");
                return self.showing.set(false);
            }
            self.refresh_glass();
        }
        window.with_winit_window(|window| window.focus_window());
    }

    fn hide(&self) {
        self.showing.set(false);
        // An answer or an Enter still on its way must do nothing now.
        self.answers.ask();
        let _ = self.search.hide();
    }

    fn show_hits(self: &Rc<Self>, query: u64, hits: Vec<Hit>, icons: Vec<Option<Pixels>>) {
        if self.answers.accept(query) {
            self.show_rows(hits, icons);
            if self.answers.enter.take() {
                self.activate(0);
            }
        }
    }

    fn show_rows(&self, hits: Vec<Hit>, icons: Vec<Option<Pixels>>) {
        let rows: Vec<Row> = hits.iter().zip(icons).map(|(hit, icon)| row(hit, icon)).collect();
        self.search.set_rows(ModelRc::new(VecModel::from(rows)));
        self.search.set_selected(0);
        self.hits.replace(hits);
    }

    fn activate(self: &Rc<Self>, index: usize) {
        let Some(action) = self.hits.borrow().get(index).map(|hit| hit.action.clone()) else { return };
        match action {
            Action::Open(app) => {
                let window = self.search.window();
                if app.takes_focus && window.with_winit_window(window::request_token) == Some(true) {
                    self.opening.replace(Some(app));
                } else {
                    self.open(app, None);
                }
            }
            Action::Copy(text) => match self.copy(text) {
                Ok(()) => self.hide(),
                Err(error) => eprintln!("cmdspace: {error}"),
            },
            Action::Settings => {
                self.hide();
                self.show_settings();
            }
        }
    }

    fn open(&self, app: App, token: Option<String>) {
        match apps::open(&app, token) {
            Ok(()) => {
                let _ = self.tasks.send(Task::Opened(app.id));
                self.hide();
            }
            Err(error) => eprintln!("cmdspace: could not open {}: {error}", app.name),
        }
    }

    fn copy(&self, text: String) -> Result<(), String> {
        let mut clipboard = self.clipboard.borrow_mut();
        if clipboard.is_none() {
            *clipboard = Some(arboard::Clipboard::new().map_err(|error| error.to_string())?);
        }
        clipboard.as_mut().unwrap().set_text(text).map_err(|error| {
            // Connect again next time.
            *clipboard = None;
            error.to_string()
        })
    }

    /// Changes shortcuts away from the UI thread, because saving them can take seconds on a busy disk.
    /// The caller checks `busy` first.
    fn change_shortcuts(
        &self,
        change: impl FnOnce() -> Result<(), String> + Send + 'static,
        then: impl FnOnce(&Rc<Ui>, Result<(), String>) + Send + 'static,
    ) {
        self.busy.set(true);
        thread::spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(change))
                .unwrap_or_else(|_| Err("Something went wrong while changing shortcuts.".into()));
            on_ui(move |ui| {
                ui.busy.set(false);
                then(ui, result);
            });
        });
    }

    /// Looks up the glass state in the background, because asking the desktop can be slow.
    fn refresh_glass(&self) {
        thread::spawn(|| {
            let glass = if glass::high_contrast() { Glass::Solid } else { glass::current() };
            on_ui(move |ui| {
                // Checked here, because the user may have chosen it while we were asking.
                let glass = if ui.config.borrow().solid { Glass::Solid } else { glass };
                if ui.glass.replace(glass) != glass {
                    ui.apply_theme(ui.search.global::<Theme>());
                }
                if let Some(settings) = ui.settings.get() {
                    ui.show_glass_state(settings);
                }
            });
        });
    }

    fn apply_theme(&self, theme: Theme) {
        theme.set_mode(match self.config.borrow().theme {
            ThemeChoice::System => 0,
            ThemeChoice::Light => 1,
            ThemeChoice::Dark => 2,
        });
        let (live, radius) = match self.glass.get() {
            Glass::Live { radius } => (true, radius),
            Glass::Solid => (false, SOLID_RADIUS),
        };
        theme.set_live(live);
        theme.set_radius(radius);
    }

    /// Changes the settings and saves them. Reads the file again first, because
    /// `cmdspace reset-shortcuts` may have changed it.
    fn update_config(&self, change: impl FnOnce(&mut Config)) -> Result<(), String> {
        let mut config = config::load(&config_path());
        change(&mut config);
        let saved = config::save(&config_path(), &config);
        self.config.replace(config);
        saved.map_err(|error| format!("Your settings could not be saved: {error}"))
    }

    fn show_welcome(self: &Rc<Self>) {
        if self.welcome.borrow().is_none() {
            match self.make_welcome() {
                Ok(welcome) => drop(self.welcome.replace(Some(welcome))),
                Err(error) => return eprintln!("cmdspace: could not show the first-run screen: {error}"),
            }
        }
        if let Some(welcome) = &*self.welcome.borrow() {
            let _ = welcome.show();
            welcome.window().with_winit_window(|window| window.focus_window());
        }
    }

    fn make_welcome(self: &Rc<Self>) -> Result<WelcomeWindow, slint::PlatformError> {
        let welcome = WelcomeWindow::new()?;
        self.apply_theme(welcome.global::<Theme>());
        welcome.set_layouts(hotkey::layouts() as i32);
        welcome.set_hotkey_supported(hotkey::supported());
        welcome.set_manual_command(manual_command().into());
        // Closing the window without choosing leaves nothing set up, so there is nothing to keep running.
        let ui = Rc::downgrade(self);
        welcome.window().on_close_requested(move || {
            if ui.upgrade().is_some_and(|ui| ui.busy.get()) {
                // Ending now could take a shortcut from GNOME without setting ours.
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            let _ = slint::quit_event_loop();
            slint::CloseRequestResponse::HideWindow
        });
        let ui = Rc::downgrade(self);
        welcome.on_done(move || {
            if let Some(ui) = ui.upgrade() {
                ui.finish_welcome();
            }
        });
        Ok(welcome)
    }

    fn finish_welcome(&self) {
        if self.busy.get() {
            return;
        }
        let Some(welcome) = self.welcome.borrow().as_ref().map(|welcome| welcome.clone_strong()) else {
            return;
        };
        let config = Config {
            hotkey: welcome.get_accel().into(),
            autostart: welcome.get_autostart(),
            ..Config::default()
        };
        welcome.set_message("Setting up…".into());
        let accel = config.hotkey.clone();
        let change = move || if hotkey::supported() { hotkey::set(&accel) } else { Ok(()) };
        self.change_shortcuts(change, move |ui, result| {
            let Some(welcome) = ui.welcome.take() else { return };
            let result = match result {
                Err(error) if config.hotkey == "<Super>space" => {
                    welcome.set_accel("<Control>space".into());
                    Err(format!(
                        "Super+Space could not be set. Press Done to use Ctrl+Space instead.\n\n{error}"
                    ))
                }
                other => other.and_then(|()| {
                    let autostart = config.autostart;
                    ui.update_config(|saved| *saved = config)?;
                    autostart::set(autostart)
                        .map_err(|error| format!("Start at login could not be set: {error}"))
                }),
            };
            match result {
                Ok(()) => {
                    let _ = welcome.hide();
                    ui.show();
                }
                Err(message) => {
                    welcome.set_message(message.into());
                    ui.welcome.replace(Some(welcome));
                }
            }
        });
    }

    fn show_settings(self: &Rc<Self>) {
        if self.settings.get().is_none() {
            match self.make_settings() {
                Ok(settings) => drop(self.settings.set(settings)),
                Err(error) => return eprintln!("cmdspace: could not show the settings: {error}"),
            }
        }
        let settings = self.settings.get().expect("made above");
        // `cmdspace reset-shortcuts` may have changed the file since we read it.
        self.config.replace(config::load(&config_path()));
        let config = self.config.borrow().clone();
        self.apply_theme(settings.global::<Theme>());
        settings.set_message("".into());
        settings.set_hotkey_label(hotkey_label(&config.hotkey).into());
        settings.set_theme(config.theme as i32);
        settings.set_solid(config.solid);
        settings.set_autostart(config.autostart);
        self.show_glass_state(settings);
        self.refresh_glass();
        let _ = settings.show();
        settings.window().with_winit_window(|window| window.focus_window());
    }

    fn make_settings(self: &Rc<Self>) -> Result<SettingsWindow, slint::PlatformError> {
        let settings = SettingsWindow::new()?;
        settings.set_hotkey_supported(hotkey::supported());
        settings.set_manual_command(manual_command().into());
        let ui = Rc::downgrade(self);
        settings.on_use_hotkey(move |accel| {
            if let Some(ui) = ui.upgrade() {
                ui.change_hotkey(&accel);
            }
        });
        let ui = Rc::downgrade(self);
        settings.on_key_pressed(move |text, ctrl, alt, shift, meta| {
            if let (Some(ui), Some(accel)) = (ui.upgrade(), accel::from_key(&text, ctrl, alt, shift, meta)) {
                ui.change_hotkey(&accel);
            }
        });
        let ui = Rc::downgrade(self);
        settings.on_changed(move || {
            if let Some(ui) = ui.upgrade() {
                ui.settings_changed();
            }
        });
        let ui = Rc::downgrade(self);
        settings.on_restore_shortcuts(move || {
            if let Some(ui) = ui.upgrade() {
                if ui.busy.get() {
                    return ui.show_message(BUSY);
                }
                ui.show_message("Restoring your shortcuts…");
                ui.change_shortcuts(hotkey::reset, |ui, result| {
                    let result = result.and_then(|()| ui.update_config(|config| config.hotkey.clear()));
                    ui.show_message(&result.err().unwrap_or_else(|| {
                        "Your original shortcuts are back. Choose a hotkey to use Cmd+Space again.".into()
                    }));
                });
            }
        });
        Ok(settings)
    }

    fn change_hotkey(&self, accel: &str) {
        if self.busy.get() {
            return self.show_message(BUSY);
        }
        self.show_message("Changing the hotkey…");
        let accel = accel.to_owned();
        let wanted = accel.clone();
        let before = config::load::<Config>(&config_path()).hotkey;
        let change = move || {
            hotkey::set(&wanted).inspect_err(|_| {
                // A failure can come after the change was made, so go back to what the settings show.
                if !before.is_empty() {
                    let _ = hotkey::set(&before);
                }
            })
        };
        self.change_shortcuts(change, move |ui, result| {
            let result = result.and_then(|()| ui.update_config(|config| config.hotkey = accel));
            ui.show_message(&result.err().unwrap_or_default());
        });
    }

    fn settings_changed(&self) {
        let Some(settings) = self.settings.get() else { return };
        let autostart = settings.get_autostart();
        let mut autostart_changed = false;
        let saved = self.update_config(|config| {
            config.theme = match settings.get_theme() {
                1 => ThemeChoice::Light,
                2 => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            };
            config.solid = settings.get_solid();
            autostart_changed = std::mem::replace(&mut config.autostart, autostart) != autostart;
        });
        self.apply_theme(settings.global::<Theme>());
        self.apply_theme(self.search.global::<Theme>());
        self.refresh_glass();
        let login = if autostart_changed { autostart::set(autostart) } else { Ok(()) }
            .map_err(|error| format!("Start at login could not be changed: {error}"));
        self.show_message(&saved.and(login).err().unwrap_or_default());
    }

    fn show_message(&self, message: &str) {
        if let Some(settings) = self.settings.get() {
            settings.set_hotkey_label(hotkey_label(&self.config.borrow().hotkey).into());
            settings.set_message(message.into());
        }
    }

    fn show_glass_state(&self, settings: &SettingsWindow) {
        let (status, help) = match self.glass.get() {
            Glass::Live { .. } => ("Live: your desktop blurs what is behind the panel.", ""),
            Glass::Solid if self.config.borrow().solid => ("Solid, as you chose.", ""),
            Glass::Solid if cfg!(target_os = "linux") => (
                "Solid: nothing is blurring the background yet.",
                "For live glass, install the GNOME extension Blur my Shell. In its settings for applications, turn on blur, turn off dynamic opacity, set opacity to 255, and add cmdspace to the list.",
            ),
            Glass::Solid => ("Solid: your system has transparency turned off.", ""),
        };
        settings.set_glass_status(status.into());
        settings.set_glass_help(help.into());
    }
}

fn hotkey_label(accel: &str) -> String {
    if accel.is_empty() {
        "Not set".into()
    } else {
        accel::label(accel)
    }
}

/// What to bind by hand on desktops where we cannot set the hotkey.
fn manual_command() -> String {
    let program = std::env::current_exe().map_or("cmdspace".into(), |path| path.display().to_string());
    hotkey::command(&program)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Option<Command> {
        parse_args(&list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn commands_are_understood_and_others_refused() {
        assert_eq!(args(&[]), Some(Command::Start));
        assert_eq!(args(&["toggle"]), Some(Command::Toggle));
        assert_eq!(args(&["settings"]), Some(Command::Settings));
        assert_eq!(args(&["reset-shortcuts"]), Some(Command::ResetShortcuts));
        assert_eq!(args(&["--version"]), Some(Command::Version));
        assert_eq!(args(&["--help"]), Some(Command::Help));
        assert_eq!(args(&["Toggle"]), None);
        assert_eq!(args(&["toggle", "now"]), None);
    }

    #[test]
    fn closes_only_when_focus_is_lost_after_being_gained() {
        let showing = Showing::default();
        assert!(!showing.focus_changed(true) && !showing.focus_changed(false), "ignored while closed");
        showing.set(true);
        assert!(!showing.focus_changed(false), "the stray loss just after showing");
        assert!(!showing.focus_changed(true));
        assert!(showing.focus_changed(false), "a real loss closes");
        showing.set(false);
        showing.set(true);
        assert!(!showing.focus_changed(false), "each showing starts afresh");
    }

    #[test]
    fn app_names_show_what_they_hold() {
        assert_eq!(plain("Files\nand\u{2028}more"), "Files and more");
        assert_eq!(plain("Evil\u{202e}xoferiF\u{200b}\u{61c}\u{e0041}"), "EvilxoferiF");
        assert_eq!(
            plain("\u{6a9}\u{62a}\u{627}\u{628}\u{200c}\u{647}\u{627}"),
            "\u{6a9}\u{62a}\u{627}\u{628}\u{200c}\u{647}\u{627}",
            "Persian needs this one"
        );
    }

    #[test]
    fn stale_results_are_dropped() {
        let answers = Answers::default();
        let (old, new) = (answers.ask(), answers.ask());
        assert!(!answers.accept(old), "the user has typed on");
        assert!(answers.accept(new));
        answers.ask(); // The window closed.
        assert!(!answers.accept(new));
    }

    #[test]
    fn enter_waits_for_the_newest_answer() {
        let answers = Answers::default();
        let old = answers.ask();
        assert!(answers.accept(old) && answers.enter(), "the answer is on screen");
        let new = answers.ask();
        assert!(!answers.enter(), "the rows on screen belong to older text");
        assert!(answers.accept(new) && answers.enter.take());
        answers.ask();
        assert!(!answers.enter());
        let newer = answers.ask();
        assert!(answers.accept(newer) && !answers.enter.take(), "typing on cancels it");
    }

    #[test]
    fn only_the_newest_waiting_query_is_answered() {
        let dir = tempfile::tempdir().unwrap();
        let app = App { id: "a.desktop".into(), name: "Alpha".into(), ..App::default() };
        let searcher =
            Searcher { apps: vec![app], usage_path: dir.path().join("usage.json"), ..Searcher::default() };
        let (send, tasks) = channel();
        for (id, text) in [(1, "x"), (2, "al"), (3, "alpha")] {
            send.send(Task::Query(id, text.into())).unwrap();
        }
        send.send(Task::Opened("a.desktop".into())).unwrap();
        drop(send);
        let answered = RefCell::new(Vec::new());
        searcher.run(tasks, |id, _, _| answered.borrow_mut().push(id));
        assert_eq!(*answered.borrow(), [3]);
        let saved: Usage = config::load(&dir.path().join("usage.json"));
        assert_eq!(saved.0["a.desktop"].count, 1);
    }

    #[test]
    fn panel_is_centred_a_quarter_down_on_its_own_screen() {
        let at = |x, y, w, h, panel| {
            let p = panel_position(PhysicalPosition::new(x, y), PhysicalSize::new(w, h), panel);
            (p.x, p.y)
        };
        assert_eq!(at(0, 0, 1920, 1080, 640.0), (640, 270));
        assert_eq!(at(1920, 100, 2560, 1440, 1280.0), (2560, 460));
        assert_eq!(at(0, 0, 500, 400, 640.0), (0, 100), "never off the left edge");
    }
}
