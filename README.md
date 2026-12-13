# RustBrowser

Un browser desktop con schede, scritto in Rust, con il motore **WebKitGTK** e
l'interfaccia **GTK3**. Include l'importazione di segnalibri, cronologia e
cookie da Chrome, Chromium, Edge, Brave, Vivaldi e Opera.

> **Limite importante e dichiarato**: questo progetto **non** contiene un motore
> di rendering proprio. Chrome (Blink) e Firefox (Gecko) sono milioni di righe di
> codice. RustBrowser usa WebKitGTK, un motore reale e mantenuto (base di Safari
> ed Epiphany), con tutta la logica del browser scritta in Rust.
> Non sono disponibili: estensioni Chrome, sincronizzazione cloud, autofill delle
> password, DRM Widevine.

## Funzioni

- Schede multiple (trascinabili), nuova scheda, riapri scheda chiusa
- Finestra privata con archivio dati isolato ed effimero
- Avvio su `https://www.google.com/`; barra indirizzi con ricerca (Google predefinito, DuckDuckGo, Bing) e riconoscimento degli host
- Indietro, avanti, ricarica, stop, pagina iniziale
- Segnalibri: stella in barra e gestore con ricerca ed eliminazione
- Cronologia con ricerca, eliminazione singola e cancellazione totale
- Download: cartella di destinazione, registro persistente
- Trova nella pagina, zoom, stampa, strumenti sviluppatore, schermo intero
- Ripristino delle schede all'avvio
- Gestione permessi dei siti (notifiche, geolocalizzazione, ...)
- User agent Chrome opzionale per i siti che rifiutano WebKit
- Import da Chrome: segnalibri, cronologia, cookie (con decifratura AES)

## Scorciatoie

| Tasto | Azione |
| --- | --- |
| Ctrl+T | Nuova scheda |
| Ctrl+W | Chiudi scheda |
| Ctrl+Shift+T | Riapri scheda chiusa |
| Ctrl+Shift+N | Finestra privata |
| Ctrl+L | Modifica indirizzo |
| Ctrl+R / F5 | Ricarica |
| Ctrl+D | Aggiungi o togli segnalibro |
| Ctrl+F | Trova nella pagina |
| Ctrl+H | Cronologia |
| Ctrl+Shift+O | Segnalibri |
| Ctrl+J | Download |
| Ctrl+P | Stampa |
| Ctrl+più / Ctrl+meno / Ctrl+0 | Zoom |
| Alt+← / Alt+→ | Indietro / Avanti |
| F11 | Schermo intero |
| F12 | Strumenti sviluppatore |
| Esc | Chiudi barra di ricerca |

## Windows 11: eseguibile pronto

Ogni push su `master` compila il port nativo Windows su GitHub Actions e pubblica
il file `.exe`:

**Download:** <https://github.com/GiovanniDAgnese-paper/rust-browser/releases/download/windows-latest/rust-browser.exe>

Requisiti: Windows 11 e Microsoft Edge WebView2 Runtime (già presente su Windows
aggiornato). Non serve installare nulla: il `.exe` è autonomo.

Il port Windows (`win/`) usa **WebView2** (il motore di Edge) tramite i crate
`wry` e `tao`. Funzioni presenti: schede, navigazione, ricerca, segnalibri,
cronologia, download, trova nella pagina, zoom, stampa, strumenti sviluppatore,
finestra privata e import di segnalibri e cronologia da Chrome, Edge, Brave,
Opera, Chromium, Vivaldi. I cookie di Chrome su Windows non sono importabili
(cifratura DPAPI legata all'account Windows).

La guida passo passo è in [docs/INSTALL-WINDOWS-11.md](docs/INSTALL-WINDOWS-11.md).

## Requisiti (Linux)

- Rust stabile (`rustup`)
- `pkg-config`, `build-essential`
- `libgtk-3-dev`, `libwebkit2gtk-4.1-dev`, `libsqlite3-dev`, `libsecret-1-dev`

Ubuntu / Debian:

```bash
sudo apt update
sudo apt install -y build-essential pkg-config libgtk-3-dev \
  libwebkit2gtk-4.1-dev libsqlite3-dev libsecret-1-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
```

## Compilare ed eseguire

```bash
git clone https://github.com/GiovanniDAgnese-paper/rust-browser.git
cd rust-browser
cargo build --release
./target/release/rust-browser
```

I dati dell'utente stanno in `~/.local/share/rust-browser/`:

- `browser.db` — segnalibri, cronologia, download, impostazioni
- archivio WebKit (cookie, cache, localStorage) nella stessa cartella

## Import da Chrome

Menu (☰) → **Importa dati da Chrome…**

Il programma cerca i profili in `~/.config/google-chrome`, `~/.config/chromium`,
`~/.config/microsoft-edge`, `~/.config/BraveSoftware/Brave-Browser`,
`~/.config/vivaldi`, `~/.config/opera`. Puoi scegliere il profilo dall'elenco.

Cosa viene importato:

- **Segnalibri** dal file JSON `Bookmarks`, con le cartelle
- **Cronologia** dal database SQLite `History`, con conteggio visite e date
- **Cookie** dal database `Cookies`, decifrati con AES-128-CBC. La chiave viene
  cercata nel portachiavi di sistema tramite `secret-tool`
  (`Chrome Safe Storage`); se non è disponibile si prova la chiave di base
  `peanuts` usata dai profili senza portachiavi.

Cosa **non** viene importato:

- Password: restano nel portachiavi di Chrome.
- Account: un account Google non è un file. Le sessioni possono restare attive
  grazie ai cookie importati, ma i provider possono invalidarle perché legate al
  dispositivo. Per l'accesso serve una nuova login.

## Windows 11

Il codice attuale usa GTK3 e WebKitGTK: gira su Windows 11 tramite **WSL2 + WSLg**.
La guida passo passo è in [docs/INSTALL-WINDOWS-11.md](docs/INSTALL-WINDOWS-11.md).

Una build **nativa** per Windows 11 richiede un port dell'interfaccia a WebView2
(crate `wry`). Non è inclusa: il codice non compila su Windows nativo.

## Struttura

```
src/main.rs            browser Linux: interfaccia GTK, schede, navigazione, dialoghi
src/store.rs           storage SQLite: segnalibri, cronologia, download, impostazioni
src/chrome_import.rs   lettura profili Chrome e decifratura cookie (Linux)
win/src/main.rs        browser Windows: finestra tao + pagine WebView2 (wry)
win/src/store.rs       storage SQLite del port Windows
win/src/chrome_import.rs  import da Chrome/Edge/Brave su Windows
win/src/ui.html        barra strumenti e schede del port Windows
```

## Test

```bash
cargo test
```

Due test coprono la decifratura dei cookie (round-trip AES) e l'import di
segnalibri e cronologia da un profilo sintetico.

## Licenza

MIT. Vedi [LICENSE](LICENSE).
