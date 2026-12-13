// RustBrowser - a desktop web browser written in Rust on top of the WebKitGTK engine.
mod chrome_import;
mod store;

use gtk::prelude::*;
use gtk::{
    gdk, gio, glib, pango, Application, ApplicationWindow, Box as GtkBox, Button, CheckButton,
    ComboBoxText, Dialog, DialogFlags, Entry, Grid, HeaderBar, Label, ListBox, ListBoxRow,
    MenuButton, Notebook, Orientation, Popover, ProgressBar, ResponseType, Revealer,
    ScrolledWindow, Separator, Switch,
};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use webkit2gtk::{
    CookieManagerExt, DownloadExt, FindControllerExt, FindOptions, HitTestResultExt,
    NavigationAction, PermissionRequestExt, PrintOperationExt, SettingsExt, URIRequestExt,
    WebContext, WebContextExt, WebInspectorExt, WebView, WebViewExt,
};

const APP_ID: &str = "org.rustbrowser.RustBrowser";
const DEFAULT_HOME: &str = "https://www.google.com/";
const CHROME_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

struct TabData {
    webview: WebView,
    title_label: Label,
}

struct App {
    window: ApplicationWindow,
    notebook: Notebook,
    url_entry: Entry,
    reload_btn: Button,
    back_btn: Button,
    forward_btn: Button,
    star_btn: Button,
    progress: ProgressBar,
    status: Label,
    find_bar: Revealer,
    find_entry: Entry,
    find_status: Label,
    menu_btn: MenuButton,
    new_tab_btn: Button,
    fullscreen: Cell<bool>,
    db: Rc<store::Store>,
    context: WebContext,
    private: bool,
    tabs: RefCell<Vec<Rc<TabData>>>,
    closed: RefCell<Vec<String>>,
    zoom: Cell<f64>,
}

fn nav_button(icon: &str, tip: &str) -> Button {
    let b = Button::from_icon_name(Some(icon), gtk::IconSize::LargeToolbar);
    b.set_relief(gtk::ReliefStyle::None);
    b.set_tooltip_text(Some(tip));
    b.set_focus_on_click(false);
    b
}

fn fmt_time(ts: i64) -> String {
    glib::DateTime::from_unix_local(ts)
        .ok()
        .and_then(|dt| dt.format("%d/%m/%Y %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn downloads_dir() -> PathBuf {
    let cfg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));
    if let Ok(text) = std::fs::read_to_string(cfg.join("user-dirs.dirs")) {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("XDG_DOWNLOAD_DIR=") {
                let path = rest.trim().trim_matches('"').replace("$HOME", &home_dir().to_string_lossy());
                let p = PathBuf::from(path);
                if p.is_dir() {
                    return p;
                }
            }
        }
    }
    for name in ["Downloads", "Scaricati", "Scarica"] {
        let p = home_dir().join(name);
        if p.is_dir() {
            return p;
        }
    }
    let p = home_dir().join("Downloads");
    let _ = std::fs::create_dir_all(&p);
    p
}

fn unique_path(dir: &PathBuf, name: &str) -> PathBuf {
    let clean: String = name
        .chars()
        .map(|c| if c == '/' || c == '\0' { '_' } else { c })
        .collect();
    let candidate = dir.join(&clean);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{}", e)),
        None => (clean.clone(), String::new()),
    };
    for i in 1..1000 {
        let p = dir.join(format!("{} ({}){}", stem, i, ext));
        if !p.exists() {
            return p;
        }
    }
    candidate
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

impl App {
    fn build(application: &Application, private: bool) -> Rc<App> {
        let window = ApplicationWindow::new(application);
        window.set_default_size(1280, 840);
        window.set_title(if private {
            "RustBrowser — finestra privata"
        } else {
            "RustBrowser"
        });

        let header = HeaderBar::new();
        header.set_show_close_button(true);
        window.set_titlebar(Some(&header));

        let new_tab_btn = nav_button("tab-new-symbolic", "Nuova scheda (Ctrl+T)");
        header.pack_start(&new_tab_btn);

        let menu_btn = MenuButton::new();
        menu_btn.set_image(Some(&gtk::Image::from_icon_name(
            Some("open-menu-symbolic"),
            gtk::IconSize::LargeToolbar,
        )));
        menu_btn.set_relief(gtk::ReliefStyle::None);
        menu_btn.set_tooltip_text(Some("Menu"));
        header.pack_end(&menu_btn);

        let toolbar = GtkBox::new(Orientation::Horizontal, 4);
        toolbar.set_border_width(6);
        toolbar.style_context().add_class("toolbar");

        let back_btn = nav_button("go-previous-symbolic", "Indietro (Alt+←)");
        let forward_btn = nav_button("go-next-symbolic", "Avanti (Alt+→)");
        let reload_btn = nav_button("view-refresh-symbolic", "Ricarica (Ctrl+R)");
        let home_btn = nav_button("go-home-symbolic", "Pagina iniziale");

        let url_entry = Entry::new();
        url_entry.set_placeholder_text(Some("Cerca o digita un indirizzo"));
        url_entry.set_hexpand(true);
        url_entry.set_width_chars(60);

        let star_btn = nav_button("non-starred-symbolic", "Aggiungi ai segnalibri (Ctrl+D)");

        toolbar.pack_start(&back_btn, false, false, 0);
        toolbar.pack_start(&forward_btn, false, false, 0);
        toolbar.pack_start(&reload_btn, false, false, 0);
        toolbar.pack_start(&home_btn, false, false, 0);
        toolbar.pack_start(&url_entry, true, true, 4);
        toolbar.pack_start(&star_btn, false, false, 0);

        let progress = ProgressBar::new();
        progress.set_show_text(false);
        progress.set_size_request(120, -1);
        progress.set_valign(gtk::Align::Center);
        toolbar.pack_start(&progress, false, false, 6);

        // Find in page bar
        let find_bar = Revealer::new();
        find_bar.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        let find_box = GtkBox::new(Orientation::Horizontal, 4);
        find_box.set_border_width(6);
        let find_label = Label::new(Some("Trova nella pagina:"));
        let find_entry = Entry::new();
        find_entry.set_hexpand(true);
        let find_prev = nav_button("go-up-symbolic", "Risultato precedente");
        let find_next = nav_button("go-down-symbolic", "Risultato successivo");
        let find_status = Label::new(None);
        let find_close = nav_button("window-close-symbolic", "Chiudi (Esc)");
        find_box.pack_start(&find_label, false, false, 0);
        find_box.pack_start(&find_entry, true, true, 0);
        find_box.pack_start(&find_status, false, false, 6);
        find_box.pack_start(&find_prev, false, false, 0);
        find_box.pack_start(&find_next, false, false, 0);
        find_box.pack_start(&find_close, false, false, 0);
        find_bar.add(&find_box);

        let notebook = Notebook::new();
        notebook.set_scrollable(true);
        notebook.set_show_border(false);
        notebook.set_tab_pos(gtk::PositionType::Top);

        let status = Label::new(Some(""));
        status.set_halign(gtk::Align::Start);
        status.set_xalign(0.0);
        status.set_ellipsize(pango::EllipsizeMode::Middle);
        status.set_margin_start(8);
        status.set_margin_bottom(2);
        status.set_opacity(0.75);

        let vbox = GtkBox::new(Orientation::Vertical, 0);
        vbox.pack_start(&toolbar, false, false, 0);
        vbox.pack_start(&find_bar, false, false, 0);
        vbox.pack_start(&notebook, true, true, 0);
        vbox.pack_start(&status, false, false, 0);
        window.add(&vbox);

        let context = if private {
            WebContext::new_ephemeral()
        } else {
            WebContext::new()
        };
        context.set_cache_model(webkit2gtk::CacheModel::WebBrowser);

        let app = Rc::new(App {
            window,
            notebook,
            url_entry,
            reload_btn,
            back_btn,
            forward_btn,
            star_btn,
            progress,
            status,
            find_bar,
            find_entry,
            find_status,
            menu_btn,
            new_tab_btn,
            fullscreen: Cell::new(false),
            db: Rc::new(store::Store::open()),
            context,
            private,
            tabs: RefCell::new(Vec::new()),
            closed: RefCell::new(Vec::new()),
            zoom: Cell::new(1.0),
        });

        app.wire(&home_btn, &find_prev, &find_next, &find_close, &find_label);
        app.show();
        app.start();
        app
    }

