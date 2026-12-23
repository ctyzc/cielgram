# Architecture / Устройство

```
src/
  main.rs       window setup, tray start, settings load
  model.rs      plain data: Chat, Msg, Folder, ChatInfo; Cmd (UI → network) and Event (network → UI); formatting helpers
  theme.rs      ciel colours, radii, animation durations and easing
  settings.rs   settings.json (notifications, flash, close to tray)
  tray.rs       hidden Win32 window: tray icon, balloon notifications, tray menu
  audio.rs      voice and audio player: decoding (Ogg/Opus and rodio formats), playback state, the bubble card
  emoji.rs      emoji panel
  update.rs     new release check, verified installer download (installer/cielgram.iss builds it)
  update_view.rs  the update card
  kept.rs       deleted and edited messages saved on disk
  video.rs      video thumbnails and in-window playback (Windows Media Foundation)
  tg/download.rs  attachment download with progress and cancel
  ui/album.rs   albums drawn as one grid
  sticker.rs    animated stickers: TGS (Lottie) and WebM (VP9 with alpha) frames, drawn only while on screen
  sticker_check.rs  limits for sticker files from strangers, checked before any parsing library sees them
  sticker_fix.rs  rewrites what the Lottie library does not take: rounded corners, values Telegram leaves out
  sticker_lottie.rs  Lottie frames: velato reads the file, vello_cpu draws it on the CPU
  vp9.rs        the VP9 decoder that ships with Windows (Media Foundation), one frame at a time, for WebM stickers
  tg/qr.rs      sign-in by QR code: token, its refresh, data centre move, cloud password
  tg/forum.rs   groups with topics: the topic list, one topic's messages, read marks
  tg/mod.rs     the network thread: tokio + grammers; handles Cmd, produces Event; caches on disk; demo mode
  tg/emoji.rs   finds and downloads the files behind custom emoji
  tg/stickers.rs  recent stickers and installed sets for the panel, their thumbnails, sending
  ui.rs         the GPUI window: login, chat list, message list, menus, panels
  ui/emoji_text.rs  custom emoji inside message text: a gap in the line with the picture drawn over it
  ui/sticker_tab.rs  the sticker tab of the emoji panel; asks only for the set and the rows on screen
  ui/qr.rs      the QR code screen
  ui/forum.rs   the topic list and the open topic
  ui/gifs.rs   small GIFs playing by themselves in the chat: a few at once, only while seen
  ui/groups.rs  the New group or channel window, members in the profile panel, confirmations
  groups.rs     requests and replies for groups and channels, and who may do what
  translate.rs  message translation by Telegram: languages, refusals, what was translated; tg/ and ui/ have its request and view
  privacy.rs    streamer mode: what is masked on screen, and keeping the window out of capture
  filters.rs    the user's message filters; ui/filters.rs is their window and the placeholder
  tg/groups.rs  creating groups and channels, adding, removing and promoting members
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

## Demo mode / Демо-режим

`CIEL_DEMO=1` starts with fake chats and messages. Extra switches used for screenshots: `CIEL_DEMO_OPEN=1` (open the first chat), `CIEL_DEMO_MENU=1`, `CIEL_DEMO_INFO=1`, `CIEL_DEMO_SETTINGS=1`, `CIEL_DEMO_SEARCH=1`, `CIEL_DEMO_MEDIA=1`, `CIEL_DEMO_DRAFT=1` (type text, switch chat and back), `CIEL_DEMO_AUDIO=1` (play the demo voice message), `CIEL_DEMO_PASTE=1`, `CIEL_DEMO_JUMP=1`, `CIEL_DEMO_FORWARD=1`, `CIEL_DEMO_KEPT=1`, `CIEL_DEMO_CHATMENU=1`, `CIEL_DEMO_EMOJI=1`, `CIEL_DEMO_DOWNLOAD=1`, `CIEL_DEMO_ALBUM=1`, `CIEL_DEMO_FAIL=1`, `CIEL_DEMO_KEYS=1`, `CIEL_DEMO_QR=1` (the sign-in screens with a fake QR code), `CIEL_DEMO_FORUM=1` (the second chat is a group with topics).

## Chat export / Экспорт чата

`src/export/` (engine, journal, HTML and JSON), `src/tg/export.rs` (Telegram and demo sources), `src/ui/export.rs` (dialog). Content with a saving ban is never written. Demo: `CIEL_DEMO_EXPORT=<chat>` opens the dialog once a chat is opened, `CIEL_DEMO_EXPORT_SLOW=ms` slows it down.

Движок и журнал продолжения в `src/export/`, источники в `src/tg/export.rs`, окно в `src/ui/export.rs`. Содержимое с запретом на сохранение не записывается.

## Data on disk / Данные на диске

| What | Where |
|---|---|
| Session, chat cache, avatars, settings | `%APPDATA%\cielgram-rs` |
| Photo previews (auto-cleaned after 2 days) | `%TEMP%\cielgram-rs\media` |
| Voice messages (played in the window) | `%TEMP%\cielgram-rs\media`, cleaned with the previews |
| Videos (played in the window; "Save" copies to Downloads) | `%TEMP%\cielgram-rs\media`, cleaned with the previews |
| Stickers (shown in the window) | `%TEMP%\cielgram-rs\media`, cleaned with the previews |
| Downloaded files | the user's `Downloads` folder |

API keys come from `TG_ID` / `TG_HASH` (environment or `config.txt`), or are baked into official release builds. **They must never appear in the source or in a commit.**
