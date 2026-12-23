//! MTProxy без переделки grammers.
//!
//! grammers умеет только SOCKS5, поэтому на этом же компьютере поднимается маленький SOCKS5,
//! который принимает только адреса дата-центров Telegram и переводит соединение в протокол
//! MTProxy: обфускация с секретом, для `dd`-секретов дополнение пакетов, для `ee` — ещё и
//! маскировка под TLS. Мимо прокси он никуда не ходит.

use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use aes::cipher::{KeyIvInit, StreamCipher};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::lang::tr;

type Ctr = ctr::Ctr128BE<aes::Aes256>;

/// Сколько ждём соединения с прокси и его ответа.
const WAIT: Duration = Duration::from_secs(20);
/// Больше этого пакетов не бывает: защита от мусора вместо длины.
const MAX_FRAME: usize = 2 * 1024 * 1024;
const TLS_CHUNK: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Plain,
    Padded,
    /// Домен, под сайт которого маскируется соединение.
    Tls(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub key: [u8; 16],
    pub kind: Kind,
}

impl Server {
    /// Секрет обратно в шестнадцатеричном виде.
    fn secret(&self) -> String {
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        match &self.kind {
            Kind::Plain => hex(&self.key),
            Kind::Padded => format!("dd{}", hex(&self.key)),
            Kind::Tls(domain) => format!("ee{}{}", hex(&self.key), hex(domain.as_bytes())),
        }
    }

    /// Вид, в котором прокси лежит в настройках.
    pub fn link(&self) -> String {
        format!("tg://proxy?server={}&port={}&secret={}", self.host, self.port, self.secret())
    }
}

/// Это ссылка на MTProxy (пусть даже с ошибкой внутри).
pub fn is_link(s: &str) -> bool {
    query(s).is_some()
}

fn query(s: &str) -> Option<&str> {
    let s = s.trim();
    if let Some(q) = s.strip_prefix("tg://proxy?") {
        return Some(q);
    }
    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    ["t.me/proxy?", "telegram.me/proxy?", "telegram.dog/proxy?"].iter().find_map(|p| rest.strip_prefix(p))
}

fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let code = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        match code {
            Some(c) => {
                out.push(c);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Секрет бывает шестнадцатеричным или в base64.
fn secret_bytes(s: &str) -> Option<Vec<u8>> {
    if s.len() >= 32 && s.len() % 2 == 0 && s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect();
    }
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

pub fn parse(link: &str) -> Result<Server, &'static str> {
    let bad = tr("Ссылка MTProxy неполная или испорчена", "The MTProxy link is incomplete or broken");
    let q = query(link).ok_or(bad)?;
    let get = |name: &str| q.split('&').find_map(|p| p.split_once('=').filter(|(k, _)| *k == name).map(|(_, v)| v));
    let host = unpercent(get("server").ok_or(bad)?);
    let port = get("port").and_then(|p| p.parse::<u16>().ok()).filter(|p| *p != 0).ok_or(bad)?;
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c)) {
        return Err(bad);
    }
    // `+` в base64 остаётся плюсом: это не форма, пробелов в секрете нет.
    let secret = secret_bytes(&unpercent(get("secret").ok_or(bad)?)).ok_or(bad)?;
    let (key, kind) = match secret.len() {
        16 => (&secret[..], Kind::Plain),
        17 if secret[0] == 0xdd => (&secret[1..], Kind::Padded),
        n if n > 17 && n <= 17 + 182 && secret[0] == 0xee => {
            let domain = std::str::from_utf8(&secret[17..]).map_err(|_| bad)?;
            if !domain.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) {
                return Err(bad);
            }
            (&secret[1..17], Kind::Tls(domain.to_string()))
        }
        _ => return Err(tr("Такой вид секрета MTProxy не поддерживается", "This kind of MTProxy secret is not supported")),
    };
    Ok(Server { host, port, key: key.try_into().map_err(|_| bad)?, kind })
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("system random numbers");
    b
}

