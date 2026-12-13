// RustBrowser for Windows 11: native window (tao) + WebView2 pages (wry).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chrome_import;
mod store;

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use serde_json::json;
use tao::{
    dpi::LogicalSize,
    event::{ElementState, Event, KeyEvent, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    keyboard::{KeyCode, ModifiersState},
    window::{Fullscreen, Window, WindowBuilder, WindowId},
};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{NewWindowResponse, PageLoadEvent, Rect, WebView, WebViewBuilder};

const UI_HTML: &str = include_str!("ui.html");
const TOOLBAR_H: f64 = 88.0;
const DEFAULT_HOME: &str = "https://www.google.com/";

enum User {
    Ui { win: usize, body: String },
    Dialog { kind: String, body: String },
}

struct Tab {
    id: u32,
    view: WebView,
    title: String,
    url: String,
    zoom: f64,
}

struct BrowserWindow {
    window: Window,
    id: WindowId,
    ui: WebView,
    tabs: Vec<Tab>,
    active: usize,
    private: bool,
}

struct DialogWin {
    id: WindowId,
    window: Window,
    view: WebView,
    kind: String,
}

struct App {
    me: Weak<RefCell<App>>,
    proxy: EventLoopProxy<User>,
    db: store::Store,
    windows: Vec<BrowserWindow>,
    dialogs: Vec<DialogWin>,
    mods: ModifiersState,
    next_tab: u32,
    closed: Vec<String>,
}

// ---------------------------------------------------------------- helpers

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{:02X}", other)),
        }
    }
    out
}

