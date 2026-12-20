# Releasing / Выпуск релизов

Releases are built by GitHub Actions ([`release.yml`](../.github/workflows/release.yml)) when a version tag is pushed. Users download the zip from the **Releases** page and run `cielgram.exe`.

Релизы собирает GitHub Actions по метке версии. Пользователь скачивает zip на странице **Releases**, запускает `cielgram.exe`.

## One-time setup / Один раз

1. Register an app at <https://my.telegram.org> (title `cielgram`) and copy its `api_id` and `api_hash`.
2. In the GitHub repository: **Settings → Secrets and variables → Actions → New repository secret**, create two secrets: `CIEL_API_ID` and `CIEL_API_HASH`.
3. The release build bakes them into the `exe`, so users do not have to create their own keys.

> Keys baked into a public binary can be extracted by anyone. That is how most open-source clients work, but Telegram may limit an `api_id` that is abused. Keep it for official builds only and never put it in the repository.

## Make a release / Выпуск

```powershell
# bump the version in Cargo.toml, commit, then
git tag v0.1.0
git push origin v0.1.0
```

The workflow builds on `windows-latest`, creates `cielgram-v0.1.0-windows-x64.zip` and attaches it to a new release with generated notes. Check that the zip starts, then edit the notes if you like.

## Local build with keys / Локальная сборка с ключами

```powershell
$env:CIEL_API_ID = "1234567"; $env:CIEL_API_HASH = "..."; cargo build --release
```
