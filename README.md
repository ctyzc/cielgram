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
- **Its own look**: dark, monochrome with an optional accent, floating panels in a macOS manner, soft bubbles and smooth animations.
- **Fast with big accounts**: only the visible chats, contacts and messages are built.
- **Everyday chatting**: login by phone and code, cloud password or QR code; chat list with folders, contacts, pinning and timed mute, mention marks and unread counters; archived chats; search in all chats and across Telegram; chats open at the first unread message; drafts follow your other devices; groups with topics and authors' photos; comments under channel posts; send, reply, edit, delete; every reaction the chat allows, custom emoji included; pinned messages; read marks; Saved Messages; selecting several messages; formatting with keys and menu; suggestions for @members and :emoji; invitation, sticker set and public `t.me` links open in the app, and joining always asks first.
- **Text and media**: rich text and link previews; photos with a viewer, albums, GIFs, animated stickers, custom emoji; voice recording and playback; video in the window; shared media in profiles; sending files by 📎, drag and drop or Ctrl+V.
- **Stories, polls and bots**: view stories with replies and reactions, post your own photo or video story and delete it; create and vote in polls and quizzes; bot buttons, keyboards, commands and mini apps (in a WebView2 window).
- **Groups and channels**: create them; edit name, photo, link, invite links, join requests, permissions, admins, bans and topics; upgrade a basic group.
- **Account**: several accounts in one program; your profile, active devices, privacy settings and the blocked list.
- **Also**: silent and scheduled sending; chat export to HTML and JSON; translation by Telegram; message filters.
- **Voice calls**: one-to-one, with echo cancellation and device choice; through a proxy only after a warning, and then over Telegram relays.
- **Privacy**: ghost mode (no read marks, no story views) and keeping messages that others deleted or edited (with a list of the deleted ones and the edit history), both off by default; streamer mode keeps the windows out of screen sharing and recordings. Photos, videos, voice messages and avatars are cached encrypted and read into memory; a readable file appears only when you save or open it yourself.
- **Desktop manners**: tray icon with a red dot for unread, the unread number on the taskbar button, Telegram-style popup notifications, taskbar flash, optional close-to-tray, local cache so the chat list appears at once; a click on a notification opens its chat; keyboard shortcuts like Telegram Desktop (Ctrl+F, Ctrl+Tab, Ctrl+1…9, Ctrl+0, arrows to edit and reply).
- **No telemetry.** Your session and cache stay in `%APPDATA%\cielgram-rs`. Optional features contact other services only for what they need: update checks ask GitHub, currency hints ask frankfurter.dev for a rate.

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

Usable for daily reading and writing. **Not there yet:** video and group calls, payments and Premium features, several accounts in one window. The newest features have had little testing on real accounts. See the [roadmap](docs/ROADMAP.md) and the list of [concrete tasks](docs/TASKS.md).

## Join in

Pick a task from [docs/TASKS.md](docs/TASKS.md): each one says what to do, where in the code, and how to know it is done. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[GPL-3.0](LICENSE). If you distribute a modified version, you must publish its source under the same license.

Releases include `THIRD_PARTY_LICENSES.txt` with the licences of the libraries inside the program.

---

## По-русски

**cielgram** — неофициальный клиент Telegram для Windows на Rust: один `exe` без браузерного движка, тёмная тема ciel, плавные анимации.

**Что уже есть:** вход по номеру и коду, облачному паролю или QR; список чатов с папками, контактами, закреплением и выключением звука на время, отметками упоминаний и счётчиками непрочитанного; поиск по всем чатам и по всему Telegram; чат открывается на первом непрочитанном; черновики общие с другими устройствами; группы с темами и фото авторов; комментарии под постами каналов; отправка, ответ, правка, удаление, все разрешённые в чате реакции, включая кастомные, закреплённые, отметки о прочтении, «Избранное»; ссылки-приглашения, наборы стикеров и публичные ссылки `t.me` открываются в программе, вступление всегда с вопросом; клавиши как в Telegram Desktop; выделение нескольких сообщений; оформление текста и подсказки по @участникам и :эмодзи; фото с просмотрщиком, альбомы, GIF, анимированные стикеры, кастомные эмодзи; запись и проигрывание голосовых, видео в окне, общие медиа в профиле; просмотр историй; опросы и викторины; кнопки и команды ботов; создание и настройка групп и каналов; свой профиль, устройства, приватность и чёрный список; отправка без звука и по расписанию; экспорт чата; перевод; фильтры сообщений; режим призрака, режим стримера и сохранение удалённых и изменённых; значок в трее и уведомления.

**Чего пока нет:** видеозвонков и групповых звонков, оплаты и функций Premium, нескольких аккаунтов в одном окне. Самые новые функции мало проверялись на настоящих аккаунтах.

**Установка:** скачайте на странице [Releases](https://github.com/ctyzc/cielgram/releases/latest) установщик `cielgram-setup-vX.Y.Z.exe` (права администратора не нужны; установленная копия сама предлагает обновления) или zip, который можно распаковать куда угодно. Если в вашей сборке нет вшитых ключей (например, при сборке из исходников), первый экран попросит ваши `api_id` и `api_hash`: получите их на <https://my.telegram.org> (API development tools) и вставьте. Они сохранятся только на вашем компьютере, в `%APPDATA%\cielgram-rs\config.txt`. Не публикуйте эти значения.

**Сборка:** `cargo run --release` (нужны Rust и Visual Studio Build Tools). Демо без аккаунта: переменная `CIEL_DEMO=1`.

**Хотите помочь?** Откройте [docs/TASKS.md](docs/TASKS.md): там конкретные задачи с описанием, местом в коде и критерием готовности. Правила работы — в [CONTRIBUTING.md](CONTRIBUTING.md).