    // ------------------------------------------------------------ wiring

    fn wire(
        self: &Rc<Self>,
        home_btn: &Button,
        find_prev: &Button,
        find_next: &Button,
        find_close: &Button,
        _find_label: &Label,
    ) {
        {
            let app = self.clone();
            self.back_btn.connect_clicked(move |_| app.go_back());
        }
        {
            let app = self.clone();
            self.forward_btn.connect_clicked(move |_| app.go_forward());
        }
        {
            let app = self.clone();
            self.reload_btn.connect_clicked(move |_| app.reload_or_stop());
        }
        {
            let app = self.clone();
            home_btn.connect_clicked(move |_| {
                let home = app.homepage();
                app.open(&home);
            });
        }
        {
            let app = self.clone();
            self.url_entry.connect_activate(move |entry| {
                let text = entry.text().to_string();
                let url = app.resolve_url(&text);
                entry.set_text(&url);
                app.open(&url);
                if let Some(wv) = app.current_webview() {
                    wv.grab_focus();
                }
            });
        }
        {
            let app = self.clone();
            self.star_btn.connect_clicked(move |_| app.toggle_bookmark());
        }
        {
            let app = self.clone();
            self.notebook.connect_switch_page(move |_, _, _| app.sync_ui());
        }
        {
            let app = self.clone();
            self.find_entry.connect_changed(move |e| app.find_start(&e.text()));
        }
        {
            let app = self.clone();
            find_next.connect_clicked(move |_| app.find_step(true));
        }
        {
            let app = self.clone();
            find_prev.connect_clicked(move |_| app.find_step(false));
        }
        {
            let app = self.clone();
            find_close.connect_clicked(move |_| app.hide_find());
        }
        {
            let pop = self.build_menu();
            self.menu_btn.set_popover(Some(&pop));
        }
        {
            let app = self.clone();
            self.notebook.connect_page_reordered(move |_, _, _| app.sync_ui());
        }
        {
            let app = self.clone();
            self.new_tab_btn.connect_clicked(move |_| {
                app.new_tab(None, true);
                app.url_entry.grab_focus();
            });
        }
        {
            let app = self.clone();
            self.window.connect_key_press_event(move |_, event| app.on_key(event));
        }
        {
            let app = self.clone();
            self.window.connect_delete_event(move |_, _| {
                app.save_session();
                glib::Propagation::Proceed
            });
        }
        {
            let app = self.clone();
            self.context.connect_download_started(move |_, download| {
                app.on_download(download);
            });
        }
    }

