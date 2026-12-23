# Roadmap / Дорожная карта

Status of each stage. The concrete tasks live in [TASKS.md](TASKS.md). / Конкретные задачи лежат в [TASKS.md](TASKS.md).

| Stage | What | Status |
|---|---|---|
| 1. MVP | Login, chat list, history, sending text, new messages, theme, animations | ✅ done |
| 2. Daily chatting | Formatting and links, reply, edit, delete, reactions, avatars, search, folders, pinned, read marks, typing, cache, notifications, tray, selection, suggestions | ✅ done |
| 3. Media | Photos and viewer, files, voice, audio, video, GIF, stickers, custom emoji, shared media | ✅ done |
| 4. Groups, profiles, settings | Profiles, group and channel management, own profile, devices, privacy, blocked list | 🔶 several accounts and MTProxy are missing |
| 5. Extra features | Ghost mode, kept messages, filters, streamer mode, translation, chat export, scheduled sending | ✅ done |
| 6. Heavy things | Stories, polls, bots, installer and auto-update; calls, mini apps, payments, Premium | 🔶 calls, posting stories, mini apps and payments are missing |

## Principles / Принципы

- **One stage, one working exe.** Never leave `main` unbuildable.
- **Behaviour, not line-by-line port.** We rewrite what the app *does*, using libraries for protocol, storage and drawing.
- **Network code does not know about the window.** `src/tg` talks to the UI only through commands and events.
- **Anything that needs a real account is checked by a human.** Say what you could and could not test in your pull request.

## Decision point / Точка решения

GPUI is young. If Russian input, emoji or scrolling turn out to be bad in real use, we may swap the UI library. That is why `src/tg` stays independent of it.
