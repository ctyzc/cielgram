# Contributing / Как помочь

Thanks for helping! This page tells you how to start. Спасибо, что хотите помочь! Здесь — как начать.

## 1. Pick a task / Выберите задачу

Open [docs/TASKS.md](docs/TASKS.md), choose a task (small ones are marked **S**), and write "I take it" in the matching GitHub issue (or open one from the *Task* template). One person per task keeps us from doing the same work twice.

## 2. Set up / Подготовка

- Windows 10/11, [Rust](https://rustup.rs) and Visual Studio Build Tools with "Desktop development with C++".
- `git clone https://github.com/ctyzc/cielgram.git`, then `cargo test` and `cargo run --release`.
- Without a Telegram account use the demo mode: `$env:CIEL_DEMO = "1"`. Things that need the network need your own `api_id` / `api_hash` from <https://my.telegram.org> (the app asks for them on first start, see the README). **Never commit them, or `config.txt`, or session files.**

If a build is running and locks `cielgram.exe`, build into another folder: `$env:CARGO_TARGET_DIR = "target-dev"`.

## 3. Work / Работа

1. Fork the repository and make a branch: `git checkout -b task-5-voice-player`.
2. Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Most features are: a `Cmd` or `Event` in `src/model.rs`, the network part in `src/tg/mod.rs`, the drawing in `src/ui.rs`, and the same `Cmd` in the demo branch.
3. Keep the change small and focused on one task. Do not reformat unrelated code.
4. Add tests for pure logic (see `model.rs`).

## 4. Before the pull request / Перед PR

- `cargo test` passes and `cargo build --release` has no new warnings.
- You ran the window (demo mode is fine) and looked at the result. A screenshot in the PR is the best proof.
- You state clearly what you could **not** test (usually: anything that needs a real account). The maintainer will check that part.
- No secrets, no personal paths, no big binaries in the diff.

## 5. Pull request / Pull request

Fill in the template: which task, what changed, how you checked it. Small PRs are reviewed faster. By contributing you agree that your code is licensed under the project's license ([GPL-3.0](LICENSE)).

## Code style / Стиль

- Rust 2024, `cargo fmt` is welcome for the lines you touch.
- Comments and user-facing strings are in Russian (the app is Russian-first); identifiers are in English. User-facing strings are written as `tr("Русский", "English")` (or `tf!`) where they are shown.
- The network thread must never block the window: no `.await` in `ui.rs`, use `Cmd` and `Event`.

## Русский кратко

1. Возьмите задачу из [docs/TASKS.md](docs/TASKS.md) и напишите «беру» в её issue.
2. Форкните, сделайте ветку, прочитайте [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
3. Сделайте одну задачу, добавьте тесты на чистую логику, запустите окно (демо-режим подходит).
4. В PR опишите, что сделано и что **не** проверено (всё, что требует аккаунта, проверит владелец).
5. Не коммитьте ключи, `config.txt`, сессии и личные пути.