fn err(text: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, text)
}

/// Первые 64 байта соединения и оба шифра. `key` пуст только при прямом соединении в тесте.
fn handshake(key: &[u8], tag: u8, dc: i16) -> ([u8; 64], Ctr, Ctr) {
    let mut init: [u8; 64] = random();
    loop {
        let first: [u8; 4] = [init[0], init[1], init[2], init[3]];
        let looks_like = [*b"HEAD", *b"POST", *b"GET ", *b"OPTI", [0x16, 0x03, 0x01, 0x02], [0xdd; 4], [0xee; 4]].contains(&first);
        if init[0] != 0xef && !looks_like && init[4..8] != [0; 4] {
            break;
        }
        init = random();
    }
    init[56..60].copy_from_slice(&[tag; 4]);
    init[60..62].copy_from_slice(&dc.to_le_bytes());

    let mut back = [0u8; 48];
    back.copy_from_slice(&init[8..56]);
    back.reverse();
    let cipher = |material: &[u8]| {
        let mut k = [0u8; 32];
        if key.is_empty() {
            k.copy_from_slice(&material[..32]);
        } else {
            k.copy_from_slice(&Sha256::new().chain_update(&material[..32]).chain_update(key).finalize());
        }
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&material[32..48]);
        Ctr::new(&k.into(), &iv.into())
    };
    let mut enc = cipher(&init[8..56]);
    let dec = cipher(&back);
    let mut sealed = init;
    enc.apply_keystream(&mut sealed);
    init[56..].copy_from_slice(&sealed[56..]);
    (init, enc, dec)
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("any key length");
    for p in parts {
        mac.update(p);
    }
    let mut out = [0; 32];
    out.copy_from_slice(&mac.finalize().into_bytes());
    out
}

/// ClientHello, похожий на браузерный, ровно 517 байт. Случайное поле пока нулевое.
fn client_hello(domain: &str) -> Vec<u8> {
    fn sized(body: &[u8]) -> Vec<u8> {
        let mut v = (body.len() as u16).to_be_bytes().to_vec();
        v.extend_from_slice(body);
        v
    }
    fn ext(out: &mut Vec<u8>, kind: u16, body: &[u8]) {
        out.extend_from_slice(&kind.to_be_bytes());
        out.extend(sized(body));
    }
    let [a, b] = random::<2>().map(|x| (x & 0xf0) | 0x0a);
    let mut extensions = Vec::new();
    ext(&mut extensions, u16::from_be_bytes([a, a]), &[]);
    let mut name = vec![0];
    name.extend(sized(domain.as_bytes()));
    ext(&mut extensions, 0x0000, &sized(&name));
    ext(&mut extensions, 0x0017, &[]);
    ext(&mut extensions, 0xff01, &[0]);
    ext(&mut extensions, 0x000a, &sized(&[b, b, 0x00, 0x1d, 0x00, 0x17, 0x00, 0x18]));
    ext(&mut extensions, 0x000b, &[1, 0]);
    ext(&mut extensions, 0x0023, &[]);
    ext(&mut extensions, 0x0010, &sized(b"\x02h2\x08http/1.1"));
    ext(&mut extensions, 0x0005, &[1, 0, 0, 0, 0]);
    ext(&mut extensions, 0x000d, &sized(&[4, 3, 8, 4, 4, 1, 5, 3, 8, 5, 5, 1, 8, 6, 6, 1]));
    ext(&mut extensions, 0x0012, &[]);
    let mut share = vec![0x00, 0x1d];
    share.extend(sized(&random::<32>()));
    ext(&mut extensions, 0x0033, &sized(&share));
    ext(&mut extensions, 0x002d, &[1, 1]);
    ext(&mut extensions, 0x002b, &[6, b, b, 3, 4, 3, 3]);

    let mut body = vec![3, 3];
    body.extend([0; 32]);
    body.push(32);
    body.extend(random::<32>());
    body.extend(sized(&[a, a, 0x13, 0x01, 0x13, 0x02, 0x13, 0x03, 0xc0, 0x2b, 0xc0, 0x2f, 0xc0, 0x2c, 0xc0, 0x30, 0xcc, 0xa9, 0xcc, 0xa8, 0xc0, 0x13, 0xc0, 0x14, 0x00, 0x9c, 0x00, 0x9d, 0x00, 0x2f, 0x00, 0x35]));
    body.extend([1, 0]);
    // Заголовки записи и рукопожатия, длина списка расширений и заголовок дополнения.
    let used = 5 + 4 + body.len() + 2 + extensions.len() + 4;
    ext(&mut extensions, 0x0015, &vec![0; 517usize.saturating_sub(used)]);
    body.extend(sized(&extensions));

    let mut hello = vec![0x16, 0x03, 0x01];
    hello.extend(((body.len() + 4) as u16).to_be_bytes());
    hello.extend([1, 0]);
    hello.extend(sized(&body));
    hello
}