    fn build_menu(self: &Rc<Self>) -> Popover {
        let pop = Popover::new(Some(&self.menu_btn));
        let vbox = GtkBox::new(Orientation::Vertical, 0);
        vbox.set_border_width(4);
        vbox.set_width_request(280);

        let add = |label: &str, accel: &str, f: Box<dyn Fn()>| {
            menu_item(&vbox, &pop, label, accel, f);
        };

        {
            let app = self.clone();
            add("Nuova scheda", "Ctrl+T", Box::new(move || app.new_tab(None, true)));
        }
        {
            let app = self.clone();
            add(
                "Nuova finestra privata",
                "Ctrl+Shift+N",
                Box::new(move || app.new_private_window()),
            );
        }
        {
            let app = self.clone();
            add(
                "Riapri scheda chiusa",
                "Ctrl+Shift+T",
                Box::new(move || app.reopen_tab()),
            );
        }
        vbox.pack_start(&Separator::new(Orientation::Horizontal), false, false, 4);
        {
            let app = self.clone();
            add("Segnalibri", "Ctrl+Shift+O", Box::new(move || app.show_bookmarks()));
        }
        {
            let app = self.clone();
            add("Cronologia", "Ctrl+H", Box::new(move || app.show_history()));
        }
        {
            let app = self.clone();
            add("Download", "Ctrl+J", Box::new(move || app.show_downloads()));
        }
        {
            let app = self.clone();
            add(
                "Trova nella pagina",
                "Ctrl+F",
                Box::new(move || app.show_find()),
            );
        }
        vbox.pack_start(&Separator::new(Orientation::Horizontal), false, false, 4);
        {
            let app = self.clone();
            add("Zoom avanti", "Ctrl++", Box::new(move || app.zoom_by(1.1)));
        }
        {
            let app = self.clone();
            add("Zoom indietro", "Ctrl+-", Box::new(move || app.zoom_by(1.0 / 1.1)));
        }
        {
            let app = self.clone();
            add("Zoom 100%", "Ctrl+0", Box::new(move || app.zoom_reset()));
        }
        {
            let app = self.clone();
            add(
                "Stampa pagina",
                "Ctrl+P",
                Box::new(move || app.print_page()),
            );
        }
        {
            let app = self.clone();
            add(
                "Strumenti sviluppatore",
                "F12",
                Box::new(move || app.devtools()),
            );
        }
        vbox.pack_start(&Separator::new(Orientation::Horizontal), false, false, 4);
        {
            let app = self.clone();
            add(
                "Importa dati da Chrome…",
                "",
                Box::new(move || app.show_import()),
            );
        }
        {
            let app = self.clone();
            add(
                "Impostazioni",
                "",
                Box::new(move || app.show_settings()),
            );
        }

        vbox.show_all();
        pop.add(&vbox);
        pop
    }

    // ------------------------------------------------------------ pages

    fn create_webview(self: &Rc<Self>) -> WebView {
        let wv: WebView = WebView::builder().web_context(&self.context).build();
        wv.set_hexpand(true);
        wv.set_vexpand(true);
        if let Some(s) = WebViewExt::settings(&wv) {
            s.set_enable_developer_extras(true);
            s.set_enable_webgl(true);
            s.set_enable_smooth_scrolling(true);
            s.set_media_playback_requires_user_gesture(true);
            s.set_hardware_acceleration_policy(webkit2gtk::HardwareAccelerationPolicy::Always);
            if self.db.setting("chrome_ua", "0") == "1" {
                s.set_user_agent(Some(CHROME_UA));
            }
        }

        {
            let app = self.clone();
            wv.connect_load_changed(move |view, event| app.on_load_changed(view, event));
        }
        {
            let app = self.clone();
            wv.connect_title_notify(move |view| app.on_title_changed(view));
        }
        {
            let app = self.clone();
            wv.connect_uri_notify(move |_view| app.sync_ui());
        }
        {
            let app = self.clone();
            wv.connect_is_loading_notify(move |_view| app.sync_ui());
        }
        {
            let app = self.clone();
            wv.connect_estimated_load_progress_notify(move |view| {
                if app.is_current(view) {
                    app.progress.set_fraction(view.estimated_load_progress());
                }
            });
        }
        {
            let app = self.clone();
            wv.connect_create(move |_view, action: &NavigationAction| {
                let new_wv = app.create_webview();
                app.attach(new_wv.clone(), true);
                if let Some(uri) = action.request().and_then(|r| r.uri()).map(|s| s.to_string()) {
                    app.set_status(&uri);
                }
                let widget: gtk::Widget = new_wv.upcast();
                Some(widget)
            });
        }
        {
            wv.connect_permission_request(|_, request| {
                request.allow();
                true
            });
        }
        {
            let app = self.clone();
            wv.connect_enter_fullscreen(move |_| {
                app.window.fullscreen();
                app.fullscreen.set(true);
                true
            });
        }
        {
            let app = self.clone();
            wv.connect_leave_fullscreen(move |_| {
                app.window.unfullscreen();
                app.fullscreen.set(false);
                true
            });
        }
        {
            let app = self.clone();
            wv.connect_mouse_target_changed(move |_, hit, _| {
                let text = hit
                    .link_uri()
                    .map(|s| s.to_string())
                    .or_else(|| hit.image_uri().map(|s| s.to_string()))
                    .unwrap_or_default();
                app.set_status(&text);
            });
        }
        wv
    }

    fn attach(self: &Rc<Self>, wv: WebView, foreground: bool) {
        let title_label = Label::new(Some("Nuova scheda"));
        title_label.set_ellipsize(pango::EllipsizeMode::End);
        title_label.set_max_width_chars(22);
        title_label.set_width_chars(8);
        title_label.set_xalign(0.0);

        let close_btn = Button::from_icon_name(Some("window-close-symbolic"), gtk::IconSize::Menu);
        close_btn.set_relief(gtk::ReliefStyle::None);
        close_btn.set_focus_on_click(false);
        close_btn.set_tooltip_text(Some("Chiudi scheda"));

        let tab_box = GtkBox::new(Orientation::Horizontal, 4);
        tab_box.pack_start(&title_label, true, true, 0);
        tab_box.pack_start(&close_btn, false, false, 0);
        tab_box.show_all();

        let page_num = self.notebook.append_page(&wv, Some(&tab_box));
        if foreground {
            self.notebook.set_current_page(Some(page_num));
        }
        self.tabs.borrow_mut().push(Rc::new(TabData {
            webview: wv.clone(),
            title_label,
        }));
        self.notebook.set_tab_reorderable(&wv, true);

        {
            let app = self.clone();
            let wv2 = wv.clone();
            close_btn.connect_clicked(move |_| app.close_tab(&wv2));
        }
        wv.show();
        tab_box.show_all();
        self.sync_ui();
    }

    fn new_tab(self: &Rc<Self>, url: Option<&str>, foreground: bool) {
        let wv = self.create_webview();
        self.attach(wv.clone(), foreground);
        match url {
            Some(u) if !u.is_empty() => wv.load_uri(u),
            _ => {
                let home = self.homepage();
                wv.load_uri(&home);
            }
        }
    }