fn dialog_css() -> &'static str {
    "<style>
       body{margin:0;padding:14px;font:13px 'Segoe UI',system-ui,sans-serif;background:#202124;color:#e8eaed}
       h2{margin:0 0 12px;font-size:16px;font-weight:600}
       .row{display:flex;align-items:center;gap:8px;padding:9px 10px;border-bottom:1px solid #3c4043}
       .row .txt{flex:1;overflow:hidden}
       .row .t{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
       .row .u{font-size:11px;color:#9aa0a6;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
       button{border:0;border-radius:14px;padding:6px 12px;background:#3c4043;color:#e8eaed;font:12px 'Segoe UI',sans-serif;cursor:pointer}
       button:hover{background:#4a4d51}
       button.primary{background:#8ab4f8;color:#202124;font-weight:600}
       input,select{height:32px;border-radius:8px;border:1px solid #3c4043;background:#292a2d;color:#e8eaed;padding:0 10px;font:13px 'Segoe UI',sans-serif;outline:none}
       input:focus{border-color:#8ab4f8}
       .muted{color:#9aa0a6;font-size:12px}
       .block{margin:14px 0;display:flex;gap:8px;align-items:center}
       .note{white-space:pre-wrap;line-height:1.5;color:#c7c9cc;font-size:12px}
     </style>"
}

fn dialog_shell(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"it\"><head><meta charset=\"utf-8\">{}</head><body><h2>{}</h2>{}</body></html>",
        dialog_css(),
        html_escape(title),
        body
    )
}

fn ipc_js() -> &'static str {
    "<script>
       const send=(cmd,arg)=>window.ipc.postMessage(JSON.stringify({cmd,arg}));
       document.querySelectorAll('button[data-act]').forEach(b=>{
         b.addEventListener('click',()=>send(b.dataset.act,b.dataset.arg||''));
       });
     </script>"
}

// ---------------------------------------------------------------- app

impl App {
    fn idx_by_wid(&self, wid: &WindowId) -> Option<usize> {
        self.windows.iter().position(|w| &w.id == wid)
    }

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
        {
            return text.to_string();
        }
        let is_host = !text.contains(' ')
            && (text.contains('.') || lower.starts_with("localhost") || text.contains(':'));
        if is_host {
            format!("https://{}", text)
        } else {
            self.search_url(text)
        }
    }

    fn active_tab(&self, wi: usize) -> Option<&Tab> {
        self.windows.get(wi).and_then(|w| w.tabs.get(w.active))
    }

    fn active_tab_mut(&mut self, wi: usize) -> Option<&mut Tab> {
        self.windows
            .get_mut(wi)
            .and_then(move |w| w.tabs.get_mut(w.active))
    }

    fn navigate(&mut self, wi: usize, url: &str) {
        if let Some(tab) = self.active_tab_mut(wi) {
            tab.url = url.to_string();
            let _ = tab.view.load_url(url);
        }
        self.push_state(wi);
    }

    fn new_window(&mut self, elwt: &EventLoopWindowTarget<User>, private: bool) {
        let window = WindowBuilder::new()
            .with_title(if private {
                "RustBrowser — finestra privata"
            } else {
                "RustBrowser"
            })
            .with_inner_size(LogicalSize::new(1280.0, 840.0))
            .build(elwt)
            .expect("window");
        let id = window.id();
        let wi = self.windows.len();
        let proxy = self.proxy.clone();
        let ui = WebViewBuilder::new()
            .with_html(UI_HTML)
            .with_ipc_handler(move |req| {
                let _ = proxy.send_event(User::Ui {
                    win: wi,
                    body: req.body().clone(),
                });
            })
            .build_as_child(&window)
            .expect("toolbar webview");
        self.windows.push(BrowserWindow {
            window,
            id,
            ui,
            tabs: Vec::new(),
            active: 0,
            private,
        });

        let urls: Vec<String> = if private || self.db.setting("restore_session", "1") != "1" {
            Vec::new()
        } else {
            self.db
                .meta_get("session")
                .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
                .unwrap_or_default()
                .into_iter()
                .filter(|u| u.starts_with("http"))
                .collect()
        };
        if urls.is_empty() {
            self.create_tab(wi, None, true);
        } else {
            let last = urls.len() - 1;
            for (i, url) in urls.into_iter().enumerate() {
                self.create_tab(wi, Some(url), i == last);
            }
        }
        self.relayout(wi);
        self.push_state(wi);
    }

    fn create_tab(&mut self, wi: usize, url: Option<String>, activate: bool) {
        let tid = self.next_tab;
        self.next_tab += 1;
        let target = url.unwrap_or_else(|| self.homepage());
        let me_title = self.me.clone();
        let me_load = self.me.clone();
        let me_download = self.me.clone();
        let view = {
            let bw = &self.windows[wi];
            #[allow(unused_mut)]
            let mut builder = WebViewBuilder::new()
                .with_url(&target)
                .with_devtools(true)
                .with_incognito(bw.private)
                .with_document_title_changed_handler(move |title| {
                    if let Some(app) = me_title.upgrade() {
                        app.borrow_mut().set_tab_title(wi, tid, title);
                    }
                })
                .with_on_page_load_handler(move |event, page_url| {
                    if let Some(app) = me_load.upgrade() {
                        app.borrow_mut().on_load(wi, tid, event, page_url);
                    }
                })
                .with_new_window_req_handler(|_, _| NewWindowResponse::Allow)
                .with_download_started_handler(move |download_url, path| {
                    if let Some(app) = me_download.upgrade() {
                        let mut app = app.borrow_mut();
                        let _ = &mut app;
                        app.db
                            .download_add(&download_url, &path.to_string_lossy());
                    }
                    true
                });
            #[cfg(windows)]
            {
                use wry::WebViewBuilderExtWindows;
                builder = builder.with_browser_accelerator_keys(false);
            }
            builder.build_as_child(&bw.window).expect("page webview")
        };

        let bw = &mut self.windows[wi];
        bw.tabs.push(Tab {
            id: tid,
            view,
            title: "Nuova scheda".to_string(),
            url: target,
            zoom: 1.0,
        });
        if activate || bw.tabs.len() == 1 {
            bw.active = bw.tabs.len() - 1;
        }
        self.relayout(wi);
        self.push_state(wi);
    }

    fn relayout(&self, wi: usize) {
        let Some(bw) = self.windows.get(wi) else {
            return;
        };
        let size = bw.window.inner_size();
        let scale = bw.window.scale_factor().max(0.5);
        let width = size.width.max(1);
        let height = size.height.max(1);
        let toolbar = ((TOOLBAR_H * scale) as u32).min(height);
        let _ = bw.ui.set_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(width, toolbar).into(),
        });
        let content_h = height.saturating_sub(toolbar).max(1);
        for (i, tab) in bw.tabs.iter().enumerate() {
            if i == bw.active {
                let _ = tab.view.set_bounds(Rect {
                    position: PhysicalPosition::new(0, toolbar as i32).into(),
                    size: PhysicalSize::new(width, content_h).into(),
                });
                let _ = tab.view.set_visible(true);
            } else {
                let _ = tab.view.set_visible(false);
            }
        }
    }

    fn push_state(&self, wi: usize) {
        let Some(bw) = self.windows.get(wi) else {
            return;
        };
        let tabs: Vec<serde_json::Value> = bw
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                json!({
                    "id": tab.id,
                    "title": if tab.title.is_empty() { "Nuova scheda" } else { &tab.title },
                    "url": tab.url,
                    "active": i == bw.active
                })
            })
            .collect();
        let url = bw.tabs.get(bw.active).map(|t| t.url.clone()).unwrap_or_default();
        let starred = self.db.bookmark_has(&url);
        let script = format!(
            "render({})",
            json!({ "tabs": tabs, "url": url, "starred": starred })
        );
        let _ = bw.ui.evaluate_script(&script);
    }

    fn set_tab_title(&mut self, wi: usize, tid: u32, title: String) {
        if let Some(bw) = self.windows.get_mut(wi) {
            if let Some(tab) = bw.tabs.iter_mut().find(|t| t.id == tid) {
                tab.title = title.clone();
            }
            let is_active = bw.tabs.get(bw.active).map(|t| t.id) == Some(tid);
            if is_active {
                let label = if title.is_empty() {
                    "RustBrowser".to_string()
                } else {
                    format!("{} — RustBrowser", title)
                };
                bw.window.set_title(&label);
            }
        }
        self.push_state(wi);
    }

    fn on_load(&mut self, wi: usize, tid: u32, event: PageLoadEvent, url: String) {
        let private = self.windows.get(wi).map(|w| w.private).unwrap_or(false);
        match event {
            PageLoadEvent::Started => {
                if let Some(bw) = self.windows.get_mut(wi) {
                    if let Some(tab) = bw.tabs.iter_mut().find(|t| t.id == tid) {
                        tab.url = url;
                    }
                }
                self.push_state(wi);
            }
            PageLoadEvent::Finished => {
                let title = self
                    .windows
                    .get(wi)
                    .and_then(|bw| bw.tabs.iter().find(|t| t.id == tid))
                    .map(|t| t.title.clone())
                    .unwrap_or_default();
                if !private {
                    self.db.history_add(&url, &title);
                }
                let zoom = self
                    .windows
                    .get(wi)
                    .and_then(|bw| bw.tabs.iter().find(|t| t.id == tid))
                    .map(|t| t.zoom)
                    .unwrap_or(1.0);
                if let Some(tab) = self
                    .windows
                    .get_mut(wi)
                    .and_then(|bw| bw.tabs.iter_mut().find(|t| t.id == tid))
                {
                    tab.url = url;
                    let _ = tab
                        .view
                        .evaluate_script(&format!("document.body.style.zoom='{:.3}'", zoom));
                }
                self.push_state(wi);
            }
        }
    }

    fn close_tab(&mut self, wi: usize, tid: u32) {
        let Some(bw) = self.windows.get_mut(wi) else {
            return;
        };
        let Some(pos) = bw.tabs.iter().position(|t| t.id == tid) else {
            return;
        };
        let tab = bw.tabs.remove(pos);
        if tab.url.starts_with("http") {
            self.closed.push(tab.url.clone());
            if self.closed.len() > 25 {
                self.closed.remove(0);
            }
        }
        let _ = tab.view.set_visible(false);
        if bw.tabs.is_empty() {
            self.create_tab(wi, None, true);
            return;
        }
        if bw.active >= bw.tabs.len() {
            bw.active = bw.tabs.len() - 1;
        }
        self.relayout(wi);
        self.push_state(wi);
    }

    fn reopen_tab(&mut self, wi: usize) {
        let Some(url) = self.closed.pop() else {
            return;
        };
        self.create_tab(wi, Some(url), true);
    }

    fn switch_tab(&mut self, wi: usize, tid: u32) {
        if let Some(bw) = self.windows.get_mut(wi) {
            if let Some(pos) = bw.tabs.iter().position(|t| t.id == tid) {
                bw.active = pos;
            }
        }
        self.relayout(wi);
        self.push_state(wi);
    }

    fn toggle_bookmark(&mut self, wi: usize) {
        let Some(tab) = self.active_tab(wi) else {
            return;
        };
        let url = tab.url.clone();
        let title = tab.title.clone();
        if !url.starts_with("http") {
            return;
        }
        if self.db.bookmark_has(&url) {
            self.db.bookmark_remove(&url);
        } else {
            self.db.bookmark_add(&url, &title, "");
        }
        self.push_state(wi);
    }

    fn apply_zoom(&mut self, wi: usize, factor: Option<f64>) {
        if let Some(tab) = self.active_tab_mut(wi) {
            tab.zoom = match factor {
                Some(f) => (tab.zoom * f).clamp(0.25, 5.0),
                None => 1.0,
            };
            let _ = tab
                .view
                .evaluate_script(&format!("document.body.style.zoom='{:.3}'", tab.zoom));
        }
    }

    fn save_session(&self) {
        let urls: Vec<String> = self
            .windows
            .iter()
            .filter(|w| !w.private)
            .flat_map(|w| w.tabs.iter().map(|t| t.url.clone()))
            .filter(|u| u.starts_with("http") && !u.contains("accounts.google.com"))
            .collect();
        if let Ok(raw) = serde_json::to_string(&urls) {
            self.db.meta_set("session", &raw);
        }
    }

    fn on_close(&mut self, wid: &WindowId) -> bool {
        if let Some(dialog) = self.dialogs.iter().find(|d| &d.id == wid) {
            dialog.window.set_visible(false);
            return false;
        }
        if let Some(wi) = self.idx_by_wid(wid) {
            if !self.windows[wi].private {
                self.save_session();
            }
            self.windows[wi].window.set_visible(false);
        }
        self.windows
            .iter()
            .all(|w| !w.window.is_visible())
    }

    // ------------------------------------------------------------ dialogs

    fn close_dialogs(&mut self, kind: &str) {
        for dialog in self.dialogs.iter_mut() {
            if dialog.kind == kind {
                let _ = &dialog.view;
                dialog.window.set_visible(false);
            }
        }
    }

    fn open_dialog(
        &mut self,
        elwt: &EventLoopWindowTarget<User>,
        kind: &'static str,
        title: &str,
        width: f64,
        height: f64,
        html: String,
    ) {
        self.close_dialogs(kind);
        let window = WindowBuilder::new()
            .with_title(title)
            .with_inner_size(LogicalSize::new(width, height))
            .build(elwt)
            .expect("dialog window");
        let id = window.id();
        let proxy = self.proxy.clone();
        let view = WebViewBuilder::new()
            .with_html(html)
            .with_ipc_handler(move |req| {
                let _ = proxy.send_event(User::Dialog {
                    kind: kind.to_string(),
                    body: req.body().clone(),
                });
            })
            .build_as_child(&window)
            .expect("dialog webview");
        self.dialogs.push(DialogWin {
            id,
            window,
            view,
            kind: kind.to_string(),
        });
    }

    fn open_bookmarks(&mut self, elwt: &EventLoopWindowTarget<User>) {
        let rows: String = self
            .db
            .bookmarks()
            .iter()
            .map(|b| {
                let title = if b.title.is_empty() { &b.url } else { &b.title };
                format!(
                    "<div class=\"row\"><div class=\"txt\"><div class=\"t\">{}</div><div class=\"u\">{}</div></div>
                     <button data-act=\"openUrl\" data-arg=\"{}\">Apri</button>
                     <button data-act=\"delBookmark\" data-arg=\"{}\">Elimina</button></div>",
                    html_escape(title),
                    html_escape(&format!("{}{}", b.url, if b.folder.is_empty() { String::new() } else { format!("  •  {}", b.folder) })),
                    html_escape(&b.url),
                    html_escape(&b.url)
                )
            })
            .collect();
        let body = if rows.is_empty() {
            "<p class=\"muted\">Nessun segnalibro. Premi la stella nella barra indirizzi, oppure importa da Chrome.</p>".to_string()
        } else {
            rows
        };
        let html = dialog_shell("Segnalibri", &format!("{}{}", body, ipc_js()));
        self.open_dialog(elwt, "bookmarks", "Segnalibri", 820.0, 560.0, html);
    }

    fn open_history(&mut self, elwt: &EventLoopWindowTarget<User>) {
        let rows: String = self
            .db
            .history_search("", 300)
            .iter()
            .map(|h| {
                let title = if h.title.is_empty() { &h.url } else { &h.title };
                format!(
                    "<div class=\"row\"><div class=\"txt\"><div class=\"t\">{}</div><div class=\"u\">{}</div></div>
                     <button data-act=\"openUrl\" data-arg=\"{}\">Apri</button>
                     <button data-act=\"delHistory\" data-arg=\"{}\">Rimuovi</button></div>",
                    html_escape(title),
                    html_escape(&format!("{}  •  {} visite", h.url, h.count)),
                    html_escape(&h.url),
                    html_escape(&h.url)
                )
            })
            .collect();
        let body = format!(
            "<div class=\"block\"><button data-act=\"clearHistory\">Cancella tutta la cronologia</button></div>{}",
            if rows.is_empty() {
                "<p class=\"muted\">Cronologia vuota.</p>".to_string()
            } else {
                rows
            }
        );
        let html = dialog_shell("Cronologia", &format!("{}{}", body, ipc_js()));
        self.open_dialog(elwt, "history", "Cronologia", 820.0, 560.0, html);
    }

    fn open_downloads(&mut self, elwt: &EventLoopWindowTarget<User>) {
        let rows: String = self
            .db
            .downloads()
            .iter()
            .map(|d| {
                let name = d
                    .path
                    .rsplit(['\\', '/'])
                    .next()
                    .unwrap_or(&d.path)
                    .to_string();
                format!(
                    "<div class=\"row\"><div class=\"txt\"><div class=\"t\">{}</div><div class=\"u\">{}</div></div>
                     <button data-act=\"openPath\" data-arg=\"{}\">Cartella</button></div>",
                    html_escape(&name),
                    html_escape(&d.path),
                    html_escape(&d.path)
                )
            })
            .collect();
        let body = if rows.is_empty() {
            "<p class=\"muted\">Nessun download registrato.</p>".to_string()
        } else {
            rows
        };
        let html = dialog_shell("Download", &format!("{}{}", body, ipc_js()));
        self.open_dialog(elwt, "downloads", "Download", 820.0, 520.0, html);
    }

    fn open_settings(&mut self, elwt: &EventLoopWindowTarget<User>) {
        let homepage = html_escape(&self.homepage());
        let engine = self.db.setting("searchengine", "google");
        let opt = |id: &str, name: &str| {
            format!(
                "<option value=\"{}\"{}>{}</option>",
                id,
                if engine == id { " selected" } else { "" },
                name
            )
        };
        let body = format!(
            "<div class=\"block\"><label>Pagina iniziale</label><input id=\"home\" value=\"{}\" style=\"flex:1\"></div>
             <div class=\"block\"><label>Motore di ricerca</label><select id=\"engine\">{}{}{}</select></div>
             <div class=\"block\"><button class=\"primary\" data-act=\"saveSettings\">Salva</button>
             <span class=\"muted\">Dati in {}</span></div>
             <script>
               document.querySelector('button[data-act=saveSettings]').addEventListener('click',()=>{{
                 const arg=JSON.stringify({{homepage:document.getElementById('home').value,
                                           engine:document.getElementById('engine').value}});
                 window.ipc.postMessage(JSON.stringify({{cmd:'saveSettings',arg}}));
               }});
             </script>",
            homepage,
            opt("duckduckgo", "DuckDuckGo"),
            opt("google", "Google"),
            opt("bing", "Bing"),
            html_escape(&store::data_dir().to_string_lossy())
        );
        let html = dialog_shell("Impostazioni", &body);
        self.open_dialog(elwt, "settings", "Impostazioni", 640.0, 400.0, html);
    }

    fn open_import(&mut self, elwt: &EventLoopWindowTarget<User>) {
        let profiles = chrome_import::find_profiles();
        let mut body = String::new();
        if profiles.is_empty() {
            body.push_str(
                "<p class=\"note\">Nessun profilo Chrome, Edge o Brave trovato per questo utente.
Apri il browser almeno una volta su questo PC.</p>",
            );
        } else {
            body.push_str("<p class=\"muted\">Scegli il profilo da importare (segnalibri e cronologia).</p>");
            for (i, profile) in profiles.iter().enumerate() {
                body.push_str(&format!(
                    "<div class=\"row\"><div class=\"txt\"><div class=\"t\">{}</div><div class=\"u\">{}</div></div>
                     <button data-act=\"runImport\" data-arg=\"{}\">Importa</button></div>",
                    html_escape(&profile.label),
                    html_escape(&profile.dir.to_string_lossy()),
                    i
                ));
            }
        }
        body.push_str(
            "<p class=\"note\">I cookie non vengono importati: su Windows Chrome li cifra con DPAPI,
una chiave legata all'account Windows. Segnalibri e cronologia arrivano tutti; per gli accessi
ai siti serve una nuova login.</p>",
        );
        let html = dialog_shell("Importa da Chrome", &format!("{}{}", body, ipc_js()));
        self.open_dialog(elwt, "import", "Importa da Chrome", 760.0, 560.0, html);
    }

    fn open_find(&mut self, elwt: &EventLoopWindowTarget<User>) {
        let body = "<div class=\"block\"><input id=\"q\" placeholder=\"Testo da cercare\" style=\"flex:1\">
            <button data-act=\"findNext\">Successivo</button>
            <button data-act=\"findPrev\">Precedente</button></div>
            <p class=\"muted\">Premi Invio per cercare. Esc chiude questa finestra.</p>
            <script>
              const q=document.getElementById('q');
              q.focus();
              q.addEventListener('keydown',e=>{
                if(e.key==='Enter'){
                  window.ipc.postMessage(JSON.stringify({cmd:'findNext',arg:q.value}));
                }
                if(e.key==='Escape') window.close();
              });
              document.querySelectorAll('button[data-act]').forEach(b=>{
                b.addEventListener('click',()=>{
                  const cmd=b.dataset.act;
                  window.ipc.postMessage(JSON.stringify({cmd,arg:q.value}));
                });
              });
            </script>";
        let html = dialog_shell("Trova nella pagina", body);
        self.open_dialog(elwt, "find", "Trova nella pagina", 460.0, 190.0, html);
    }

    fn find_in_page(&self, text: &str, backwards: bool) {
        if text.is_empty() {
            return;
        }
        let wi = self.windows.iter().position(|w| !w.private).unwrap_or(0);
        if let Some(tab) = self.active_tab(wi) {
            let script = format!(
                "window.find({}, false, {}, true)",
                json!(text),
                backwards
            );
            let _ = tab.view.evaluate_script(&script);
        }
    }

    fn run_import(&mut self, elwt: &EventLoopWindowTarget<User>, index: usize) {
        let profiles = chrome_import::find_profiles();
        let Some(profile) = profiles.get(index) else {
            return;
        };
        let summary = chrome_import::import_profile(&profile.dir, &self.db);
        let mut body = format!(
            "<p class=\"note\">Profilo: {}\n\nSegnalibri importati: {}\nVoci di cronologia: {}</p>",
            html_escape(&profile.dir.to_string_lossy()),
            summary.bookmarks,
            summary.history
        );
        for note in &summary.notes {
            body.push_str(&format!("<p class=\"note\">• {}</p>", html_escape(note)));
        }
        body.push_str("<div class=\"block\"><button data-act=\"closeDialog\">Chiudi</button></div>");
        let html = dialog_shell("Importazione completata", &format!("{}{}", body, ipc_js()));
        self.open_dialog(elwt, "import", "Importazione completata", 700.0, 480.0, html);
    }

    // ------------------------------------------------------------ messages

    fn handle_ui(&mut self, elwt: &EventLoopWindowTarget<User>, wi: usize, body: &str) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
            return;
        };
        let cmd = value.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
        let arg = value
            .get("arg")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        match cmd {
            "newTab" => self.create_tab(wi, None, true),
            "closeTab" => {
                let tid = arg.parse::<u32>().unwrap_or(0);
                self.close_tab(wi, tid);
            }
            "switchTab" => {
                let tid = arg.parse::<u32>().unwrap_or(0);
                self.switch_tab(wi, tid);
            }
            "navigate" => {
                let url = self.resolve_url(&arg);
                self.navigate(wi, &url);
            }
            "home" => {
                let home = self.homepage();
                self.navigate(wi, &home);
            }
            "back" => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.go_back();
                }
            }
            "forward" => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.go_forward();
                }
            }
            "reload" => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.reload();
                }
            }
            "star" => self.toggle_bookmark(wi),
            "privateWindow" => self.new_window(elwt, true),
            "books" => self.open_bookmarks(elwt),
            "history" => self.open_history(elwt),
            "downloads" => self.open_downloads(elwt),
            "settings" => self.open_settings(elwt),
            "import" => self.open_import(elwt),
            "find" => self.open_find(elwt),
            "zoomIn" => self.apply_zoom(wi, Some(1.1)),
            "zoomOut" => self.apply_zoom(wi, Some(1.0 / 1.1)),
            "zoomReset" => self.apply_zoom(wi, None),
            "print" => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.evaluate_script("window.print()");
                }
            }
            "devtools" => {
                if let Some(tab) = self.active_tab(wi) {
                    tab.view.open_devtools();
                }
            }
            "focusPage" => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.evaluate_script("document.body.focus()");
                }
            }
            _ => {}
        }
    }

    fn handle_dialog(&mut self, elwt: &EventLoopWindowTarget<User>, kind: &str, body: &str) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
            return;
        };
        let cmd = value.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
        let arg = value
            .get("arg")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        match (kind, cmd) {
            ("bookmarks", "openUrl") => {
                let wi = self.windows.iter().position(|w| !w.private).unwrap_or(0);
                self.navigate(wi, &arg);
            }
            ("bookmarks", "delBookmark") => {
                self.db.bookmark_remove(&arg);
                self.open_bookmarks(elwt);
            }
            ("history", "openUrl") => {
                let wi = self.windows.iter().position(|w| !w.private).unwrap_or(0);
                self.navigate(wi, &arg);
            }
            ("history", "delHistory") => {
                self.db.history_delete(&arg);
                self.open_history(elwt);
            }
            ("history", "clearHistory") => {
                self.db.history_clear();
                self.open_history(elwt);
            }
            ("downloads", "openPath") => {
                #[cfg(windows)]
                {
                    let _ = std::process::Command::new("explorer")
                        .arg(format!("/select,{}", arg))
                        .spawn();
                }
                #[cfg(not(windows))]
                {
                    let _ = &arg;
                }
            }
            ("settings", "saveSettings") => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&arg) {
                    let home = v.get("homepage").and_then(|x| x.as_str()).unwrap_or("");
                    let engine = v.get("engine").and_then(|x| x.as_str()).unwrap_or("duckduckgo");
                    if !home.is_empty() {
                        self.db.meta_set("homepage", home);
                    }
                    self.db.meta_set("searchengine", engine);
                }
                self.close_dialogs("settings");
            }
            ("import", "runImport") => {
                let index = arg.parse::<usize>().unwrap_or(0);
                self.run_import(elwt, index);
            }
            ("find", "findNext") => self.find_in_page(&arg, false),
            ("find", "findPrev") => self.find_in_page(&arg, true),
            ("import", "closeDialog") | ("settings", "closeDialog") => {
                self.close_dialogs(kind);
            }
            _ => {}
        }
    }

    fn on_key(&mut self, elwt: &EventLoopWindowTarget<User>, wid: &WindowId, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let Some(wi) = self.idx_by_wid(wid) else {
            return;
        };
        let ctrl = self.mods.contains(ModifiersState::CONTROL);
        let shift = self.mods.contains(ModifiersState::SHIFT);
        let alt = self.mods.contains(ModifiersState::ALT);

        match event.physical_key {
            KeyCode::F12 => {
                if let Some(tab) = self.active_tab(wi) {
                    tab.view.open_devtools();
                }
                return;
            }
            KeyCode::F11 => {
                let window = &self.windows[wi].window;
                let full = window.fullscreen().is_some();
                window.set_fullscreen(if full {
                    None
                } else {
                    Some(Fullscreen::Borderless(None))
                });
                return;
            }
            KeyCode::F5 => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.reload();
                }
                return;
            }
            KeyCode::ArrowLeft if alt => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.go_back();
                }
                return;
            }
            KeyCode::ArrowRight if alt => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.go_forward();
                }
                return;
            }
            KeyCode::Tab if ctrl => {
                let count = self.windows[wi].tabs.len();
                if count > 1 {
                    let current = self.windows[wi].active;
                    let next = if shift {
                        (current + count - 1) % count
                    } else {
                        (current + 1) % count
                    };
                    self.windows[wi].active = next;
                    self.relayout(wi);
                    self.push_state(wi);
                }
                return;
            }
            _ => {}
        }

        if !ctrl {
            return;
        }
        match event.physical_key {
            KeyCode::KeyT => {
                if shift {
                    self.reopen_tab(wi);
                } else {
                    self.create_tab(wi, None, true);
                }
            }
            KeyCode::KeyW => self.close_tab(wi, self.windows[wi].tabs.get(self.windows[wi].active).map(|t| t.id).unwrap_or(0)),
            KeyCode::KeyN if shift => self.new_window(elwt, true),
            KeyCode::KeyL => {
                let _ = self.windows[wi]
                    .ui
                    .evaluate_script("document.getElementById('url').focus();document.getElementById('url').select()");
            }
            KeyCode::KeyR => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.reload();
                }
            }
            KeyCode::KeyD => self.toggle_bookmark(wi),
            KeyCode::KeyF => self.open_find(elwt),
            KeyCode::KeyH => self.open_history(elwt),
            KeyCode::KeyJ => self.open_downloads(elwt),
            KeyCode::KeyO if shift => self.open_bookmarks(elwt),
            KeyCode::KeyP => {
                if let Some(tab) = self.active_tab(wi) {
                    let _ = tab.view.evaluate_script("window.print()");
                }
            }
            KeyCode::Equal | KeyCode::NumpadAdd => self.apply_zoom(wi, Some(1.1)),
            KeyCode::Minus | KeyCode::NumpadSubtract => self.apply_zoom(wi, Some(1.0 / 1.1)),
            KeyCode::Digit0 | KeyCode::Numpad0 => self.apply_zoom(wi, None),
            _ => {}
        }
    }

    fn dispatch(&mut self, elwt: &EventLoopWindowTarget<User>, event: User) {
        match event {
            User::Ui { win, body } => {
                if win < self.windows.len() {
                    self.handle_ui(elwt, win, &body);
                }
            }
            User::Dialog { kind, body } => self.handle_dialog(elwt, &kind, &body),
        }
    }
}