/// Одна запись TLS: тип и всё вместе с заголовком.
async fn tls_record(s: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut head = [0; 5];
    s.read_exact(&mut head).await?;
    let len = u16::from_be_bytes([head[3], head[4]]) as usize;
    if head[1] != 3 || len > TLS_CHUNK + 2048 {
        return Err(err("MTProxy: the answer is not TLS"));
    }
    let mut record = head.to_vec();
    record.resize(5 + len, 0);
    s.read_exact(&mut record[5..]).await?;
    Ok(record)
}

/// Притворяемся, что открываем сайт: прокси узнаёт своих по подписи в случайном поле.
async fn tls_greeting(s: &mut TcpStream, key: &[u8], domain: &str) -> io::Result<()> {
    let mut hello = client_hello(domain);
    let mut sign = hmac(key, &[&hello]);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
    for (b, t) in sign[28..].iter_mut().zip(now.to_le_bytes()) {
        *b ^= t;
    }
    hello[11..43].copy_from_slice(&sign);
    s.write_all(&hello).await?;

    let mut answer = Vec::new();
    for kind in [0x16, 0x14, 0x17] {
        let record = tls_record(s).await?;
        if record[0] != kind {
            return Err(err("MTProxy: unexpected TLS answer"));
        }
        answer.extend(record);
    }
    if answer.len() < 43 {
        return Err(err("MTProxy: short TLS answer"));
    }
    let got: [u8; 32] = answer[11..43].try_into().map_err(|_| err("MTProxy: short TLS answer"))?;
    answer[11..43].fill(0);
    if hmac(key, &[&sign, &answer]) != got {
        // Отвечает настоящий сайт, а не прокси: секрет не тот.
        return Err(err("MTProxy: the server did not accept the secret"));
    }
    Ok(())
}

/// Сколько байт пакета настоящие: остальное — случайное дополнение `dd`-режима.
fn unpadded(frame: &[u8]) -> Option<usize> {
    let len = frame.len();
    if len < 4 {
        return None;
    }
    // Код ошибки: отрицательное число, за ним только дополнение.
    if len < 20 {
        return Some(4);
    }
    let real = if frame[..8] == [0; 8] {
        20usize.checked_add(u32::from_le_bytes(frame[16..20].try_into().ok()?) as usize)?
    } else if len < 24 + 16 {
        4
    } else {
        24 + (len - 24) / 16 * 16
    };
    (real <= len).then_some(real)
}