    fn tabs_vec(&self) -> Vec<Rc<TabData>> {
        self.tabs.borrow().clone()
    }

    fn current_webview(&self) -> Option<WebView> {
        let idx = self.notebook.current_page()?;
        self.notebook
            .nth_page(Some(idx))
            .and_then(|w| w.downcast::<WebView>().ok())
    }

    fn is_current(&self, wv: &WebView) -> bool {
        self.current_webview().map(|c| c == *wv).unwrap_or(false)
    }

    fn close_tab(self: &Rc<Self>, wv: &WebView) {
        let Some(idx) = self.notebook.page_num(wv) else {
            return;
        };
        let uri = wv.uri().map(|s| s.to_string()).unwrap_or_default();
        if uri.starts_with("http") {
            self.closed.borrow_mut().push(uri);
        }
        self.notebook.remove_page(Some(idx));
        self.tabs.borrow_mut().retain(|t| t.webview != *wv);
        if self.tabs.borrow().is_empty() {
            self.new_tab(None, true);
        }
        self.sync_ui();
    }

    fn reopen_tab(self: &Rc<Self>) {
        if let Some(url) = self.closed.borrow_mut().pop() {
            self.new_tab(Some(&url), true);
        }
    }

    // ------------------------------------------------------------ navigation

    fn homepage(&self) -> String {
        self.db.setting("homepage", DEFAULT_HOME)
    }

    fn search_url(&self, query: &str) -> String {
        let q = percent_encode(query);
        match self.db.setting("searchengine", "google").as_str() {
            "google" => format!("https://www.google.com/search?q={}", q),
            "bing" => format!("https://www.bing.com/search?q={}", q),
            _ => format!("https://duckduckgo.com/?q={}", q),
        }
    }

    fn resolve_url(&self, input: &str) -> String {
        let text = input.trim();
        if text.is_empty() {
            return self.homepage();
        }
        let lower = text.to_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("file://")
            || lower.starts_with("about:")
            || lower.starts_with("data:")
            || lower.starts_with("view-source:")
        {
            return text.to_string();
        }
        let is_host = !text.contains(' ')
            && (text.contains('.')
                || lower.starts_with("localhost")
                || text.contains("://")
                || (text.contains(':') && text.chars().next().is_some_and(|c| c.is_ascii_digit())));
        if is_host {
            format!("https://{}", text)
        } else {
            self.search_url(text)
        }
    }

    fn open(self: &Rc<Self>, url: &str) {
        if let Some(wv) = self.current_webview() {
            wv.load_uri(url);
        } else {
            self.new_tab(Some(url), true);
        }
    }

    fn go_back(&self) {
        if let Some(wv) = self.current_webview() {
            if wv.can_go_back() {
                wv.go_back();
            }
        }
    }

    fn go_forward(&self) {
        if let Some(wv) = self.current_webview() {
            if wv.can_go_forward() {
                wv.go_forward();
            }
        }
    }

    fn reload_or_stop(&self) {
        if let Some(wv) = self.current_webview() {
            if wv.is_loading() {
                wv.stop_loading();
            } else {
                wv.reload();
            }
        }
    }

    fn set_status(&self, text: &str) {
        self.status.set_text(text);
    }

    // ------------------------------------------------------------ state updates

    fn sync_ui(&self) {
        let Some(wv) = self.current_webview() else {
            return;
        };
        self.back_btn.set_sensitive(wv.can_go_back());
        self.forward_btn.set_sensitive(wv.can_go_forward());
        let uri = wv.uri().map(|s| s.to_string()).unwrap_or_default();
        if !self.url_entry.has_focus() {
            self.url_entry.set_text(&uri);
        }
        let title = wv
            .title()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Nuova scheda".to_string());
        self.window.set_title(&format!("{} — RustBrowser", title));
        let starred = self.db.bookmark_has(&uri);
        self.star_btn.set_image(Some(&gtk::Image::from_icon_name(
            Some(if starred {
                "starred-symbolic"
            } else {
                "non-starred-symbolic"
            }),
            gtk::IconSize::LargeToolbar,
        )));
        self.reload_btn.set_image(Some(&gtk::Image::from_icon_name(
            Some(if wv.is_loading() {
                "process-stop-symbolic"
            } else {
                "view-refresh-symbolic"
            }),
            gtk::IconSize::LargeToolbar,
        )));
        self.progress.set_fraction(wv.estimated_load_progress());
        self.progress.set_visible(wv.is_loading());
        wv.set_zoom_level(self.zoom.get());
    }

    fn on_load_changed(self: &Rc<Self>, view: &WebView, event: webkit2gtk::LoadEvent) {
        match event {
            webkit2gtk::LoadEvent::Started => {
                self.set_status("");
            }
            webkit2gtk::LoadEvent::Committed => {
                let uri = view.uri().map(|s| s.to_string()).unwrap_or_default();
                if !self.url_entry.has_focus() {
                    self.url_entry.set_text(&uri);
                }
            }
            webkit2gtk::LoadEvent::Finished => {
                if !self.private {
                    let uri = view.uri().map(|s| s.to_string()).unwrap_or_default();
                    let title = view.title().map(|s| s.to_string()).unwrap_or_default();
                    self.db.history_add(&uri, &title);
                }
            }
            _ => {}
        }
        if self.is_current(view) {
            self.sync_ui();
        }
    }

    fn on_title_changed(&self, view: &WebView) {
        let title = view
            .title()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Nuova scheda".to_string());
        for tab in self.tabs_vec() {
            if tab.webview == *view {
                tab.title_label.set_text(&title);
                tab.title_label.set_tooltip_text(Some(&title));
            }
        }
        if self.is_current(view) {
            self.window.set_title(&format!("{} — RustBrowser", title));
        }
    }

    // ------------------------------------------------------------ bookmarks / find / zoom

