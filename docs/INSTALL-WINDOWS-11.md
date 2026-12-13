# Installare RustBrowser su Windows 11

Ci sono due modi. Scegli il primo se vuoi solo usare il browser.

| Modo | Cosa ottieni | Tempo |
| --- | --- | --- |
| A. Eseguibile `.exe` | Browser nativo con WebView2, nessuna installazione | 1 minuto |
| B. WSL2 | Build Linux con GTK3/WebKitGTK, compilata da te | 20 minuti |

## Modo A — Eseguibile pronto (consigliato)

1. Scarica il file: <https://github.com/GiovanniDAgnese-paper/rust-browser/releases/download/windows-latest/rust-browser.exe>
2. Se Windows mostra "Windows ha protetto il PC": fai clic su **Ulteriori informazioni** → **Esegui comunque**. Il file non ha una firma digitale a pagamento.
3. Metti `rust-browser.exe` in una cartella tua, per esempio `C:\Program Files\RustBrowser\`.
4. Fai doppio clic su `rust-browser.exe`.

Requisiti: Windows 11 e Microsoft Edge WebView2 Runtime. Su Windows 11 aggiornato
il runtime è già presente. Se il programma non si apre, installa il runtime da
<https://developer.microsoft.com/microsoft-edge/webview2/> (versione *Evergreen
Bootstrapper*).

Per un collegamento sul desktop: clic destro su `rust-browser.exe` → **Mostra altre
opzioni** → **Invia a** → **Desktop (crea collegamento)**.

Dati salvati in `%LOCALAPPDATA%\RustBrowser\browser.db`.

Il file `.exe` è compilato automaticamente da GitHub Actions a ogni push. La
sezione sotto spiega la build manuale con WSL2, che usa il motore WebKitGTK.

## Modo B — WSL2

RustBrowser per Linux usa GTK3 e WebKitGTK, che sono librerie Linux. Su Windows 11
gira dentro **WSL2** con **WSLg**: WSLg mostra le finestre Linux direttamente sul
desktop di Windows. Non serve installare un server grafico separato.

Tempo richiesto: circa 20 minuti. Spazio su disco: circa 4 GB.

> Non esiste ancora un eseguibile nativo `.exe`. Una build nativa richiede un
> port dell'interfaccia a WebView2 e non è inclusa in questo progetto.

---

## Passo 1 — Requisiti

- Windows 11 (versione 22H2 o più recente)
- Virtualizzazione attiva nel BIOS/UEFI
- Connessione internet
- Circa 4 GB liberi

Per controllare la versione: premi `Win + R`, scrivi `winver`, premi Invio.

## Passo 2 — Installa WSL2 con Ubuntu

1. Apri il menu Start.
2. Scrivi `PowerShell`.
3. Fai clic destro su **Windows PowerShell** e scegli **Esegui come amministratore**.
4. Esegui:

```powershell
wsl --install -d Ubuntu
```

5. Attendi il download.
6. Riavvia il computer quando richiesto.

Se WSL è già installato, aggiornalo:

```powershell
wsl --update
wsl --set-default-version 2
```

## Passo 3 — Configura Ubuntu

1. Apri **Ubuntu** dal menu Start. Al primo avvio parte la configurazione.
2. Scegli un nome utente Linux (lettere minuscole, senza spazi).
3. Scegli una password. Non appare mentre la scrivi: è normale.
4. Aggiorna il sistema:

```bash
sudo apt update && sudo apt upgrade -y
```

## Passo 4 — Installa gli strumenti di compilazione

```bash
sudo apt install -y build-essential pkg-config libgtk-3-dev \
  libwebkit2gtk-4.1-dev libsqlite3-dev libsecret-1-dev curl git
```

Questa è la parte più lunga: circa 180 MB di download.

## Passo 5 — Installa Rust

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
rustc --version
```

Deve apparire una versione, per esempio `rustc 1.8x.0`.

## Passo 6 — Scarica e compila RustBrowser