/// От программы к прокси: тот же пакет, при нужде с дополнением, зашифрованный.
fn pack_up(payload: &[u8], padded: bool, enc: &mut Ctr) -> Vec<u8> {
    let extra = if padded { usize::from(random::<1>()[0] & 15) } else { 0 };
    let mut out = ((payload.len() + extra) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(payload);
    out.extend_from_slice(&random::<16>()[..extra]);
    enc.apply_keystream(&mut out);
    out
}

/// Заворачивает в записи TLS.
fn tls_wrap(data: &[u8], first: &mut bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 32);
    if std::mem::take(first) {
        out.extend_from_slice(&[0x14, 3, 3, 0, 1, 1]);
    }
    for chunk in data.chunks(TLS_CHUNK) {
        out.extend_from_slice(&[0x17, 3, 3]);
        out.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
        out.extend_from_slice(chunk);
    }
    out
}

async fn upward(mut local: impl AsyncRead + Unpin, mut remote: impl AsyncWrite + Unpin, mut head: Option<[u8; 64]>, mut enc: Ctr, kind: &Kind) -> io::Result<()> {
    // grammers начинает с метки своего транспорта: у прокси своя, в заголовке.
    let mut tag = [0; 4];
    local.read_exact(&mut tag).await?;
    if tag != [0xee; 4] {
        return Err(err("MTProxy: unexpected local transport"));
    }
    let mut first = true;
    loop {
        let len = local.read_u32_le().await? as usize;
        if len > MAX_FRAME {
            return Err(err("MTProxy: packet too long"));
        }
        let mut payload = vec![0; len];
        local.read_exact(&mut payload).await?;
        let mut data = pack_up(&payload, *kind != Kind::Plain, &mut enc);
        if let Some(head) = head.take() {
            data.splice(0..0, head);
        }
        if matches!(kind, Kind::Tls(_)) {
            data = tls_wrap(&data, &mut first);
        }
        remote.write_all(&data).await?;
    }
}