    fn toggle_bookmark(&self) {
        let Some(wv) = self.current_webview() else {
            return;
        };
        let url = wv.uri().map(|s| s.to_string()).unwrap_or_default();
        if url.is_empty() {
            return;
        }
        if self.db.bookmark_remove(&url) {
            self.set_status("Segnalibro rimosso");
        } else {
            let title = wv.title().map(|s| s.to_string()).unwrap_or_default();
            self.db.bookmark_add(&url, &title, "");
            self.set_status("Segnalibro aggiunto");
        }
        self.sync_ui();
    }

    fn on_download(self: &Rc<Self>, download: &webkit2gtk::Download) {
        let uri = download
            .request()
            .and_then(|r| r.uri())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let raw_name = uri
            .rsplit('/')
            .next()
            .unwrap_or("download.bin")
            .split(['?', '#'])
            .next()
            .unwrap_or("download.bin")
            .to_string();
        let name = if raw_name.is_empty() {
            "download.bin".to_string()
        } else {
            raw_name
        };
        let dir = downloads_dir();
        let path = unique_path(&dir, &name);
        download.set_destination(&path.to_string_lossy());
        self.set_status(&format!("Download: {}", name));

        let db = self.db.clone();
        let saved = path.clone();
        let url = uri.clone();
        let status = self.status.clone();
        download.connect_finished(move |_| {
            db.download_add(&url, &saved.to_string_lossy(), true);
            status.set_text(&format!("Download completato: {}", saved.display()));
        });
        let db2 = self.db.clone();
        let url2 = uri.clone();
        let saved2 = path.clone();
        download.connect_failed(move |_, _| {
            db2.download_add(&url2, &saved2.to_string_lossy(), false);
        });
    }

    fn show_find(&self) {
        self.find_bar.set_reveal_child(true);
        self.find_entry.grab_focus();
        self.find_entry.select_region(0, -1);
    }

    fn hide_find(&self) {
        self.find_bar.set_reveal_child(false);
        if let Some(wv) = self.current_webview() {
            if let Some(fc) = wv.find_controller() {
                fc.search_finish();
            }
            wv.grab_focus();
        }
    }

    fn find_start(&self, text: &str) {
        let Some(wv) = self.current_webview() else {
            return;
        };
        let Some(fc) = wv.find_controller() else {
            return;
        };
        if text.is_empty() {
            fc.search_finish();
            self.find_status.set_text("");
            return;
        }
        let opts = FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND;
        fc.search(text, opts.bits(), 0);
    }

    fn find_step(&self, forward: bool) {
        if let Some(wv) = self.current_webview() {
            if let Some(fc) = wv.find_controller() {
                if forward {
                    fc.search_next();
                } else {
                    fc.search_previous();
                }
            }
        }
    }

    fn zoom_by(&self, factor: f64) {
        let z = (self.zoom.get() * factor).clamp(0.25, 5.0);
        self.zoom.set(z);
        if let Some(wv) = self.current_webview() {
            wv.set_zoom_level(z);
        }
        self.set_status(&format!("Zoom: {}%", (z * 100.0).round()));
    }

    fn zoom_reset(&self) {
        self.zoom.set(1.0);
        if let Some(wv) = self.current_webview() {
            wv.set_zoom_level(1.0);
        }
        self.set_status("Zoom: 100%");
    }

    fn print_page(&self) {
        if let Some(wv) = self.current_webview() {
            let op = webkit2gtk::PrintOperation::new(&wv);
            op.run_dialog(Some(&self.window));
        }
    }

    fn devtools(&self) {
        if let Some(wv) = self.current_webview() {
            if let Some(inspector) = wv.inspector() {
                inspector.show();
            }
        }
    }

    // ------------------------------------------------------------ windows / session

    fn show(self: &Rc<Self>) {
        self.window.show_all();
        self.find_bar.set_reveal_child(false);
        self.progress.set_visible(false);
    }

    fn start(self: &Rc<Self>) {
        let restore = !self.private && self.db.setting("restore_session", "1") == "1";
        let mut opened = false;
        if restore {
            if let Some(raw) = self.db.meta_get("session") {
                if let Ok(urls) = serde_json::from_str::<Vec<String>>(&raw) {
                    for url in urls {
                        if !url.is_empty() {
                            self.new_tab(Some(&url), false);
                            opened = true;
                        }
                    }
                }
            }
        }
        if !opened {
            self.new_tab(None, true);
        }
        self.sync_ui();
    }

    fn save_session(&self) {
        if self.private {
            return;
        }
        let urls: Vec<String> = self
            .tabs_vec()
            .iter()
            .filter_map(|t| t.webview.uri().map(|s| s.to_string()))
            .filter(|u| !u.is_empty() && !u.contains("accounts.google.com"))
            .collect();
        if let Ok(json) = serde_json::to_string(&urls) {
            self.db.meta_set("session", &json);
        }
    }

    fn new_private_window(self: &Rc<Self>) {
        if let Some(app) = self.window.application() {
            let win = App::build(&app, true);
            win.window.present();
        }
    }

    // ------------------------------------------------------------ keyboard

