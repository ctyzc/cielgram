<p align="center">
  <img src="assets/logo.svg" alt="cielgram" width="88" height="88" />
</p>

<h1 align="center">cielgram</h1>

<p align="center">
  <strong>A fast, dark, native Telegram client written in Rust (GPUI + grammers).</strong><br />
  Быстрый тёмный нативный клиент Telegram на Rust.
</p>

<p align="center">
  <a href="https://github.com/ctyzc/cielgram/releases/latest"><img src="https://img.shields.io/github/v/release/ctyzc/cielgram?style=flat-square&color=8e8f92&label=release" alt="Latest release" /></a>
  <a href="https://github.com/ctyzc/cielgram/releases"><img src="https://img.shields.io/github/downloads/ctyzc/cielgram/total?style=flat-square&color=6e6f72&label=downloads" alt="Total downloads" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-3da639?style=flat-square" alt="GPL-3.0" /></a>
  <img src="https://img.shields.io/badge/platform-Windows-0078d4?style=flat-square" alt="Windows" />
</p>

<p align="center">
  <a href="https://github.com/ctyzc/cielgram/releases/latest"><b>⬇ Download</b></a> ·
  <a href="docs/ROADMAP.md">Roadmap</a> ·
  <a href="docs/TASKS.md">Tasks to pick up</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a>
</p>

---

> Unofficial client. Not affiliated with Telegram. / Неофициальный клиент, не связан с Telegram.

## Highlights

- **Native and light**: one `exe`, no browser engine. The window is drawn with GPUI (the UI engine of the Zed editor) on Direct3D 11; the protocol is [grammers](https://codeberg.org/Lonami/grammers).
- **The ciel theme**: strict monochrome, floating panels, soft rounded bubbles and smooth easing animations.
- **Everyday chatting**: login by phone, code and cloud password; chat list with folders and search; history that loads as you scroll up; send, reply, edit, delete; reactions; pinned messages; "typing…"; read marks (✓ / ✓✓).
- **Text and media**: bold, italic, underline, strikethrough, code, clickable links, @mentions and #hashtags; link preview cards; photos, albums, stickers and files; voice, audio and video play inside the window; download progress with cancel; send files with 📎, drag and drop or Ctrl+V; emoji panel; right click the send button to send without sound or schedule a message (a reminder in Saved Messages).
- **Chats**: forward messages, mute, archive, mark unread, per-chat drafts.
- **Extras**: ghost mode (no read marks) and keeping messages that others deleted or edited, both off by default.
- **Search inside a chat** with a jump to the found message.
- **Profiles**: name, username, phone, bio and the member list of groups and channels.
- **Desktop manners**: tray icon with notifications, taskbar flash, optional close-to-tray, local cache so the chat list appears instantly on launch.
- **No telemetry.** Your session and cache stay in `%APPDATA%\cielgram-rs`.

## Install

1. From **[Releases](https://github.com/ctyzc/cielgram/releases/latest)**, download `cielgram-setup-vX.Y.Z.exe` and run it (no administrator rights needed), or take the zip and unpack it anywhere.
2. Start cielgram and sign in with your phone number.

The installed copy offers new versions from inside the app. The installer is not code-signed, so Windows SmartScreen may warn about it.

If your copy has no built-in keys (for example, a build from source), the first screen asks for your own `api_id` and `api_hash`: get them at <https://my.telegram.org> (API development tools) and paste them in. They are saved on your computer only, in `%APPDATA%\cielgram-rs\config.txt`:

```
TG_ID=<your api_id>
TG_HASH=<your api_hash>
```

Environment variables with the same names work too and take priority. Never share these values or commit them.

## Build from source

You need Windows 10/11 and [Rust](https://rustup.rs) (the repo pins the MSVC toolchain, you also need the "Desktop development with C++" part of Visual Studio Build Tools).

```powershell
git clone https://github.com/ctyzc/cielgram.git
cd cielgram
cargo run --release
```

Try the window without an account (fake chats):

```powershell
$env:CIEL_DEMO = "1"; cargo run --release
```

## Status

Usable for daily reading and writing. Calls, stories, bots and animated GIFs are not there yet. The newest features have had little testing on real accounts. See the [roadmap](docs/ROADMAP.md) and the list of [concrete tasks](docs/TASKS.md).

## Join in

Pick a task from [docs/TASKS.md](docs/TASKS.md): each one says what to do, where in the code, and how to know it is done. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[GPL-3.0](LICENSE). If you distribute a modified version, you must publish its source under the same license.

---

## По-русски

**cielgram** — неофициальный клиент Telegram для Windows на Rust: один `exe` без браузерного движка, тёмная тема ciel, плавные анимации.

**Что уже есть:** вход по номеру, коду и облачному паролю; список чатов с папками и поиском; подгрузка истории при прокрутке; отправка, ответ, правка, удаление; реакции; закреплённые; «печатает»; отметки о прочтении; форматирование текста и ссылки; фото, альбомы, стикеры и файлы; голосовые, аудио и видео играют в окне; прогресс скачивания с отменой; карточки ссылок; @упоминания и #хэштеги; пересылка, черновики, без звука, архив, непрочитанное; режим призрака и сохранение удалённых и изменённых (выключены по умолчанию); панель эмодзи; отправка файлов кнопкой 📎, перетаскиванием и Ctrl+V; поиск по чату; отправка без звука и по расписанию (правый щелчок по кнопке отправки), напоминания в «Избранном»; профили и участники; значок в трее, уведомления, настройки; кэш для мгновенного старта.

**Установка:** скачайте на странице [Releases](https://github.com/ctyzc/cielgram/releases/latest) установщик `cielgram-setup-vX.Y.Z.exe` (права администратора не нужны; установленная копия сама предлагает обновления) или zip, который можно распаковать куда угодно. Если в вашей сборке нет вшитых ключей (например, при сборке из исходников), первый экран попросит ваши `api_id` и `api_hash`: получите их на <https://my.telegram.org> (API development tools) и вставьте. Они сохранятся только на вашем компьютере, в `%APPDATA%\cielgram-rs\config.txt`. Не публикуйте эти значения.

**Сборка:** `cargo run --release` (нужны Rust и Visual Studio Build Tools). Демо без аккаунта: переменная `CIEL_DEMO=1`.

**Хотите помочь?** Откройте [docs/TASKS.md](docs/TASKS.md): там конкретные задачи с описанием, местом в коде и критерием готовности. Правила работы — в [CONTRIBUTING.md](CONTRIBUTING.md).
