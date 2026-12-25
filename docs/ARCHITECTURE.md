# Architecture / Устройство

A feature usually lives in three places with the same name: `src/x.rs` (plain data and rules, no grammers, no GPUI, unit tests), `src/tg/x.rs` (requests to Telegram and the demo answers) and `src/ui/x.rs` (its windows).

```
src/
  main.rs            window setup, tray start, settings load, data folder
  model.rs           Chat, Msg, Folder, ChatInfo; Cmd (window → network) and Event (network → window)
  lang.rs            interface language: tr("ru", "en") next to where the text is shown
  settings.rs, extras.rs, filters.rs, rates.rs   settings files (written with atomic.rs)
  atomic.rs          write through a temporary file and swap it in
  theme.rs, icons.rs colours, radii, timings, icon sets
  tray.rs, desktop.rs, clipboard_image.rs        Windows: tray, dialogs and browser, clipboard
  history_cache.rs, kept.rs                      recent history; deleted and edited messages
  vault.rs           the media cache is encrypted: write with vault::Writer, read with vault::open, show with photo::file
  calls/             voice calls: ntgcalls connection and audio devices
  migrated.rs        basic group upgraded to a supergroup: one history, two sets of message numbers
  markup.rs          formatting marks in the input field and drafts
  audio.rs, voice.rs, video.rs, photo.rs, outgoing.rs       media
  stream.rs          a video that plays while it downloads: chunks in any order into the sealed cache file (CIEL_DEMO_STREAM=ms per chunk)
  sticker*.rs, vp9.rs        animated stickers, with limits for files from strangers
  export/            chat export: engine, journal, HTML and JSON
  account.rs, me.rs          devices, privacy, blocked list; own profile
  groups.rs, manage.rs       creating and editing groups and channels
  bots.rs, poll.rs, stories.rs, schedule.rs, shared.rs, seen.rs, calc.rs, translate.rs, privacy.rs
  mtproxy.rs         MTProxy behind a local SOCKS5, so the Telegram library does not change
  miniapp/           bot mini apps: the page protocol and a separate window with two WebView2
  update.rs, update_view.rs  new releases
  accounts.rs        several accounts: the list, their folders, what sign-out erases
  ui/accounts.rs     the switcher in the settings sidebar and the window shell that changes the open account
  tg/background.rs   listens to the other accounts (through the same proxy): notifications and unread counts only
  tg/mod.rs          the network thread: tokio + grammers; handles Cmd, produces Event; demo mode
  tg/                one file per feature: account, bots, cleanup, download, emoji, export, forum, groups,
                     manage, me, migrated, polls, qr, schedule, shared, stickers, stories, translate;
                     heavy.rs and *_demo.rs are demo data
  ui.rs              the window: login, chat list, message list, menus, panels
  ui/                one file per screen or window; motion.rs (animation), mac.rs (shared controls),
                     bench.rs and perf.rs (timing runs in demo)
```

## How data flows / Как идут данные

```
GPUI window (ui.rs)  --Cmd-->  network thread (tg/mod.rs)  --Telegram-->  servers
        ^                              |
        +-------------Event-----------+
```

- The window never calls the network directly. It sends a `Cmd` (for example `Cmd::Send { chat, text, reply_to }`).
- The network thread answers with one or more `Event`s (for example `Event::New(msg)`), which the window applies in `on_event`.
- Both sides use plain structs from `model.rs`, so `src/tg` could be tested or reused without any UI.

## Adding a feature (the usual recipe) / Как добавить функцию

1. Add a variant to `Cmd` and/or `Event` in `src/model.rs`.
2. Handle the `Cmd` in `handle_cmd` in `src/tg/mod.rs` and send the `Event` back.
3. Handle the `Event` in `on_event` in `src/ui.rs`, store the state in a field of `Cielgram`, draw it in `main_view` or a helper.
4. Add the same `Cmd` to the **demo** branch in `tg::demo()` so the feature can be looked at without an account (`CIEL_DEMO=1`).
5. Add a unit test in `model.rs` for any pure logic (formatting, rules, parsing).