```bash
git clone https://github.com/GiovanniDAgnese-paper/rust-browser.git
cd rust-browser
cargo build --release
```

La prima compilazione richiede 3-8 minuti.

## Passo 7 — Avvia il browser

```bash
./target/release/rust-browser
```

La finestra compare sul desktop di Windows. Funziona come su Linux: schede,
segnalibri, cronologia, download, ricerca nella pagina.

Per riavviarlo in futuro:

```powershell
wsl -d Ubuntu -- ~/rust-browser/target/release/rust-browser
```

Puoi creare un collegamento sul desktop con questo comando come destinazione.

## Passo 8 — Importa i dati da Chrome su Windows

Chrome salva i dati in Windows, in questa cartella:

```
C:\Users\<tuo-nome>\AppData\Local\Google\Chrome\User Data\Default
```

Da Ubuntu in WSL il percorso è:

```bash
"/mnt/c/Users/<tuo-nome>/AppData/Local/Google/Chrome/User Data/Default"
```

RustBrowser cerca i profili in `~/.config`. Copia la cartella nel posto giusto:

```bash
mkdir -p ~/.config/google-chrome
cp -r "/mnt/c/Users/<tuo-nome>/AppData/Local/Google/Chrome/User Data/Default" \
      ~/.config/google-chrome/Default
```

Chiudi Chrome prima della copia, così i file non sono in uso.

Poi avvia RustBrowser e scegli **☰ → Importa dati da Chrome…**. Seleziona il
profilo trovato e premi **Importa ora**.

### Cosa funziona e cosa no con i dati di Windows

| Dato | Importazione |
| --- | --- |
| Segnalibri (`Bookmarks`) | Sì, con le cartelle |
| Cronologia (`History`) | Sì, con visite e date |
| Cookie (`Cookies`) | **No**: su Windows Chrome li cifra con DPAPI (`v10`/`v20`), una chiave legata all'account Windows. La decifratura usata su Linux non può leggerli. |
| Password | No |

Conseguenza pratica: **resti connesso ai siti solo se i cookie sono leggibili**.
Con un profilo Windows non lo sono, quindi dovrai fare di nuovo l'accesso ai
siti. Segnalibri e cronologia arrivano comunque tutti.

Per avere anche i cookie, copia il profilo da un'installazione Linux di Chrome,
oppure esporta i cookie con un'estensione di Chrome e reimportali come file.

## Problemi comuni

**La finestra non compare.**
Aggiorna WSL e WSLg: `wsl --update` da PowerShell, poi `wsl --shutdown` e riapri
Ubuntu.

**Schermo nero o disegno lento.**
Avvia con il rendering software:

```bash
WEBKIT_DISABLE_COMPOSITING_MODE=1 ./target/release/rust-browser
```

**`error: failed to run custom build command for webkit2gtk-sys`.**
Manca la libreria di sviluppo. Ripeti il Passo 4 e controlla:

```bash
pkg-config --modversion webkit2gtk-4.1
```

Deve stampare un numero di versione, non un errore.

**`cargo: command not found` dopo il riavvio.**
Esegui `source "$HOME/.cargo/env"` oppure aggiungi la riga a `~/.bashrc`.

**Audio assente.**
WSLg inoltra l'audio dal browser. Se un sito non suona, controlla il mixer di
Windows e che il volume di WSLg non sia a zero.

## Aggiornare o rimuovere

Aggiornare:

```bash
cd ~/rust-browser
git pull
cargo build --release
```

Rimuovere tutto:

```powershell
wsl --unregister Ubuntu
```

Attenzione: questo cancella i dati Linux, compresi segnalibri e cronologia di
RustBrowser.

## Nota sul port nativo Windows

Per un vero `.exe` senza WSL serve sostituire GTK3/WebKitGTK con WebView2, per
esempio con il crate `wry`, e riscrivere l'interfaccia. È un lavoro separato,
non ancora iniziato in questo repository.