    fn on_key(self: &Rc<Self>, event: &gdk::EventKey) -> glib::Propagation {
        let ctrl = event.state().contains(gdk::ModifierType::CONTROL_MASK);
        let shift = event.state().contains(gdk::ModifierType::SHIFT_MASK);
        let alt = event.state().contains(gdk::ModifierType::MOD1_MASK);
        let name = event
            .keyval()
            .name()
            .map(|s| s.to_string())
            .unwrap_or_default();

        if name == "Escape" {
            if self.find_bar.reveals_child() {
                self.hide_find();
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        if name == "F12" {
            self.devtools();
            return glib::Propagation::Stop;
        }
        if name == "F11" {
            if self.fullscreen.get() {
                self.window.unfullscreen();
                self.fullscreen.set(false);
            } else {
                self.window.fullscreen();
                self.fullscreen.set(true);
            }
            return glib::Propagation::Stop;
        }
        if name == "F5" {
            self.reload_or_stop();
            return glib::Propagation::Stop;
        }
        if !ctrl {
            if alt && name == "Left" {
                self.go_back();
                return glib::Propagation::Stop;
            }
            if alt && name == "Right" {
                self.go_forward();
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        let mut handled = true;
        match name.as_str() {
            "t" | "T" => {
                if shift {
                    self.reopen_tab();
                } else {
                    self.new_tab(None, true);
                    self.url_entry.grab_focus();
                }
            }
            "w" | "W" => {
                if shift {
                    self.new_private_window();
                } else if let Some(wv) = self.current_webview() {
                    self.close_tab(&wv);
                }
            }
            "n" | "N" => self.new_private_window(),
            "l" | "L" => {
                self.url_entry.grab_focus();
                self.url_entry.select_region(0, -1);
            }
            "r" | "R" => self.reload_or_stop(),
            "d" | "D" => self.toggle_bookmark(),
            "f" | "F" => self.show_find(),
            "p" | "P" => self.print_page(),
            "o" | "O" => self.show_bookmarks(),
            "h" | "H" => self.show_history(),
            "j" | "J" => self.show_downloads(),
            "plus" | "equal" => self.zoom_by(1.1),
            "minus" => self.zoom_by(1.0 / 1.1),
            "0" => self.zoom_reset(),
            "Tab" => {
                let n = self.notebook.n_pages();
                if n > 1 {
                    let cur = self.notebook.current_page().unwrap_or(0) as i32;
                    let next = if shift {
                        (cur - 1 + n as i32) % n as i32
                    } else {
                        (cur + 1) % n as i32
                    };
                    self.notebook.set_current_page(Some(next as u32));
                }
            }
            _ => handled = false,
        }
        if handled {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    }

    // ------------------------------------------------------------ dialogs

    fn show_bookmarks(self: &Rc<Self>) {
        let dialog = Dialog::with_buttons(
            Some("Segnalibri"),
            Some(&self.window),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[("Chiudi", ResponseType::Close)],
        );
        dialog.set_default_size(820, 560);
        let content = dialog.content_area();
        let search = Entry::new();
        search.set_placeholder_text(Some("Cerca nei segnalibri"));
        content.pack_start(&search, false, false, 0);
        let list = ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        let scrolled = ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scrolled.set_child(Some(&list));
        content.pack_start(&scrolled, true, true, 0);

        fill_bookmarks(&list, self, "");
        {
            let list = list.clone();
            let app = self.clone();
            search.connect_changed(move |e| fill_bookmarks(&list, &app, &e.text()));
        }
        dialog.connect_response(|d, _| d.close());
        dialog.show_all();
    }

    fn show_history(self: &Rc<Self>) {
        let dialog = Dialog::with_buttons(
            Some("Cronologia"),
            Some(&self.window),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[("Cancella tutto", ResponseType::Other(1)), ("Chiudi", ResponseType::Close)],
        );
        dialog.set_default_size(820, 560);
        let content = dialog.content_area();
        let search = Entry::new();
        search.set_placeholder_text(Some("Cerca nella cronologia"));
        content.pack_start(&search, false, false, 0);
        let list = ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        let scrolled = ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scrolled.set_child(Some(&list));
        content.pack_start(&scrolled, true, true, 0);

        fill_history(&list, self, "");
        {
            let list = list.clone();
            let app = self.clone();
            search.connect_changed(move |e| fill_history(&list, &app, &e.text()));
        }
        {
            let app = self.clone();
            let list = list.clone();
            let search = search.clone();
            dialog.connect_response(move |d, resp| {
                if resp == ResponseType::Other(1) {
                    app.db.history_clear();
                    fill_history(&list, &app, &search.text());
                } else {
                    d.close();
                }
            });
        }
        dialog.show_all();
    }

    fn show_downloads(self: &Rc<Self>) {
        let dialog = Dialog::with_buttons(
            Some("Download"),
            Some(&self.window),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[("Chiudi", ResponseType::Close)],
        );
        dialog.set_default_size(820, 520);
        let content = dialog.content_area();
        let list = ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        let scrolled = ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scrolled.set_child(Some(&list));
        content.pack_start(&scrolled, true, true, 0);
        fill_downloads(&list, self);
        dialog.connect_response(|d, _| d.close());
        dialog.show_all();
    }

    fn show_settings(self: &Rc<Self>) {
        let dialog = Dialog::with_buttons(
            Some("Impostazioni"),
            Some(&self.window),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[("Chiudi", ResponseType::Close)],
        );
        dialog.set_default_size(620, 460);
        let grid = Grid::new();
        grid.set_row_spacing(12);
        grid.set_column_spacing(16);
        grid.set_border_width(16);
        dialog.content_area().pack_start(&grid, true, true, 0);

        let home_label = Label::new(Some("Pagina iniziale"));
        home_label.set_halign(gtk::Align::Start);
        let home_entry = Entry::new();
        home_entry.set_hexpand(true);
        home_entry.set_text(&self.homepage());
        grid.attach(&home_label, 0, 0, 1, 1);
        grid.attach(&home_entry, 1, 0, 1, 1);

        let engine_label = Label::new(Some("Motore di ricerca"));
        engine_label.set_halign(gtk::Align::Start);
        let engine = ComboBoxText::new();
        engine.append(Some("duckduckgo"), "DuckDuckGo");
        engine.append(Some("google"), "Google");
        engine.append(Some("bing"), "Bing");
        engine.set_active_id(Some(&self.db.setting("searchengine", "google")));
        grid.attach(&engine_label, 0, 1, 1, 1);
        grid.attach(&engine, 1, 1, 1, 1);

        let restore_label = Label::new(Some("Riapri le schede all'avvio"));
        restore_label.set_halign(gtk::Align::Start);
        let restore = Switch::new();
        restore.set_active(self.db.setting("restore_session", "1") == "1");
        restore.set_halign(gtk::Align::Start);
        grid.attach(&restore_label, 0, 2, 1, 1);
        grid.attach(&restore, 1, 2, 1, 1);

        let ua_label = Label::new(Some("User agent Chrome (compatibilità siti)"));
        ua_label.set_halign(gtk::Align::Start);
        let ua = Switch::new();
        ua.set_active(self.db.setting("chrome_ua", "0") == "1");
        ua.set_halign(gtk::Align::Start);
        grid.attach(&ua_label, 0, 3, 1, 1);
        grid.attach(&ua, 1, 3, 1, 1);

        let info = Label::new(Some(&format!(
            "Dati in {}\nCronologia: {} voci",
            store::data_dir().display(),
            self.db.history_count()
        )));
        info.set_halign(gtk::Align::Start);
        info.set_opacity(0.7);
        grid.attach(&info, 0, 4, 2, 1);

        {
            let db = self.db.clone();
            home_entry.connect_changed(move |e| db.meta_set("homepage", &e.text()));
        }
        {
            let db = self.db.clone();
            engine.connect_changed(move |c| {
                if let Some(id) = c.active_id() {
                    db.meta_set("searchengine", &id);
                }
            });
        }
        {
            let db = self.db.clone();
            restore.connect_active_notify(move |s| {
                db.meta_set("restore_session", if s.is_active() { "1" } else { "0" })
            });
        }
        {
            let app = self.clone();
            ua.connect_active_notify(move |s| {
                let on = s.is_active();
                app.db.meta_set("chrome_ua", if on { "1" } else { "0" });
                for tab in app.tabs_vec() {
                    if let Some(st) = WebViewExt::settings(&tab.webview) {
                        st.set_user_agent(if on { Some(CHROME_UA) } else { None });
                    }
                }
            });
        }
        dialog.connect_response(|d, _| d.close());
        dialog.show_all();
    }

    fn show_import(self: &Rc<Self>) {
        let profiles = chrome_import::find_profiles();
        let dialog = Dialog::with_buttons(
            Some("Importa dati da Chrome"),
            Some(&self.window),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[("Chiudi", ResponseType::Close)],
        );
        dialog.set_default_size(700, 520);
        let content = dialog.content_area();

        if profiles.is_empty() {
            let msg = Label::new(Some(
                "Nessun profilo Chrome, Chromium o Edge trovato in ~/.config.\n\n\
                 Apri Chrome almeno una volta su questo computer, oppure copia qui la cartella\n\
                 del profilo (per esempio da Windows: C:\\Users\\<nome>\\AppData\\Local\\\
                 Google\\Chrome\\User Data\\Default) e importala da quella posizione.",
            ));
            msg.set_line_wrap(true);
            msg.set_halign(gtk::Align::Start);
            msg.set_valign(gtk::Align::Start);
            msg.set_margin_top(16);
            content.pack_start(&msg, true, true, 0);
        } else {
            let title = Label::new(Some("Profilo di origine:"));
            title.set_halign(gtk::Align::Start);
            content.pack_start(&title, false, false, 0);
            let combo = ComboBoxText::new();
            for p in &profiles {
                combo.append(Some(&p.dir.to_string_lossy()), &p.label);
            }
            combo.set_active(Some(0));
            content.pack_start(&combo, false, false, 0);

            let bm = CheckButton::with_label("Segnalibri");
            bm.set_active(true);
            let hist = CheckButton::with_label("Cronologia");
            hist.set_active(true);
            let ck = CheckButton::with_label("Cookie e sessioni di accesso");
            ck.set_active(true);
            content.pack_start(&bm, false, false, 0);
            content.pack_start(&hist, false, false, 0);
            content.pack_start(&ck, false, false, 0);

            let run = Button::with_label("Importa ora");
            run.style_context().add_class("suggested-action");
            run.set_halign(gtk::Align::Start);
            content.pack_start(&run, false, false, 0);

            let result = Label::new(Some(""));
            result.set_halign(gtk::Align::Start);
            result.set_valign(gtk::Align::Start);
            result.set_line_wrap(true);
            result.set_selectable(true);
            result.set_xalign(0.0);
            let scrolled = ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
            scrolled.set_child(Some(&result));
            content.pack_start(&scrolled, true, true, 0);

            let profiles = Rc::new(profiles);
            let app = self.clone();
            let combo2 = combo.clone();
            let result2 = result.clone();
            run.connect_clicked(move |_| {
                let idx = combo2.active().unwrap_or(0) as usize;
                let Some(profile) = profiles.get(idx) else {
                    return;
                };
                result2.set_text("Importazione in corso…");
                let (summary, cookies) = chrome_import::import_profile(
                    &profile.dir,
                    &app.db,
                    bm.is_active(),
                    hist.is_active(),
                    ck.is_active(),
                );
                let mut injected = 0usize;
                if !cookies.is_empty() {
                    if let Some(cm) = app.context.cookie_manager() {
                        for k in &cookies {
                            let mut ck = soup::Cookie::new(
                                &k.name,
                                &k.value,
                                &k.domain,
                                &k.path,
                                k.max_age.min(i32::MAX as i64) as i32,
                            );
                            ck.set_secure(k.secure);
                            ck.set_http_only(k.http_only);
                            cm.add_cookie(&mut ck, None::<&gio::Cancellable>, |_| {});
                            injected += 1;
                        }
                    }
                }
                let mut text = format!(
                    "Importazione da {}\n\nSegnalibri: {}\nCronologia: {}\nCookie attivi importati: {}\n",
                    profile.dir.display(),
                    summary.bookmarks,
                    summary.history,
                    injected
                );
                if !summary.notes.is_empty() {
                    text.push_str("\nNote:\n");
                    for n in &summary.notes {
                        text.push_str(&format!("• {}\n", n));
                    }
                }
                text.push_str(
                    "\nNota sugli account: le sessioni web possono restare attive grazie ai cookie \
                     importati, ma Google e altri provider possono invalidarle perché legate al \
                     dispositivo. L'accesso dell'account Google non è trasferibile: serve un nuovo \
                     accesso, dal menu del sito.",
                );
                result2.set_text(&text);
            });
        }
        dialog.connect_response(|d, _| d.close());
        dialog.show_all();
    }
}

// ------------------------------------------------------------ list filling

fn row_scaffold(title: &str, subtitle: &str) -> (ListBoxRow, GtkBox, GtkBox) {
    let row = ListBoxRow::new();
    let hbox = GtkBox::new(Orientation::Horizontal, 10);
    hbox.set_border_width(8);
    let texts = GtkBox::new(Orientation::Vertical, 0);
    let t = Label::new(Some(title));
    t.set_halign(gtk::Align::Start);
    t.set_xalign(0.0);
    t.set_ellipsize(pango::EllipsizeMode::End);
    let s = Label::new(Some(subtitle));
    s.set_halign(gtk::Align::Start);
    s.set_xalign(0.0);
    s.set_ellipsize(pango::EllipsizeMode::Middle);
    s.set_opacity(0.65);
    texts.pack_start(&t, false, false, 0);
    texts.pack_start(&s, false, false, 0);
    hbox.pack_start(&texts, true, true, 0);
    row.add(&hbox);
    (row, hbox, texts)
}

fn clear_list(list: &ListBox) {
    for child in list.children() {
        list.remove(&child);
    }
}

fn fill_bookmarks(list: &ListBox, app: &Rc<App>, query: &str) {
    clear_list(list);
    let q = query.to_lowercase();
    for bm in app.db.bookmarks() {
        if !q.is_empty()
            && !bm.url.to_lowercase().contains(&q)
            && !bm.title.to_lowercase().contains(&q)
            && !bm.folder.to_lowercase().contains(&q)
        {
            continue;
        }
        let title = if bm.title.is_empty() {
            bm.url.clone()
        } else {
            bm.title.clone()
        };
        let subtitle = if bm.folder.is_empty() {
            bm.url.clone()
        } else {
            format!("{}  •  {}", bm.url, bm.folder)
        };
        let (row, hbox, _) = row_scaffold(&title, &subtitle);
        let open = Button::with_label("Apri");
        let del = Button::with_label("Elimina");
        hbox.pack_end(&del, false, false, 0);
        hbox.pack_end(&open, false, false, 0);
        {
            let app = app.clone();
            let url = bm.url.clone();
            open.connect_clicked(move |_| {
                app.new_tab(Some(&url), true);
            });
        }
        {
            let app = app.clone();
            let url = bm.url.clone();
            let list = list.clone();
            let q = query.to_string();
            del.connect_clicked(move |_| {
                app.db.bookmark_remove(&url);
                fill_bookmarks(&list, &app, &q);
            });
        }
        list.add(&row);
    }
    list.show_all();
}

fn fill_history(list: &ListBox, app: &Rc<App>, query: &str) {
    clear_list(list);
    for entry in app.db.history_search(query, 500) {
        let title = if entry.title.is_empty() {
            entry.url.clone()
        } else {
            entry.title.clone()
        };
        let subtitle = format!(
            "{}  •  {} visite  •  {}",
            entry.url, entry.count, fmt_time(entry.visited)
        );
        let (row, hbox, _) = row_scaffold(&title, &subtitle);
        let open = Button::with_label("Apri");
        let del = Button::with_label("Rimuovi");
        hbox.pack_end(&del, false, false, 0);
        hbox.pack_end(&open, false, false, 0);
        {
            let app = app.clone();
            let url = entry.url.clone();
            open.connect_clicked(move |_| {
                app.new_tab(Some(&url), true);
            });
        }
        {
            let app = app.clone();
            let url = entry.url.clone();
            let list = list.clone();
            let q = query.to_string();
            del.connect_clicked(move |_| {
                app.db.history_delete(&url);
                fill_history(&list, &app, &q);
            });
        }
        list.add(&row);
    }
    list.show_all();
}

fn fill_downloads(list: &ListBox, app: &Rc<App>) {
    clear_list(list);
    for d in app.db.downloads() {
        let name = d
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&d.path)
            .to_string();
        let state = if d.done { "completato" } else { "interrotto" };
        let subtitle = format!("{}  •  {}  •  {}", d.path, state, fmt_time(d.ts));
        let (row, hbox, _) = row_scaffold(&name, &subtitle);
        let open_dir = Button::with_label("Cartella");
        hbox.pack_end(&open_dir, false, false, 0);
        {
            let path = d.path.clone();
            open_dir.connect_clicked(move |_| {
                let p = PathBuf::from(&path);
                let dir = p.parent().map(|x| x.to_path_buf()).unwrap_or_else(home_dir);
                let _ = gio::AppInfo::launch_default_for_uri(
                    &format!("file://{}", dir.to_string_lossy()),
                    None::<&gio::AppLaunchContext>,
                );
            });
        }
        {
            let url = d.url.clone();
            let open_url = Button::with_label("Origine");
            hbox.pack_end(&open_url, false, false, 0);
            // Opening happens through the browser window; delegate to a new tab via URI launch.
            open_url.connect_clicked(move |_| {
                let _ = gio::AppInfo::launch_default_for_uri(
                    &url,
                    None::<&gio::AppLaunchContext>,
                );
            });
        }
        list.add(&row);
    }
    list.show_all();
}

fn menu_item<F: Fn() + 'static>(vbox: &GtkBox, pop: &Popover, label: &str, accel: &str, f: F) {
    let b = Button::new();
    b.set_relief(gtk::ReliefStyle::None);
    let hbox = GtkBox::new(Orientation::Horizontal, 16);
    hbox.set_border_width(2);
    let l = Label::new(Some(label));
    l.set_halign(gtk::Align::Start);
    l.set_xalign(0.0);
    l.set_hexpand(true);
    let a = Label::new(Some(accel));
    a.set_opacity(0.55);
    hbox.pack_start(&l, true, true, 0);
    hbox.pack_start(&a, false, false, 0);
    b.add(&hbox);
    let pop = pop.clone();
    b.connect_clicked(move |_| {
        pop.popdown();
        f();
    });
    vbox.pack_start(&b, false, false, 0);
}

fn main() {
    glib::set_prgname(Some("rust-browser"));
    glib::set_application_name("RustBrowser");
    let application = Application::builder().application_id(APP_ID).build();
    application.connect_activate(|app| {
        App::build(app, false);
    });
    let code = application.run();
    std::process::exit(code.into());
}
