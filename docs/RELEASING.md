# Releasing / Выпуск релизов

Releases are built by GitHub Actions ([`release.yml`](../.github/workflows/release.yml)) when a version tag is pushed. Users download `cielgram-setup-vX.Y.Z.exe` (installer) or the zip (portable) from the **Releases** page.

Релизы собирает GitHub Actions по метке версии. Пользователь скачивает со страницы **Releases** установщик или zip.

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

The tag must match the version in `Cargo.toml`. The workflow builds on `windows-latest` and attaches three files to a new release: `cielgram-v0.1.0-windows-x64.zip`, `cielgram-setup-v0.1.0.exe` and `cielgram-setup-v0.1.0.exe.sha256`. Check that the zip and the installer start, then edit the notes if you like.

The workflow downloads the calls library (ntgcalls) itself and checks its SHA-256: when the `ntgcalls` version in `Cargo.toml` changes, update the version and the checksum in `release.yml`. It also writes `THIRD_PARTY_LICENSES.txt` (`tools/third_party.py`), which goes into the zip and the installer. Run that script before building the installer by hand.

## In-app update / Обновление из программы

An installed copy asks GitHub for the latest release once a day (it can be turned off in Settings). If it is newer and has both the installer and its `.sha256`, the app offers it, and after a click downloads it, checks the SHA-256 and runs it. A portable copy only gets a link to the release page. Drafts and pre-releases are not offered.

The checksum catches a broken or swapped download. It does not protect against someone who can publish releases in this repository; the files are not code-signed, so Windows SmartScreen may warn about a manually downloaded installer.

Testing without GitHub (debug builds only): `CIEL_UPDATE_URL=http://127.0.0.1:8000`, serving `/latest` (the API JSON) and `/download/vX.Y.Z/<file>`.

## Local build with keys / Локальная сборка с ключами

```powershell
$env:CIEL_API_ID = "1234567"; $env:CIEL_API_HASH = "..."; cargo build --release
```
