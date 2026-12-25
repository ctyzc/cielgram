//! Окно мини-приложения: обычное окно Windows в своём потоке и два WebView2 внутри —
//! наша шапка с кнопками и страница бота. Страница до шапки не дотягивается.

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::VecDeque,
    path::PathBuf,
    sync::mpsc,
};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};
use wry::{
    PermissionResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    dpi::{PhysicalPosition, PhysicalSize},
    raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle},
};

use super::{App, Back, Effect, Out, invoked, receive_js};

const WM_WAKE: u32 = WM_APP + 1;
const KEEP_ALIVE: usize = 1;
const HEADER: u32 = 44;

/// Страница сообщает программе через это и ничего больше не видит.
const BRIDGE: &str = "if(window===window.top){window.TelegramWebviewProxy=Object.freeze({postEvent:function(t,d){window.ipc.postMessage(JSON.stringify([t,d===undefined?'':d]))}})}";

/// Что пришло изнутри окна; разбирается по очереди в цикле сообщений.
enum Inside {
    Page(String),
    Chrome(String),
    /// Страница просит новое окно.
    NewWindow(String),
}

struct State {
    app: App,
    chrome: Option<WebView>,
    content: Option<WebView>,
    out: Box<dyn Fn(Out)>,
    inbox: mpsc::Receiver<Back>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Inside>> = const { RefCell::new(VecDeque::new()) };
}

/// Открытое окно, каким его видит программа.
pub struct Handle {
    hwnd: isize,
    tx: mpsc::Sender<Back>,
}

impl Handle {
    fn post(&self, message: u32) {
        unsafe { PostMessageW(self.hwnd as HWND, message, 0, 0) };
    }
    pub fn send(&self, back: Back) {
        if self.tx.send(back).is_ok() {
            self.post(WM_WAKE);
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // Именно уничтожить, а не «нажать крестик»: вопросов при выходе не задаём.
        self.post(WM_APP + 2);
    }
}

struct Parent(HWND);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = std::num::NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
        // SAFETY: окно живёт, пока крутится цикл сообщений этого потока.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd))) })
    }
}

pub struct Spec {
    pub title: String,
    pub url: String,
    pub keyboard: bool,
    /// Хранилище страниц (localStorage, кэш).
    pub data: PathBuf,
    /// SOCKS5 `адрес:порт`, если cielgram работает через него.
    pub proxy: Option<String>,
    /// Демо: открыть в этой точке, не забирая фокус, и показать вшитую страницу.
    pub demo: Option<(i32, i32)>,
}

/// Открывает окно в отдельном потоке. `out` зовётся из него.
pub fn open(spec: Spec, out: impl Fn(Out) + Send + 'static) -> Result<Handle, String> {
    let (tx, rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, String>>();
    std::thread::Builder::new()
        .name("miniapp".into())
        .spawn(move || run(spec, Box::new(out), rx, ready_tx))
        .map_err(|e| e.to_string())?;
    let hwnd = ready_rx.recv().map_err(|e| e.to_string())??;
    Ok(Handle { hwnd, tx })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn run(spec: Spec, out: Box<dyn Fn(Out)>, inbox: mpsc::Receiver<Back>, ready: mpsc::Sender<Result<isize, String>>) {
    let hwnd = unsafe { create_window(&spec) };
    if hwnd.is_null() {
        let _ = ready.send(Err("CreateWindowExW".into()));
        return;
    }
    // Отвечаем сразу: запуск WebView2 занимает секунды, окно программы не должно ждать.
    let _ = ready.send(Ok(hwnd as isize));
    let app = App::new(spec.title.clone(), spec.keyboard);
    STATE.with_borrow_mut(|s| *s = Some(State { app, chrome: None, content: None, out, inbox }));
    let mut context = WebContext::new(Some(spec.data.clone()));
    match build(hwnd, &spec, &mut context) {
        Ok((chrome, content)) => {
            STATE.with_borrow_mut(|s| {
                if let Some(s) = s {
                    (s.chrome, s.content) = (Some(chrome), Some(content));
                }
            });
            layout(hwnd);
            unsafe {
                SetTimer(hwnd, KEEP_ALIVE, 55_000, None);
                PostMessageW(hwnd, WM_WAKE, 0, 0);
            }
        }
        Err(e) => {
            if spec.demo.is_none() {
                let text = crate::lang::tr("Не открылось окно приложения. Нужен Microsoft Edge WebView2.", "The app window did not open. Microsoft Edge WebView2 is required.");
                unsafe { MessageBoxW(hwnd, wide(&format!("{text}\n\n{e}")).as_ptr(), wide("cielgram").as_ptr(), MB_ICONWARNING) };
            }
            unsafe { DestroyWindow(hwnd) };
        }
    }
    let mut message: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    // Сначала WebView, потом его папка и окно.
    if let Some(state) = STATE.with_borrow_mut(Option::take) {
        (state.out)(Out::Closed);
    }
    QUEUE.with_borrow_mut(VecDeque::clear);
    drop(context);
}

unsafe fn create_window(spec: &Spec) -> HWND {
    unsafe {
        let class = wide("cielgram-miniapp");
        let instance = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        wc.hIcon = LoadIconW(instance, 1 as *const u16);
        // Повторная регистрация просто не удаётся.
        RegisterClassW(&wc);
        let (x, y) = spec.demo.unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
        let ex = if spec.demo.is_some() { WS_EX_NOACTIVATE } else { 0 };
        let hwnd = CreateWindowExW(
            ex,
            class.as_ptr(),
            wide(&spec.title).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            420,
            680,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return hwnd;
        }
        crate::privacy::cover(hwnd);
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 420 * dpi / 96, 680 * dpi / 96, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        let dark = 1i32;
        DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const dark).cast(), 4);
        ShowWindow(hwnd, if spec.demo.is_some() { SW_SHOWNOACTIVATE } else { SW_SHOWNORMAL });
        if spec.demo.is_none() {
            SetForegroundWindow(hwnd);
        }
        hwnd
    }
}