async fn downward(mut remote: impl AsyncRead + Unpin, mut local: impl AsyncWrite + Unpin, mut dec: Ctr, kind: &Kind) -> io::Result<()> {
    let mut buf = Vec::new();
    let mut chunk = vec![0; TLS_CHUNK];
    loop {
        let start = buf.len();
        if matches!(kind, Kind::Tls(_)) {
            let record = tls_record(&mut remote).await?;
            if record[0] != 0x17 {
                continue;
            }
            buf.extend_from_slice(&record[5..]);
        } else {
            let n = remote.read(&mut chunk).await?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        dec.apply_keystream(&mut buf[start..]);

        let mut at = 0;
        while let Some(head) = buf.get(at..at + 4) {
            let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
            if len > MAX_FRAME {
                return Err(err("MTProxy: packet too long"));
            }
            let Some(frame) = buf.get(at + 4..at + 4 + len) else { break };
            let real = match kind {
                Kind::Plain => len,
                _ => unpadded(frame).ok_or_else(|| err("MTProxy: broken packet"))?,
            };
            let mut out = (real as u32).to_le_bytes().to_vec();
            out.extend_from_slice(&frame[..real]);
            local.write_all(&out).await?;
            at += 4 + len;
        }
        buf.drain(..at);
    }
}

/// Номер дата-центра по его адресу; `None` — это не Telegram, туда не соединяем.
pub type Lookup = Arc<dyn Fn(IpAddr) -> Option<i16> + Send + Sync>;

/// Разбирает запрос SOCKS5 с паролем и возвращает адрес, куда просят.
async fn socks_request(s: &mut TcpStream, login: &str) -> io::Result<IpAddr> {
    let mut head = [0; 2];
    s.read_exact(&mut head).await?;
    let mut methods = vec![0; usize::from(head[1])];
    s.read_exact(&mut methods).await?;
    if head[0] != 5 || !methods.contains(&2) {
        return Err(err("SOCKS: password required"));
    }
    s.write_all(&[5, 2]).await?;
    // Имя и пароль, оба равны `login`: другим программам на компьютере сюда нельзя.
    let mut ok = true;
    s.read_u8().await?;
    for _ in 0..2 {
        let mut word = vec![0; usize::from(s.read_u8().await?)];
        s.read_exact(&mut word).await?;
        ok &= word == login.as_bytes();
    }
    s.write_all(&[1, u8::from(!ok)]).await?;
    if !ok {
        return Err(err("SOCKS: wrong password"));
    }
    let mut request = [0; 4];
    s.read_exact(&mut request).await?;
    let ip = match request {
        [5, 1, _, 1] => {
            let mut a = [0; 4];
            s.read_exact(&mut a).await?;
            IpAddr::V4(Ipv4Addr::from(a))
        }
        [5, 1, _, 4] => {
            let mut a = [0; 16];
            s.read_exact(&mut a).await?;
            IpAddr::V6(Ipv6Addr::from(a))
        }
        _ => return Err(err("SOCKS: unsupported request")),
    };
    s.read_u16().await?;
    Ok(ip)
}

async fn connect(server: &Server, dc: i16) -> io::Result<(TcpStream, [u8; 64], Ctr, Ctr)> {
    let mut remote = TcpStream::connect((server.host.as_str(), server.port)).await?;
    if let Kind::Tls(domain) = &server.kind {
        tls_greeting(&mut remote, &server.key, domain).await?;
    }
    let tag = if server.kind == Kind::Plain { 0xee } else { 0xdd };
    let (head, enc, dec) = handshake(&server.key, tag, dc);
    Ok((remote, head, enc, dec))
}

async fn serve(mut local: TcpStream, server: Arc<Server>, login: Arc<str>, dc_of: Lookup) -> io::Result<()> {
    let ip = socks_request(&mut local, &login).await?;
    let found = match dc_of(ip) {
        Some(dc) => tokio::time::timeout(WAIT, connect(&server, dc)).await.unwrap_or_else(|_| Err(ErrorKind::TimedOut.into())),
        None => Err(err("MTProxy: not a Telegram address")),
    };
    let reply = |code| [5, code, 0, 1, 0, 0, 0, 0, 0, 0];
    let (mut remote, head, enc, dec) = match found {
        Ok(found) => found,
        Err(e) => {
            local.write_all(&reply(5)).await?;
            return Err(e);
        }
    };
    local.write_all(&reply(0)).await?;
    let (local_in, local_out) = local.split();
    let (remote_in, remote_out) = remote.split();
    // Закрылась одна сторона — закрываем всё, grammers соединится заново.
    tokio::select! {
        r = upward(local_in, remote_out, Some(head), enc, &server.kind) => r,
        r = downward(remote_in, local_out, dec, &server.kind) => r,
    }
}

/// Поднимает переходник и возвращает адрес SOCKS5 для grammers.
pub async fn start(server: Server, dc_of: Lookup) -> io::Result<String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let login: Arc<str> = random::<16>().iter().map(|b| format!("{b:02x}")).collect::<String>().into();
    let url = format!("socks5://{login}:{login}@127.0.0.1:{port}");
    let server = Arc::new(server);
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((local, _)) => {
                    let (server, login, dc_of) = (server.clone(), login.clone(), dc_of.clone());
                    tokio::spawn(async move {
                        let _ = serve(local, server, login, dc_of).await;
                    });
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
    });
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff";

    #[test]
    fn links() {
        let plain = parse(&format!("tg://proxy?server=1.2.3.4&port=443&secret={KEY}")).unwrap();
        assert_eq!((plain.host.as_str(), plain.port, &plain.kind, plain.key[1]), ("1.2.3.4", 443, &Kind::Plain, 0x11));
        let dd = parse(&format!("https://t.me/proxy?port=8888&secret=dd{KEY}&server=proxy.example.com")).unwrap();
        assert_eq!(dd.kind, Kind::Padded);
        let ee = parse(&format!("t.me/proxy?server=a.b&port=1&secret=ee{KEY}676f6f676c652e636f6d")).unwrap();
        assert_eq!(ee.kind, Kind::Tls("google.com".into()));
        // Тот же секрет в base64, как его часто дают в ссылках.
        let b64 = parse("tg://proxy?server=a.b&port=1&secret=7gARIjNEVWZ3iJmqu8zd7v9nb29nbGUuY29t").unwrap();
        assert_eq!(b64, ee);
        for s in [plain, dd, ee] {
            assert_eq!(parse(&s.link()), Ok(s));
        }
        for bad in ["tg://proxy?server=a&port=1", "tg://proxy?server=a&port=0&secret=00112233445566778899aabbccddeeff", "tg://proxy?server=a/b&port=1&secret=00112233445566778899aabbccddeeff", "tg://proxy?server=a&port=1&secret=0011"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(!is_link("https://evil.example/t.me/proxy?server=a"));
        assert!(!is_link("tg://proxyx?server=a"));
    }

    #[test]
    fn hello_has_fixed_size_and_name() {
        for domain in ["a.b", "a-rather-long-name.of.some.site.example.com"] {
            let h = client_hello(domain);
            assert_eq!(h.len(), 517);
            assert_eq!(u16::from_be_bytes([h[3], h[4]]) as usize, 512);
            assert!(h.windows(domain.len()).any(|w| w == domain.as_bytes()));
        }
    }

    #[test]
    fn padding_is_cut_off() {
        assert_eq!(unpadded(&[1; 4 + 11]), Some(4));
        assert_eq!(unpadded(&[1; 24 + 32 + 15]), Some(24 + 32));
        let mut plain = vec![0u8; 20];
        plain[16] = 8;
        plain.extend([7; 8 + 5]);
        assert_eq!(unpadded(&plain), Some(28));
        assert_eq!(unpadded(&[0; 3]), None);
    }

    /// Прокси в миниатюре: разбирает заголовок как настоящий и отсылает пакет обратно.
    async fn fake_proxy(listener: TcpListener, server: Server, dc: i16) {
        let (mut s, _) = listener.accept().await.unwrap();
        let tls = matches!(server.kind, Kind::Tls(_));
        if tls {
            let mut hello = vec![0; 517];
            s.read_exact(&mut hello).await.unwrap();
            let got: [u8; 32] = hello[11..43].try_into().unwrap();
            hello[11..43].fill(0);
            assert_eq!(hmac(&server.key, &[&hello])[..28], got[..28]);
            let mut answer = vec![0x16, 3, 3, 0, 40];
            answer.extend([0; 40]);
            answer.extend([0x14, 3, 3, 0, 1, 1, 0x17, 3, 3, 0, 9, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
            let sign = hmac(&server.key, &[&got, &answer]);
            answer[11..43].copy_from_slice(&sign);
            s.write_all(&answer).await.unwrap();
            assert_eq!(tls_record(&mut s).await.unwrap()[0], 0x14);
        }
        let mut data = if tls {
            tls_record(&mut s).await.unwrap()[5..].to_vec()
        } else {
            let mut head = vec![0; 68];
            s.read_exact(&mut head).await.unwrap();
            head
        };
        let init: [u8; 64] = data[..64].try_into().unwrap();
        let mut back = init[8..56].to_vec();
        back.reverse();
        let cipher = |m: &[u8]| {
            let k = Sha256::new().chain_update(&m[..32]).chain_update(server.key).finalize();
            let iv: [u8; 16] = m[32..48].try_into().unwrap();
            Ctr::new(&k, &iv.into())
        };
        let (mut dec, mut enc) = (cipher(&init[8..56]), cipher(&back));
        let mut clear = init;
        dec.apply_keystream(&mut clear);
        assert_eq!(clear[56..60], [if server.kind == Kind::Plain { 0xee } else { 0xdd }; 4]);
        assert_eq!(i16::from_le_bytes([clear[60], clear[61]]), dc);

        let mut body = data.split_off(64);
        dec.apply_keystream(&mut body);
        if !tls {
            let len = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
            let mut rest = vec![0; 4 + len - body.len()];
            s.read_exact(&mut rest).await.unwrap();
            dec.apply_keystream(&mut rest);
            body.extend(rest);
        }
        let len = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
        let payload = &body[4..4 + len];
        let real = if server.kind == Kind::Plain { len } else { unpadded(payload).unwrap() };
        let mut reply = pack_up(&payload[..real], server.kind != Kind::Plain, &mut enc);
        if tls {
            reply = tls_wrap(&reply, &mut false);
        }
        // Двумя кусками: переходник должен дождаться целого пакета.
        s.write_all(&reply[..7]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        s.write_all(&reply[7..]).await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    }

    async fn socks(url: &str, ip: [u8; 4], password: Option<&str>) -> (TcpStream, u8) {
        let (login, addr) = url.strip_prefix("socks5://").unwrap().split_once('@').unwrap();
        let login = password.unwrap_or(login.split_once(':').unwrap().0);
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&[5, 1, 2]).await.unwrap();
        let mut two = [0; 2];
        s.read_exact(&mut two).await.unwrap();
        let mut auth = vec![1];
        for _ in 0..2 {
            auth.push(login.len() as u8);
            auth.extend(login.as_bytes());
        }
        s.write_all(&auth).await.unwrap();
        s.read_exact(&mut two).await.unwrap();
        if two[1] != 0 {
            return (s, 0xff);
        }
        let mut request = vec![5, 1, 0, 1];
        request.extend(ip);
        request.extend([1, 187]);
        s.write_all(&request).await.unwrap();
        let mut reply = [0; 10];
        s.read_exact(&mut reply).await.unwrap();
        (s, reply[1])
    }

    fn lookup() -> Lookup {
        Arc::new(|ip| (ip == IpAddr::from([9, 9, 9, 9])).then_some(4))
    }

    #[tokio::test]
    async fn packets_go_there_and_back() {
        for kind in [Kind::Plain, Kind::Padded, Kind::Tls("example.com".into())] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let server = Server { host: "127.0.0.1".into(), port: listener.local_addr().unwrap().port(), key: [7; 16], kind };
            tokio::spawn(fake_proxy(listener, server.clone(), 4));
            let url = start(server.clone(), lookup()).await.unwrap();
            let (mut s, code) = socks(&url, [9, 9, 9, 9], None).await;
            assert_eq!(code, 0, "{:?}", server.kind);
            let payload: Vec<u8> = (0..24 + 64).map(|i| i as u8 + 1).collect();
            let mut out = vec![0xee; 4];
            out.extend((payload.len() as u32).to_le_bytes());
            out.extend(&payload);
            s.write_all(&out).await.unwrap();
            let mut back = vec![0; 4 + payload.len()];
            tokio::time::timeout(Duration::from_secs(3), s.read_exact(&mut back)).await.unwrap().unwrap();
            assert_eq!(&back[..4], (payload.len() as u32).to_le_bytes());
            assert_eq!(&back[4..], &payload[..]);
        }
    }

    #[tokio::test]
    async fn only_telegram_and_only_with_the_password() {
        let server = Server { host: "127.0.0.1".into(), port: 9, key: [7; 16], kind: Kind::Plain };
        let url = start(server, lookup()).await.unwrap();
        assert_eq!(socks(&url, [8, 8, 8, 8], None).await.1, 5);
        assert_eq!(socks(&url, [9, 9, 9, 9], Some("guess")).await.1, 0xff);
    }

    /// Живая проверка без аккаунта: те же пакеты и дополнение против настоящего дата-центра
    /// (он понимает обфускацию без секрета). Запуск: `cargo test real_datacenter -- --ignored`.
    #[tokio::test]
    #[ignore = "needs network access to Telegram"]
    async fn real_datacenter() {
        for tag in [0xddu8, 0xee] {
            let mut remote = TcpStream::connect("149.154.167.51:443").await.unwrap();
            let (head, mut enc, dec) = handshake(&[], tag, 2);
            let kind = if tag == 0xdd { Kind::Padded } else { Kind::Plain };
            // req_pq_multi: первый шаг обмена ключами, никаких данных о пользователе.
            let mut payload = vec![0; 8];
            let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() << 32;
            payload.extend(id.to_le_bytes());
            payload.extend(20u32.to_le_bytes());
            payload.extend(0xbe7e8ef1u32.to_le_bytes());
            let nonce = random::<16>();
            payload.extend(nonce);
            let mut data = head.to_vec();
            data.extend(pack_up(&payload, tag == 0xdd, &mut enc));
            remote.write_all(&data).await.unwrap();
            let (mut near, far) = tokio::io::duplex(4096);
            let read = async {
                let mut len = [0; 4];
                near.read_exact(&mut len).await.unwrap();
                let mut answer = vec![0; u32::from_le_bytes(len) as usize];
                near.read_exact(&mut answer).await.unwrap();
                answer
            };
            let answer = tokio::time::timeout(WAIT, async {
                tokio::select! {
                    a = read => a,
                    r = downward(&mut remote, far, dec, &kind) => panic!("closed: {r:?}"),
                }
            })
            .await
            .unwrap();
            // resPQ с нашим nonce.
            assert_eq!(answer[20..24], 0x05162463u32.to_le_bytes());
            assert_eq!(answer[24..40], nonce);
        }
    }

    /// То же, но всей дорогой: grammers → переходник → `dd`-прокси → настоящий дата-центр.
    /// Прокси здесь свой, в тесте; проходит весь обмен ключами, аккаунт не нужен.
    #[tokio::test]
    #[ignore = "needs network access to Telegram"]
    async fn grammers_through_the_relay() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = Server { host: "127.0.0.1".into(), port: listener.local_addr().unwrap().port(), key: [5; 16], kind: Kind::Padded };
        let key = server.key;
        tokio::spawn(async move {
            let (mut near, _) = listener.accept().await.unwrap();
            let mut init = [0; 64];
            near.read_exact(&mut init).await.unwrap();
            let mut back = init[8..56].to_vec();
            back.reverse();
            let cipher = |m: &[u8]| {
                let k = Sha256::new().chain_update(&m[..32]).chain_update(key).finalize();
                let iv: [u8; 16] = m[32..48].try_into().unwrap();
                Ctr::new(&k, &iv.into())
            };
            let (mut from_app, mut to_app) = (cipher(&init[8..56]), cipher(&back));
            let mut skip = init;
            from_app.apply_keystream(&mut skip);
            let mut far = TcpStream::connect("149.154.167.51:443").await.unwrap();
            let (head, mut to_dc, mut from_dc) = handshake(&[], 0xdd, 2);
            far.write_all(&head).await.unwrap();
            let (mut a, mut b) = (near.split(), far.split());
            async fn pipe(r: &mut (impl AsyncRead + Unpin), w: &mut (impl AsyncWrite + Unpin), open: &mut Ctr, seal: &mut Ctr) {
                let mut buf = vec![0; 4096];
                loop {
                    let n = r.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    open.apply_keystream(&mut buf[..n]);
                    seal.apply_keystream(&mut buf[..n]);
                    if w.write_all(&buf[..n]).await.is_err() {
                        return;
                    }
                }
            }
            tokio::join!(pipe(&mut a.0, &mut b.1, &mut from_app, &mut to_dc), pipe(&mut b.0, &mut a.1, &mut from_dc, &mut to_app));
        });
        let dc: std::net::SocketAddr = "149.154.167.51:443".parse().unwrap();
        let url = start(server, Arc::new(move |ip| (ip == dc.ip()).then_some(2))).await.unwrap();
        let addr = grammers_mtsender::ServerAddr::Proxied { address: dc, proxy: url };
        let made = tokio::time::timeout(WAIT, grammers_mtsender::connect(grammers_mtproto::transport::Intermediate::new(), addr)).await.unwrap();
        assert!(made.is_ok(), "{:?}", made.err());
    }
}
