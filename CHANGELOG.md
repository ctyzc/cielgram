# Список изменений / Changelog

## 0.2.1

- Программа ставится в `%LOCALAPPDATA%\Programs\cielgram`. Уже установленная 0.2.0 переезжает туда из `cielgram-rs` при обновлении; вход, настройки и сообщения остаются.
- Вкладка «Оформление» объединена с «Кастомизацией».
- **Кружки** (видеосообщения) показываются круглыми и играют прямо в переписке; часть из них больше не выглядит как аудиофайл video.mp4.
- cielgram теперь учитывает общее отключение уведомлений в Telegram для личных чатов, групп и каналов.
- The program is installed to `%LOCALAPPDATA%\Programs\cielgram`. An installed 0.2.0 moves there from `cielgram-rs` when updated; your login, settings and messages stay.
- The Appearance section is merged into Customisation.
- Video messages are round and play in the chat; some no longer show as an audio file called video.mp4.
- cielgram now follows the Telegram setting that turns notifications off for all private chats, groups or channels.

## 0.2.0

### Новое
- **Установщик и обновления.** Ставится без прав администратора; установленная копия сама предлагает новые версии. Портативный zip остаётся.
- **Все чаты**, а не только первые сто; закрепление, выключение звука на час или день, отметки упоминаний, счётчики на папках, красный кружок в трее и число на кнопке в панели задач.
- **Поиск** по сообщениям во всех чатах и по людям, группам и каналам всего Telegram.
- Чат открывается на **первом непрочитанном**; черновики общие с другими устройствами.
- **Комментарии** под постами каналов, просмотры и подписи постов, фото и имена авторов в группах, даты в истории.
- **Реакции:** все, что разрешает чат, включая кастомные.
- **Ссылки** на приглашения, наборы стикеров и публичные `t.me` открываются в программе, вступление всегда с вопросом.
- «Избранное», клавиши как в Telegram Desktop, клик по уведомлению открывает чат.
- **Связь:** видно состояние подключения; написанное без сети ждёт и уходит один раз, перед закрытием с неотправленным программа спросит.
- **Ответ с цитатой** на часть сообщения.
- **Голосовые** на скорости 1,5× и 2×, следующее включается само.
- Отправка файлов показывает **прогресс**, её можно отменить.
- **Вход:** ошибки написаны понятными словами, опечатка в пароле не сбрасывает шаг, номер можно сменить.
- **Несколько аккаунтов** с переключением в настройках; неоткрытые тоже сообщают о новых сообщениях и звонках.
- **Видео играет, пока скачивается**, кнопка «другой плеер» убрана.
- **Свои уведомления** в углу экрана, как в Telegram, вместо уведомлений Windows.
- **Посты каналов** и шапки ответов выглядят как в Telegram, с миниатюрами; миниатюра есть и в закреплённом сообщении.
- Чат **«Ответы»** работает: видно группу и есть «Показать в чате».
- **Настройка вида:** тон окна, фон чата, плотность списка, хвостик сообщений.
- **Закреплённые чаты** отмечены в общем списке, архиве и папках.
- Более плавные анимации.
- **Голосовые звонки** один на один.
- **Архив чатов:** строка «Архив чатов» в списке, убрать туда и вернуть можно из меню.
- **Удалённые и изменённые сообщения** (если включить их сохранение): список удалённых в чате и история изменений.
- Новый вид голосовых сообщений и звонков.
- Меню сообщения открывается сбоку от него, а не поверх.
- В списке чатов у звонков, вступлений и вложений без текста есть строка о том, что это было.
- В списке аккаунтов видны их настоящие аватарки.
- **Стикеры** крупнее и без пузыря, как в Telegram, время рядом в плашке.
- **Новый значок** программы, установщика и ярлыков.
- **Истории:** просмотр, ответы, реакции, публикация своих.
- **Боты и мини-приложения**, опросы и викторины.
- Запись голосовых, просмотр фото, анимированные стикеры, кастомные эмодзи, GIF, альбомы.
- Создание и настройка групп и каналов, темы, админы и права.
- Вход по QR, редактирование профиля, активные устройства, приватность и чёрный список.
- Экспорт чата в HTML и JSON, отправка без звука и по расписанию, перевод, фильтры сообщений.
- Прокси SOCKS5 и MTProxy.
- Новый вид в духе macOS, плавная анимация, быстрый запуск на больших аккаунтах.

### Исправлено
- Пересланные сообщения, стикеры и опросы больше не предлагают «Изменить».
- Аватарки, не загрузившиеся с первого раза, запрашиваются снова и видны во всех уведомлениях.
- Esc при просмотре видео больше не закрывает чат.

### Приватность
- Кэш фото, видео, голосовых и переписок лежит на диске зашифрованным.
- Режим стримера не меняет ничего на вашем экране: он только прячет окна программы от демонстрации экрана, записи и снимков.
- Режим призрака, режим стримера и сохранение удалённых сообщений выключены, пока вы их не включите.

### Чего пока нет
Видеозвонков и групповых звонков, оплаты и функций Premium.

### In English
- **Installer and in-app updates**; the portable zip stays.
- All chats load (not only the first hundred); pinning, timed mute, mention marks, unread counters on folders, a red dot in the tray and the number on the taskbar button.
- Search in messages of all chats and across Telegram; chats open at the first unread message; drafts sync with your other devices.
- Comments under channel posts, post views and signatures, authors in groups, dates in history.
- Every reaction the chat allows, custom emoji included.
- Invitation, sticker set and public `t.me` links open in the app, and joining always asks first.
- Saved Messages, Telegram Desktop shortcuts, notifications that open their chat.
- Connection state is shown; text written offline waits and is sent once, and closing with unsent messages asks first.
- Reply with a quoted part of a message.
- Voice messages at 1.5x and 2x, with the next one starting by itself.
- File uploads show progress and can be cancelled.
- Clearer sign-in errors; a mistyped password keeps you on the step, and the number can be changed.
- Archived chats, with moving a chat there and back.
- Deleted messages and edit history can be viewed, if you turned on keeping them.
- A new look for voice messages and calls, and a new program icon.
- Forwarded messages, stickers and polls no longer offer Edit.
- Profile photos that failed to load are retried and shown in every notification.
- Esc in the video viewer no longer closes the chat.
- Several accounts, switched from settings; the ones not open still report new messages and calls.
- Videos play while they download.
- Telegram-style popup notifications instead of Windows ones.
- Channel posts and reply headers look like in Telegram, with thumbnails.
- The Replies chat works, with View in chat.
- Customisation: window tone, chat background, list density, message tail.
- Pinned chats are marked as pinned; smoother animations.
- The message menu opens beside the message; stickers are larger, without a bubble.
- The chat list has a last-message line for calls, joins, other events and bare attachments.
- The account list shows real profile photos.
- Streamer mode only hides the windows from screen sharing and recordings.
- One-to-one voice calls; stories; bots and mini apps; polls and quizzes.
- Voice recording, photo viewer, animated stickers, custom emoji, GIFs, albums.
- Creating and managing groups and channels, topics, admins and permissions.
- QR sign-in, profile editing, devices, privacy and blocked users.
- Chat export, silent and scheduled messages, translation, filters, SOCKS5 and MTProxy.
- A macOS-like look, smoother motion, faster start on large accounts.
- Cached media and chats are encrypted on disk.
- Not yet: video and group calls, payments and Premium features.

## 0.1.0
Первый выпуск. / First release.