fn enqueue(hwnd: isize, event: Inside) {
    QUEUE.with_borrow_mut(|q| q.push_back(event));
    unsafe { PostMessageW(hwnd as HWND, WM_WAKE, 0, 0) };
}

fn local(body: &'static str) -> wry::http::Response<Cow<'static, [u8]>> {
    let mut response = wry::http::Response::new(Cow::Borrowed(body.as_bytes()));
    response.headers_mut().insert("Content-Type", wry::http::HeaderValue::from_static("text/html; charset=utf-8"));
    response
}

fn build(hwnd: HWND, spec: &Spec, context: &mut WebContext) -> wry::Result<(WebView, WebView)> {
    let at = hwnd as isize;
    let parent = Parent(hwnd);
    // Обе части окна делят одно хранилище, поэтому параметры браузера у них обязаны совпадать.
    let args = browser_args(spec.proxy.as_deref());
    let chrome = WebViewBuilder::new_with_web_context(context)
        .with_additional_browser_args(args.clone())
        .with_custom_protocol("ciel".into(), |_, _| local(include_str!("chrome.html")))
        .with_https_scheme(true)
        .with_url("ciel://localhost/chrome")
        .with_ipc_handler(move |r| enqueue(at, Inside::Chrome(r.into_body())))
        .with_navigation_handler(|url| url.starts_with("https://ciel.localhost/"))
        .with_background_color((20, 20, 20, 255))
        .with_focused(false)
        .with_devtools(false)
        .with_browser_accelerator_keys(false)
        .build_as_child(&parent)?;

    let demo = spec.demo.is_some();
    let mut content = WebViewBuilder::new_with_web_context(context)
        .with_additional_browser_args(args)
        .with_initialization_script(BRIDGE)
        .with_ipc_handler(move |r| {
            // Сообщения принимаем только от страницы по https.
            if r.uri().scheme_str() == Some("https") {
                enqueue(at, Inside::Page(r.into_body()));
            }
        })
        .with_navigation_handler(move |url| {
            url.starts_with("https://") && (!demo || url.starts_with("https://ciel.localhost/"))
        })
        .with_new_window_req_handler(move |url, _| {
            enqueue(at, Inside::NewWindow(url));
            wry::NewWindowResponse::Deny
        })
        .with_download_started_handler(|_, _| false)
        // Камера, микрофон, геопозиция, уведомления и буфер: всегда нет.
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_general_autofill_enabled(false)
        .with_background_color((20, 20, 20, 255))
        .with_focused(!demo)
        .with_devtools(false)
        .with_browser_accelerator_keys(false);
    content = if demo {
        content
            .with_custom_protocol("ciel".into(), |_, _| local(include_str!("demo.html")))
            .with_https_scheme(true)
            .with_url("ciel://localhost/demo")
    } else {
        content.with_url(&spec.url)
    };
    Ok((chrome, content.build_as_child(&parent)?))
}

/// Свои параметры заменяют параметры wry целиком, поэтому его обычные повторены здесь.
fn browser_args(proxy: Option<&str>) -> String {
    let mut args = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required".to_string();
    if let Some(address) = proxy {
        // WebRTC иначе ходит по UDP мимо прокси и выдаёт настоящий адрес.
        args += &format!(" --proxy-server=socks5://{address} --force-webrtc-ip-handling-policy=disable_non_proxied_udp");
    }
    args
}

fn layout(hwnd: HWND) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut r) };
    let (w, h) = (r.right.max(0) as u32, r.bottom.max(0) as u32);
    if w == 0 || h == 0 {
        return;
    }
    let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
    let px = |v: u32| (v as f32 * scale).round() as u32;
    let rect = |y: u32, height: u32| Rect { position: PhysicalPosition::new(0, y as i32).into(), size: PhysicalSize::new(w, height).into() };
    STATE.with(|s| {
        // Во время запуска WebView2 сообщения приходят вложенно.
        let Ok(s) = s.try_borrow() else { return };
        let Some(s) = s.as_ref() else { return };
        let (top, bottom) = (px(HEADER), px(s.app.bottom_height()));
        let height = h.saturating_sub(top + bottom).max(1);
        if let Some(chrome) = &s.chrome {
            let _ = chrome.set_bounds(rect(0, h));
        }
        if let Some(content) = &s.content {
            let _ = content.set_bounds(rect(top, height));
            let _ = content.set_visible(!s.app.popup_open());
        }
    });
}