## Rules for windows and lists / Правила для окон и списков

- **Long lists build only the visible rows** (messages, chats, contacts, forwarding). Rows of a list have one fixed height. After the set of chats changes, call `refresh_list`.
- **A closing window takes no clicks and no keys.** Anything that fades out is sampled with `motion::Leaving` and drawn through `motion::layer`; a test counts that the two match. Dialog priorities stay below `SHIELD_PRIORITY`. Handlers for Enter check that their window is still open.
- **A second click must not act on the next row.** When the first click removes the row (unblock, approve, send now), ignore `motion::repeated(click)`.
- **Ask before what cannot be undone**: deleting, leaving, clearing, blocking, ending sessions, changing a public name. "Also for the other side" starts unchecked.
- **Message numbers are not unique** across chats. In an upgraded group the old messages carry negative numbers; go through `tg/migrated.rs` before sending a number to Telegram.
- **Nothing that others can see happens by itself** in ghost mode (read marks, story views).

По-русски: списки строят только видимые строки; закрывающееся окно не принимает щелчки и клавиши; второй щелчок двойного не действует на соседнюю строку; перед необратимым спрашиваем; номера сообщений старой группы отрицательные.

## Demo mode / Демо-режим

`CIEL_DEMO=1` starts with fake chats and messages and keeps its files in a temporary folder, never in the real data folder. Nothing is sent anywhere. Extra switches (`CIEL_DEMO_<NAME>=1`): `OPEN`, `MENU`, `CHATMENU`, `INFO`, `SETTINGS`, `LOOK`, `SEARCH`, `MEDIA`, `SHARED`, `PHOTO`, `DRAFT`, `AUDIO`, `GIF`, `AUTOGIF`, `PASTE`, `FILES`, `DOWNLOAD`, `FAIL`, `JUMP`, `FORWARD`, `KEPT`, `KEYS`, `QR`, `FORUM`, `EMOJI`, `ALBUM`, `POLLS`, `BOTS`, `STORIES`, `MANAGE`, `CHANNEL`, `BASIC`, `MIGRATED`, `HEAVY`, `REFUSE`, `SELF`, `EDGE`. `CIEL_DEMO=1 CIEL_DEMO_HEAVY=1 CIEL_DEMO_PERF=file` measures frame times on a large account.

## Chat export / Экспорт чата

`src/export/` (engine, journal, HTML and JSON), `src/tg/export.rs` (Telegram and demo sources), `src/ui/export.rs` (dialog). Content with a saving ban is never written. Demo: `CIEL_DEMO_EXPORT=<chat>` opens the dialog once a chat is opened, `CIEL_DEMO_EXPORT_SLOW=ms` slows it down.

Движок и журнал продолжения в `src/export/`, источники в `src/tg/export.rs`, окно в `src/ui/export.rs`. Содержимое с запретом на сохранение не записывается.

## Data on disk / Данные на диске

| What | Where |
|---|---|
| Settings, filters, `config.txt`, the account list (`accounts.json`, encrypted) | `%APPDATA%\cielgram-rs`, shared by all accounts |
| Session, chat cache, avatars, kept messages of the first account | `%APPDATA%\cielgram-rs`, the same place as before there were several accounts |
| The same for every other account | `%APPDATA%\cielgram-rs\accounts\<n>` |
| Photo previews (auto-cleaned after 2 days) | `%TEMP%\cielgram-rs\media` |
| Voice messages (played in the window) | `%TEMP%\cielgram-rs\media`, cleaned with the previews |
| Videos (played in the window; "Save" copies to Downloads) | `%TEMP%\cielgram-rs\media`, cleaned with the previews |
| Stickers (shown in the window) | `%TEMP%\cielgram-rs\media`, cleaned with the previews |
| Downloaded files | the user's `Downloads` folder |

API keys come from `TG_ID` / `TG_HASH` (environment or `config.txt`), or are baked into official release builds. **They must never appear in the source or in a commit.**
