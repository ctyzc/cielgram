# Roadmap / Дорожная карта

Status of each stage. The concrete tasks live in [TASKS.md](TASKS.md). / Конкретные задачи лежат в [TASKS.md](TASKS.md).

| Stage | What | Status |
|---|---|---|
| 1. MVP | Login (phone, code, 2FA), chat list, history, sending text, new messages, ciel theme, animations | ✅ done |
| 2. Daily chatting | Formatting and links, reply, edit, delete, reactions, avatars, chat search, folders, pinned, read marks, typing, local cache, notifications, tray | ✅ done |
| 3. Media | Photos, files, voice, audio, video, stickers, search in chat, older history, sending files | ✅ done; in-app players, albums and emoji panel added; GIF and animated stickers are missing |
| 4. Groups, profiles, settings | Profile panel, member list, settings, tray menu | 🔶 partly: QR login, multi-account, creating groups/channels, forum topics, proxy are missing |
| 5. Extra features | Ghost mode, keep deleted/edited messages, message filters, streamer mode, translator | 🔶 partly: ghost mode and kept messages done; filters, streamer mode, translator are missing |
| 6. Heavy things | Calls, stories, bots and mini apps, payments, Premium, installer and auto-update | ⬜ not started |

## Principles / Принципы

- **One stage, one working exe.** Never leave `main` unbuildable.
- **Behaviour, not line-by-line port.** We rewrite what the app *does*, using libraries for protocol, storage and drawing.
- **Network code does not know about the window.** `src/tg` talks to the UI only through commands and events.
- **Anything that needs a real account is checked by a human.** Say what you could and could not test in your pull request.

## Decision point / Точка решения

GPUI is young. If Russian input, emoji or scrolling turn out to be bad in real use, we may swap the UI library. That is why `src/tg` stays independent of it.
