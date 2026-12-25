//! Запросы своего профиля.

use anyhow::Context as _;
use grammers_client::{Client, media::Photo, tl};

use super::Tx;
use crate::{
    lang::tr,
    me::{Profile, Reply, Request, explain},
    model::Event,
};

pub(super) async fn run(client: Client, tx: Tx, request: Request) {
    let result = handle(&client, request).await;
    // После отказа тоже перечитываем: на странице снова то, что на самом деле стоит.
    if let Err(e) = &result {
        let _ = tx.send(Event::Me(Reply::Failed(explain(&e.to_string())))).await;
    }
    if let Some(dir) = super::data() {
        let _ = keep_photo(&client, &dir).await;
    }
    match load(&client).await {
        Ok((mut profile, photo)) => {
            // Сначала слова, фото — как скачается.
            let _ = tx.send(Event::Me(Reply::Profile(profile.clone()))).await;
            if let Some(photo) = photo {
                profile.photo = download(&client, photo).await;
                let _ = tx.send(Event::Me(Reply::Profile(profile))).await;
            }
        }
        Err(e) => {
            let _ = tx.send(Event::Me(Reply::Failed(explain(&e.to_string())))).await;
        }
    }
}

/// Своё фото в папке аккаунта: оно нужно списку аккаунтов, в том числе когда открыт другой.
/// Имя файла — номер фото, так что скачивается оно только после замены.
pub(super) async fn keep_photo(client: &Client, account: &std::path::Path) -> anyhow::Result<()> {
    let me = client.get_me().await?;
    let id = match &me.raw {
        tl::enums::User::User(u) => match &u.photo {
            Some(tl::enums::UserProfilePhoto::Photo(p)) => Some(p.photo_id),
            _ => None,
        },
        _ => None,
    };
    let dir = account.join(crate::accounts::PHOTO);
    let Some(id) = id else {
        let _ = std::fs::remove_dir_all(dir);
        return Ok(());
    };
    let path = dir.join(format!("{id}.jpg"));
    if path.is_file() {
        return Ok(());
    }
    let Some(photo) = grammers_client::peer::Peer::User(me).photo(false).await? else { return Ok(()) };
    std::fs::create_dir_all(&dir)?;
    let part = path.with_extension("part");
    super::save_sealed(client, &photo, &part).await?;
    for old in std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.path() != part) {
        let _ = std::fs::remove_file(old.path());
    }
    std::fs::rename(&part, &path)?;
    Ok(())
}

async fn full(client: &Client) -> anyhow::Result<(tl::types::User, tl::types::UserFull)> {
    let answer = client.invoke(&tl::functions::users::GetFullUser { id: tl::enums::InputUser::UserSelf }).await?;
    let tl::enums::users::UserFull::Full(answer) = answer;
    let tl::enums::UserFull::Full(full) = answer.full_user;
    let user = answer
        .users
        .into_iter()
        .find_map(|u| match u {
            tl::enums::User::User(u) if u.id == full.id => Some(u),
            _ => None,
        })
        .context(tr("профиль не получен", "the profile was not received"))?;
    Ok((user, full))
}

async fn load(client: &Client) -> anyhow::Result<(Profile, Option<tl::enums::Photo>)> {
    let (user, full) = full(client).await?;
    let photo = full.profile_photo.filter(|p| matches!(p, tl::enums::Photo::Photo(_)));
    let profile = Profile {
        id: user.id,
        first: user.first_name.unwrap_or_default(),
        last: user.last_name.unwrap_or_default(),
        username: user.username.unwrap_or_default(),
        about: full.about.unwrap_or_default(),
        premium: user.premium,
        photo: None,
        has_photo: photo.is_some(),
    };
    Ok((profile, photo))
}

/// Во временную папку превью, которая чистится сама.
async fn download(client: &Client, photo: tl::enums::Photo) -> Option<std::path::PathBuf> {
    let tl::enums::Photo::Photo(raw) = &photo else { return None };
    let path = std::env::temp_dir().join("cielgram-rs").join("media").join(format!("me-{}.jpg", raw.id));
    if !path.exists() {
        let part = path.with_extension("part");
        super::save_sealed(client, &Photo::from_raw(photo.clone()), &part).await.ok()?;
        std::fs::rename(&part, &path).ok()?;
    }
    Some(path)
}

async fn handle(client: &Client, request: Request) -> anyhow::Result<()> {
    match request {
        Request::Load => {}
        Request::Save { first, last, about } => {
            client
                .invoke(&tl::functions::account::UpdateProfile { first_name: Some(first), last_name: Some(last), about: Some(about) })
                .await?;
        }
        Request::Username(username) => {
            client.invoke(&tl::functions::account::UpdateUsername { username }).await?;
        }
        Request::SetPhoto(path) => {
            super::groups::check_photo(&path)?;
            let file = client.upload_file(&path).await?.raw;
            client
                .invoke(&tl::functions::photos::UploadProfilePhoto {
                    fallback: false,
                    bot: None,
                    file: Some(file),
                    video: None,
                    video_start_ts: None,
                    video_emoji_markup: None,
                })
                .await?;
        }
        Request::RemovePhoto => {
            let (_, full) = full(client).await?;
            let Some(tl::enums::Photo::Photo(p)) = full.profile_photo else { return Ok(()) };
            let id = tl::types::InputPhoto { id: p.id, access_hash: p.access_hash, file_reference: p.file_reference }.into();
            client.invoke(&tl::functions::photos::DeletePhotos { id: vec![id] }).await?;
        }
    }
    Ok(())
}

/// Демо: `CIEL_DEMO_REFUSE=1` — изменения получают отказ.
pub(super) struct Demo(Profile);

impl Default for Demo {
    fn default() -> Self {
        Self(Profile { id: 1, first: "Саша".into(), last: "Демо".into(), username: "sasha_demo".into(), about: "Пишу из демо".into(), ..Default::default() })
    }
}

impl Demo {
    pub(super) fn handle(&mut self, request: Request) -> Vec<Reply> {
        let mut out = Vec::new();
        if !matches!(request, Request::Load) && std::env::var_os("CIEL_DEMO_REFUSE").is_some() {
            out.push(Reply::Failed(explain("USERNAME_OCCUPIED")));
        } else {
            match request {
                Request::Load => {}
                Request::Save { first, last, about } => (self.0.first, self.0.last, self.0.about) = (first, last, about),
                Request::Username(name) => self.0.username = name,
                Request::SetPhoto(path) => (self.0.photo, self.0.has_photo) = (Some(path), true),
                Request::RemovePhoto => (self.0.photo, self.0.has_photo) = (None, false),
            }
        }
        out.push(Reply::Profile(self.0.clone()));
        out
    }
}
