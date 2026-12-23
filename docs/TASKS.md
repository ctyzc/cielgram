# Tasks to pick up / Задачи, которые можно взять

Pick one, write in the issue "I take it", and open a pull request when it works. Each task says **what**, **where in the code**, and **done when**. Size: S = an evening, M = a few evenings, L = a week or more.

Выберите задачу, напишите в задаче «беру» и откройте pull request, когда заработает. В каждой: **что делать**, **где в коде**, **готово, когда**. Размер: S — вечер, M — несколько вечеров, L — неделя и больше.

Read [ARCHITECTURE.md](ARCHITECTURE.md) first: it explains the `Cmd` / `Event` recipe that almost every task follows.

| # | Task | Size | Needs an account to test |
|---|---|---|---|
| 1 | Forward messages ✅ | M | yes |
| 2 | Mentions and hashtags in text ✅ | S | yes |
| 3 | Link previews ✅ | M | yes |
| 4 | Paste an image from the clipboard ✅ | S | yes |
| 5 | Voice messages player inside the window ✅ | M | yes |
| 6 | Video: thumbnail and in-window preview ✅ | L | yes |
| 7 | Albums (grouped photos) ✅ | M | yes |
| 8 | Emoji panel and custom emoji ✅ | L | yes |
| 9 | GIF and animated stickers (stickers done, GIF not yet) | L | yes |
| 10 | Mute, archive, mark unread ✅ | M | yes |
| 11 | Drafts per chat ✅ | S | no |
| 12 | Scroll to a pinned or replied message ✅ | S | partly |
| 13 | QR login ✅ | M | yes |
| 14 | Several accounts | L | yes |
| 15 | Create groups and channels | M | yes |
| 16 | Proxy settings (SOCKS5 ✅, MTProxy not yet) | M | yes |
| 17 | Settings: language, font size, theme accent ✅ | M | no |
| 18 | Download progress and cancel ✅ | M | yes |
| 19 | AyuGram-style features: keep deleted and edited messages ✅ | M | yes |
| 20 | Ghost mode (no read marks, no typing) ✅ | S | yes |
| 21 | Windows installer and auto-update ✅ | L | no |
| 22 | Tests for `tg` helpers (entities, media info) | S | no |

---

## 1. Forward messages / Пересылка
**What:** an item "Forward" in the message menu, a chat picker, and sending the message to another chat. Show "Forwarded from …" in the bubble.
**Where:** `Cmd::Forward` in `src/model.rs`; `handle_cmd` in `src/tg/mod.rs` (grammers `forward_messages`); menu in `menu_view` in `src/ui.rs`; a small picker modelled on `settings_view`.
**Done when:** a text and a photo message can be forwarded to another chat and appear there.

## 2. Mentions and hashtags / Упоминания и хэштеги
**What:** highlight `@username` and `#tag` in text; a click on `@username` opens that chat if it is in the list.
**Where:** `spans()` in `src/tg/mod.rs` (entities `Mention`, `Hashtag`, `MentionName`), new `SpanKind` variants in `src/model.rs`, `rich_text` in `src/ui.rs`.
**Done when:** mentions are coloured, and a click on a known mention opens the chat. Unit test for the offset conversion.

## 3. Link previews / Предпросмотр ссылок
**What:** a card under the text with the site title, description and a small picture when Telegram attached a web page to the message.
**Where:** `media_info()` currently ignores `Media::WebPage`; add a `MediaKind::Link` (or a separate field) and draw it in `media_block` in `src/ui.rs`.
**Done when:** a message with a link shows a card; a click opens the link in the browser.

## 4. Paste an image / Вставка картинки из буфера
**What:** Ctrl+V with an image in the clipboard sends it as a photo (after a confirmation strip with Send / Cancel).
**Where:** `send_files` and the compose input in `src/ui.rs`; save the clipboard image to a temp file and reuse `Cmd::SendFile`.
**Done when:** a screenshot pasted into the field can be sent.

## 5. Voice player / Плеер голосовых
**What:** play voice messages and audio inside the window with a play/pause button and a progress bar instead of opening an external player.
**Where:** a new module `src/audio.rs` (suggested crate: `rodio`), UI in `media_block`. Reuse `Cmd::Download` for the file.
**Done when:** a voice message plays and can be paused; only one plays at a time.

## 6. Video thumbnail and preview / Видео
**What:** show the video thumbnail (Telegram sends one with the document) with a play mark and the duration, play it in a window.
**Where:** `Previews::want` in `src/tg/mod.rs` already downloads photo previews; extend it with `Document::thumbs()`.
**Done when:** videos show a picture in the bubble, a click plays the file.