fn main() {
    let event_loop = EventLoopBuilder::<User>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let app = Rc::new(RefCell::new(App {
        me: Weak::new(),
        proxy,
        db: store::Store::open(),
        windows: Vec::new(),
        dialogs: Vec::new(),
        mods: ModifiersState::empty(),
        next_tab: 1,
        closed: Vec::new(),
    }));
    app.borrow_mut().me = Rc::downgrade(&app);

    let mut started = false;
    event_loop.run(move |event, elwt, control_flow| {
        *control_flow = ControlFlow::Wait;
        if !started {
            started = true;
            app.borrow_mut().new_window(elwt, false);
            return;
        }
        match event {
            Event::UserEvent(user) => app.borrow_mut().dispatch(elwt, user),
            Event::WindowEvent { window_id, event, .. } => match event {
                WindowEvent::CloseRequested => {
                    if app.borrow_mut().on_close(&window_id) {
                        *control_flow = ControlFlow::Exit;
                    }
                }
                WindowEvent::Resized(_) => {
                    let wi = app.borrow().idx_by_wid(&window_id);
                    if let Some(wi) = wi {
                        app.borrow().relayout(wi);
                    }
                }
                WindowEvent::ModifiersChanged(modifiers) => {
                    app.borrow_mut().mods = modifiers;
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    app.borrow_mut().on_key(elwt, &window_id, &event);
                }
                _ => {}
            },
            Event::LoopDestroyed => app.borrow().save_session(),
            _ => {}
        }
    });
}
