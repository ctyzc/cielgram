# Tasks to pick up / Задачи, которые можно взять

Pick one, write in the issue "I take it", and open a pull request when it works. Each task says **what**, **where in the code**, and **done when**. Size: S = an evening, M = a few evenings, L = a week or more.

Выберите задачу, напишите в задаче «беру» и откройте pull request, когда заработает. В каждой: **что делать**, **где в коде**, **готово, когда**. Размер: S — вечер, M — несколько вечеров, L — неделя и больше.

Read [ARCHITECTURE.md](ARCHITECTURE.md) first: it explains the `Cmd` / `Event` recipe that almost every task follows.

| # | Task | Size | Needs an account to test |
|---|---|---|---|
| 1–8 | Forwarding, mentions, link previews, pasting images, voice and video players, albums, emoji ✅ | | |
| 9 | GIF and animated stickers ✅ | | |
| 10–13 | Mute and archive, drafts, jump to a message, QR login ✅ | | |
| 14 | Several accounts in one window ✅ (not yet tried on a real account) | | |
| 15 | Create and manage groups and channels ✅ | | |
| 16 | SOCKS5 and MTProxy ✅ (not yet tried with a real MTProxy) | | |
| 17–21 | Settings, download progress, kept messages, ghost mode, installer and auto-update ✅ | | |
| 22 | More tests for `tg` helpers (entities, media info) | S | no |
| 23 | Voice calls ✅; video and group calls | L | yes |
| 24 | Posting your own stories ✅ (not yet tried on a real account) | | |
| 25 | Bot mini apps ✅ (not yet tried with a real bot) | | |

Done tasks are kept as one line each; their history is in git.

---


## 22. Tests for helpers / Тесты помощников
**Where:** `spans()`, `media_info()`, `service_text()` in `src/tg/mod.rs`; move the pure parts into functions that take plain data.
**Done when:** `cargo test` covers emoji and Cyrillic offsets.

## 23. Video calls / Видеозвонки
**What:** add video to one-to-one calls, then group calls. Start with a short design note in the issue.
**Done when:** a video call with an official client shows both pictures.