## 7. Albums / Альбомы
**What:** messages with the same `grouped_id` are drawn as one grid of photos.
**Where:** `to_msg` in `src/tg/mod.rs` (add `grouped_id` to `Msg`), grouping in the row builder in `src/ui.rs`.
**Done when:** a 4-photo album shows as one bubble with a 2×2 grid.

## 8. Emoji panel and custom emoji / Панель эмодзи
**What:** a button next to the input with an emoji grid; render custom emoji in text.
**Where:** a new panel in `src/ui.rs`; entities `CustomEmoji` in `spans()`.
**Done when:** you can insert emoji from the panel; custom emoji are shown at least as a placeholder glyph.

## 9. GIF and animated stickers / GIF и анимированные стикеры
**What:** play GIFs (MP4 without sound) and TGS/WebM stickers instead of showing only an emoji.
**Where:** `MediaKind::Sticker` branch in `media_block`; needs a decoder (e.g. `lottie` renderer for TGS, a video decoder for WebM).
**Done when:** an animated sticker moves in the chat.

## 10. Mute, archive, mark unread / Звук, архив, «непрочитанное»
**What:** a chat context menu (right click on the chat row) with these actions; an archive folder.
**Where:** raw API calls in `handle_cmd` (`account.UpdateNotifySettings`, `folders.EditPeerFolders`, `messages.MarkDialogUnread`); menu in `src/ui.rs`.
**Done when:** a muted chat has no notification and shows a mute mark.

## 11. Drafts / Черновики ✅ done (issue 1)
**What:** the text typed in the input stays when you switch chats and returns when you come back.
**Where:** `Drafts` in `src/model.rs` (a field of `Cielgram`), saved and restored in `open_chat` in `src/ui.rs`.
**Done when:** switching chats back and forth keeps the text. No account needed.

## 12. Jump to pinned or replied message / Переход к закреплённому
**What:** a click on the pinned banner or on a quote jumps to that message (use `Cmd::Jump`, already used by search).
**Where:** the pinned banner and quote in `src/ui.rs`.
**Done when:** the click scrolls to and highlights the message, loading it if it is not in memory.

## 13. QR login / Вход по QR
**What:** a QR code on the login screen that you scan from the phone app.
**Where:** `login()` in `src/tg/mod.rs` (raw `auth.ExportLoginToken`, handle `UpdateLoginToken`, DC migration); draw the code with a `qrcode` crate as a grid of divs.
**Done when:** scanning the code signs you in.

## 14. Several accounts / Несколько аккаунтов
**What:** switch between accounts; each has its own session directory.
**Where:** `data_dir()` in `src/main.rs`, `spawn` in `src/tg/mod.rs`; account switcher in the sidebar.
**Done when:** two accounts can be signed in and switched without restarting.

## 15. Create groups and channels / Создание групп и каналов
**Where:** raw `messages.CreateChat`, `channels.CreateChannel`; a "New" dialog.
**Done when:** a new group with chosen members is created.

## 16. Proxy / Прокси
**Where:** grammers connection settings in `src/tg/mod.rs`; a section in `settings_view`; store in `settings.json`.
**Done when:** the app works through a SOCKS5 proxy.

## 17. Settings: language, font size, accent / Настройки внешнего вида
**Where:** `src/settings.rs`, `src/theme.rs`, `settings_view`. Make colours read from a runtime theme instead of constants.
**Done when:** font size changes live; strings are picked from a small translation table.

## 18. Download progress / Прогресс загрузки
**Where:** `Cmd::Download` in `src/tg/mod.rs` uses `download_media`; switch to `iter_download` and emit progress events.
**Done when:** a big file shows a percentage and can be cancelled.

## 19. Keep deleted and edited messages / Сохранять удалённые и изменённые
**What:** when a message is deleted by the other side, keep it in the list with a mark; keep the edit history.
**Where:** `Event::Deleted` handling in `src/ui.rs`, persistence next to the chat cache in `src/tg/mod.rs`.
**Done when:** a deleted message stays visible with "deleted" mark after restart.

## 20. Ghost mode / Режим призрака
**What:** a setting that stops sending read marks and typing status.
**Where:** `Cmd::MarkRead` and the `history()` call to `mark_as_read` in `src/tg/mod.rs`; a toggle in `settings_view`.
**Done when:** opening a chat in ghost mode does not mark it as read for the other side.

## 21. Installer and auto-update / Установщик и обновления
**Where:** a release workflow already builds a zip ([RELEASING.md](RELEASING.md)); add an installer (e.g. Inno Setup) and an update check against GitHub Releases.
**Done when:** a new release is offered and installed from inside the app.

## 22. Tests for helpers / Тесты помощников
**Where:** `spans()` (UTF-16 to byte offsets), `media_info()`, `service_text()` in `src/tg/mod.rs`; put pure parts into functions that take plain data.
**Done when:** `cargo test` covers emoji and Cyrillic offsets.