fn viewport(hwnd: HWND, state: &State) -> serde_json::Value {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut r) };
    let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
    let height = (r.bottom as f32 / scale) as i32 - (HEADER + state.app.bottom_height()) as i32;
    serde_json::json!({ "width": (r.right as f32 / scale) as i32, "height": height.max(0), "is_expanded": true, "is_state_stable": true })
}

fn page_event(state: &State, event: &str, data: &serde_json::Value) {
    if let Some(content) = &state.content {
        let _ = content.evaluate_script(&receive_js(event, data));
    }
}

fn redraw(state: &State) {
    if let Some(chrome) = &state.chrome {
        let _ = chrome.evaluate_script(&format!("window.draw&&window.draw({})", state.app.view()));
    }
}

/// Выполняет то, что решило состояние. `true` — окно пора закрыть.
fn apply(hwnd: HWND, state: &mut State, effects: Vec<Effect>) -> (bool, bool) {
    let (mut close, mut moved) = (false, false);
    for effect in effects {
        match effect {
            Effect::Page(event, data) => page_event(state, event, &data),
            Effect::Redraw => {
                redraw(state);
                moved = true;
            }
            Effect::Close => close = true,
            Effect::Out(out) => (state.out)(out),
        }
    }
    if moved {
        page_event(state, "viewport_changed", &viewport(hwnd, state));
    }
    (close, moved)
}

fn process(hwnd: HWND) {
    let mut close = false;
    let mut moved = false;
    loop {
        let event = QUEUE.with_borrow_mut(VecDeque::pop_front);
        let done = STATE.with(|s| {
            let Ok(mut s) = s.try_borrow_mut() else { return true };
            let Some(state) = s.as_mut() else { return true };
            let effects = match &event {
                Some(Inside::Page(body)) => match serde_json::from_str::<(String, String)>(body) {
                    Ok((kind, data)) if kind == "web_app_request_viewport" => {
                        let _ = data;
                        vec![Effect::Page("viewport_changed", viewport(hwnd, state))]
                    }
                    Ok((kind, data)) => state.app.on_page(&kind, &data),
                    Err(_) => Vec::new(),
                },
                Some(Inside::Chrome(body)) => {
                    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
                    let get = |k: &str| v.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
                    match get("a").as_str() {
                        "ready" => vec![Effect::Redraw],
                        action => state.app.on_chrome(action, &get("id")),
                    }
                }
                Some(Inside::NewWindow(url)) => state.app.on_page("web_app_open_link", &serde_json::json!({ "url": url }).to_string()),
                None => {
                    let mut effects = Vec::new();
                    while let Ok(Back::Invoked { req, result }) = state.inbox.try_recv() {
                        effects.push(Effect::Page("custom_method_invoked", invoked(req, result)));
                    }
                    effects
                }
            };
            let (c, m) = apply(hwnd, state, effects);
            close |= c;
            moved |= m;
            event.is_none()
        });
        if done {
            break;
        }
    }
    if close {
        unsafe { DestroyWindow(hwnd) };
    } else if moved {
        layout(hwnd);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_WAKE => process(hwnd),
        m if m == WM_APP + 2 => unsafe {
            DestroyWindow(hwnd);
        },
        WM_SIZE => {
            layout(hwnd);
            STATE.with(|s| {
                if let Some(state) = s.try_borrow().ok().as_ref().and_then(|s| s.as_ref()) {
                    page_event(state, "viewport_changed", &viewport(hwnd, state));
                }
            });
        }
        WM_TIMER if w == KEEP_ALIVE => STATE.with(|s| {
            if let Some(state) = s.try_borrow().ok().as_ref().and_then(|s| s.as_ref()) {
                (state.out)(Out::KeepAlive);
            }
        }),
        WM_CLOSE => {
            let close = STATE.with(|s| {
                let Ok(mut s) = s.try_borrow_mut() else { return true };
                let Some(state) = s.as_mut() else { return true };
                if state.content.is_none() {
                    return true;
                }
                let effects = state.app.close_requested();
                apply(hwnd, state, effects).0
            });
            if close {
                unsafe { DestroyWindow(hwnd) };
            } else {
                layout(hwnd);
            }
        }
        WM_DPICHANGED => unsafe {
            let r = &*(l as *const RECT);
            SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
        },
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(hwnd, message, w, l) },
    }
    0
}
