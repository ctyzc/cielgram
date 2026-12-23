# Tasks to pick up / Задачи, которые можно взять

Pick one, write in the issue "I take it", and open a pull request when it works. Each task says **what**, **where in the code**, and **done when**. Size: S = an evening, M = a few evenings, L = a week or more.

Выберите задачу, напишите в задаче «беру» и откройте pull request, когда заработает. В каждой: **что делать**, **где в коде**, **готово, когда**. Размер: S — вечер, M — несколько вечеров, L — неделя и больше.

Read [ARCHITECTURE.md](ARCHITECTURE.md) first: it explains the `Cmd` / `Event` recipe that almost every task follows.

| # | Task | Size | Needs an account to test |
|---|---|---|---|
| 1–8 | Forwarding, mentions, link previews, pasting images, voice and video players, albums, emoji ✅ | | |
| 9 | GIF and animated stickers ✅ | | |
| 10–13 | Mute and archive, drafts, jump to a message, QR login ✅ | | |
| 14 | Several accounts in one window | L | yes |
| 15 | Create and manage groups and channels ✅ | | |
| 16 | MTProxy (SOCKS5 already works) | M | yes |
| 17–21 | Settings, download progress, kept messages, ghost mode, installer and auto-update ✅ | | |
| 22 | More tests for `tg` helpers (entities, media info) | S | no |
| 23 | Voice and video calls | L | yes |
| 24 | Posting your own stories | M | yes |
| 25 | Bot mini apps | L | yes |

Done tasks are kept as one line each; their history is in git.

---

## 14. Several accounts / Несколько аккаунтов
**What:** switch between accounts without restarting; each has its own session directory, caches and drafts.
**Where:** `data_dir()` in `src/main.rs`, `spawn` in `src/tg/mod.rs`, an account switcher in the settings sidebar. Every global cache in `src/tg` must be emptied on a switch: access keys differ between accounts and message numbers repeat.
**Done when:** two accounts can be signed in and switched, and nothing of one shows up in the other. Coordinate in the issue first: there is work in progress.

## 16. MTProxy
**Where:** the connection settings in `src/tg/mod.rs`, the Proxy section of the settings.
**Done when:** the app works through an MTProxy link.

## 22. Tests for helpers / Тесты помощников
**Where:** `spans()`, `media_info()`, `service_text()` in `src/tg/mod.rs`; move the pure parts into functions that take plain data.
**Done when:** `cargo test` covers emoji and Cyrillic offsets.

## 23. Calls / Звонки
**What:** one-to-one voice calls first. Telegram calls need its own key exchange and media transport, so start with a short design note in the issue.
**Done when:** a call with an official client connects and both sides hear each other.

## 24. Posting stories / Публикация историй
**Where:** `src/stories.rs`, `src/tg/stories.rs`, `src/ui/stories.rs`. Ask before publishing and make the audience visible.
**Done when:** a photo story can be posted and deleted, with the chosen audience.

## 25. Bot mini apps / Мини-приложения ботов
**What:** mini apps are web pages; this needs a web view, which the app does not have. Propose the approach in the issue first.
**Done when:** a bot's mini app opens and can send data back.
