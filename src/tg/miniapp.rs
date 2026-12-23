//! Мини-приложения на стороне Telegram: адрес страницы и запросы от неё.

use anyhow::Context as _;
use grammers_client::{Client, tl};
use grammers_session::types::{PeerKind, PeerRef};

use super::Refs;
use crate::{
    lang::tr,
    miniapp::{Launch, Page, Source, theme_params},
};

/// Под этим именем нас видят приложения: кнопки и окна у нас как в настольном клиенте.
const PLATFORM: &str = "tdesktop";

fn theme() -> tl::enums::DataJson {
    tl::types::DataJson { data: theme_params().to_string() }.into()
}

fn known(refs: &Refs, chat: i64) -> Option<PeerRef> {
    refs.lock().ok().and_then(|r| r.get(&chat).copied())
}

fn found(refs: &Refs, chat: i64) -> anyhow::Result<PeerRef> {
    known(refs, chat).context(tr("чат не найден", "chat not found"))
}

/// Бот по имени из ссылки или бот открытой переписки.
async fn bot(client: &Client, refs: &Refs, launch: &Launch) -> anyhow::Result<(PeerRef, String)> {
    let missing = || anyhow::anyhow!(tr("такого бота нет", "there is no such bot"));
    if launch.username.is_empty() {
        let peer = found(refs, launch.chat)?;
        // Кнопки приложений Telegram разрешает только в личке с ботом: группу за бота не выдаём.
        anyhow::ensure!(peer.id.kind() == PeerKind::User, tr("приложение открывается только в чате с ботом", "the app opens only in the bot's chat"));
        let name = super::NAMES.lock().ok().and_then(|n| n.get(&launch.chat).cloned()).unwrap_or_default();
        return Ok((peer, name));
    }
    let peer = client.resolve_username(&launch.username).await?.ok_or_else(missing)?;
    if !matches!(&peer, grammers_client::peer::Peer::User(u) if u.is_bot()) {
        return Err(missing());
    }
    let name = super::name_of(&peer);
    let found = peer.to_ref().await.ok().flatten().ok_or_else(missing)?;
    if let Ok(mut r) = refs.lock() {
        r.entry(found.id.bot_api_dialog_id_unchecked()).or_insert(found);
    }
    Ok((found, name))
}

pub(super) async fn page(client: &Client, refs: &Refs, launch: &Launch) -> anyhow::Result<Page> {
    let (bot, title) = bot(client, refs, launch).await?;
    // Из ссылки приложение открывается «в» той переписке, где по ней нажали.
    let peer = known(refs, launch.chat).unwrap_or(bot);
    let theme_params = Some(theme());
    let platform = PLATFORM.to_string();
    let answer = match &launch.source {
        Source::Inline { url } | Source::Menu { url } => {
            client
                .invoke(&tl::functions::messages::RequestWebView {
                    from_bot_menu: matches!(launch.source, Source::Menu { .. }),
                    silent: false,
                    compact: false,
                    fullscreen: false,
                    peer: peer.into(),
                    bot: bot.into(),
                    url: Some(url.clone()),
                    start_param: None,
                    theme_params,
                    platform,
                    reply_to: None,
                    send_as: None,
                })
                .await?
        }
        Source::Keyboard { url, .. } => {
            client
                .invoke(&tl::functions::messages::RequestSimpleWebView {
                    from_switch_webview: false,
                    from_side_menu: false,
                    compact: false,
                    fullscreen: false,
                    bot: bot.into(),
                    url: Some(url.clone()),
                    start_param: None,
                    theme_params,
                    platform,
                })
                .await?
        }
        Source::Named { short_name, start } => {
            let app = tl::types::InputBotAppShortName { bot_id: bot.into(), short_name: short_name.clone() };
            client
                .invoke(&tl::functions::messages::RequestAppWebView {
                    // Разрешение писать первым боту не выдаём.
                    write_allowed: false,
                    compact: false,
                    fullscreen: false,
                    peer: peer.into(),
                    app: app.into(),
                    start_param: start.clone(),
                    theme_params,
                    platform,
                })
                .await?
        }
        Source::Main { start } => {
            client
                .invoke(&tl::functions::messages::RequestMainWebView {
                    compact: false,
                    fullscreen: false,
                    peer: peer.into(),
                    bot: bot.into(),
                    start_param: start.clone(),
                    theme_params,
                    platform,
                })
                .await?
        }
    };
    let tl::enums::WebViewResult::Url(answer) = answer;
    anyhow::ensure!(answer.url.starts_with("https://"), tr("бот прислал неподходящий адрес", "the bot sent an unsuitable address"));
    Ok(Page { bot: bot.id.bot_api_dialog_id_unchecked(), title, url: answer.url, query_id: answer.query_id })
}

/// `web_app_data_send`: бот получит служебное сообщение от нашего имени.
pub(super) async fn send_data(client: &Client, refs: &Refs, bot: i64, button: String, data: String) -> anyhow::Result<()> {
    let peer = found(refs, bot)?;
    let random_id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as i64);
    client.invoke(&tl::functions::messages::SendWebViewData { bot: peer.into(), random_id, button_text: button, data }).await?;
    Ok(())
}

pub(super) async fn invoke(client: &Client, refs: &Refs, bot: i64, method: String, params: String) -> anyhow::Result<String> {
    let peer = found(refs, bot)?;
    let tl::enums::DataJson::Json(answer) = client
        .invoke(&tl::functions::bots::InvokeWebViewCustomMethod {
            bot: peer.into(),
            custom_method: method,
            params: tl::types::DataJson { data: params }.into(),
        })
        .await?;
    Ok(answer.data)
}

/// Пока окно открыто, Telegram надо напоминать о нём.
pub(super) async fn keep_alive(client: &Client, refs: &Refs, chat: i64, bot: i64, query_id: i64) -> anyhow::Result<()> {
    let bot = found(refs, bot)?;
    let peer = known(refs, chat).unwrap_or(bot);
    client
        .invoke(&tl::functions::messages::ProlongWebView {
            silent: false,
            peer: peer.into(),
            bot: bot.into(),
            query_id,
            reply_to: None,
            send_as: None,
        })
        .await?;
    Ok(())
}
