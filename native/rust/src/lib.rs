//! 鸿蒙专属 FFI 边界。SoundCraft（纯 Rust 数字音频工作站）与全部音频/视频编解码、混音、
//! 引擎逻辑保持在安全 Rust 上游（soundcraft 各 crate），本 crate 只做「宿主缝」接线。
//!
//! `SoundApp` 已把宿主缝直接暴露为**固有方法**：
//!   `new(engine: Engine, player: Option<Player>, services: Services)` /
//!   `logic(&mut self, &Context)` / `ui(&mut self, &mut Ui)` /
//!   `raw_input_hook(&mut self, &Context, &mut RawInput)` / `guarded(...)`。
//! 因此适配层直接驱动 wgpu + egui（不经 eframe / winit，也没有 GPU 合成器），比 VideoCraft 简单。
//!
//! 平台能力：
//!   1) 文件/目录选择器走 `Services`（ArkTS 系统选择器）；
//!   2) 软键盘随 egui 文本焦点自动显隐（`platform_output.ime`）；
//!   3) 关窗门控对齐上游 `apps/soundcraft` 的 `App::logic`：脏工程弹「保存更改？」，
//!      用户确认后才真正放行；
//!   4) 实时音频：OHOS 无 cpal 后端（空 shim 报「无设备」），`player` 传 `None`，
//!      编辑 / 离线合成 / 导出全部可用，仅无实时监听 / 录音。
#![allow(clippy::needless_lifetimes)]
mod appearance;
mod bridge;
mod display_color;
mod file_open;
mod form_factor;
mod input;
mod locale;
mod render;

use serde::Deserialize;
use soundcraft_ui_egui::{Services, SoundApp};
use std::{
    path::PathBuf,
    sync::{
        mpsc,
        OnceLock,
        atomic::{AtomicI8, Ordering},
    },
    time::{Duration, Instant},
};

/// 把 `log` crate 的记录转到 hilog：wgpu-hal 的 EGL 诊断（平台选择 / surface 创建 / swap 失败）
/// 默认没有 logger 就会被丢掉，设备上完全看不见。
#[cfg(target_env = "ohos")]
mod glog {
    use std::ffi::{c_char, CString};

    unsafe extern "C" {
        fn wc_hilog(level: i32, message: *const c_char);
    }

    struct Hilog;

    impl log::Log for Hilog {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, record: &log::Record<'_>) {
            let level = match record.level() {
                log::Level::Error => 2,
                log::Level::Warn => 1,
                _ => 0,
            };
            let line = format!("[{}] {}: {}", record.level(), record.target(), record.args());
            if let Ok(text) = CString::new(line) {
                // SAFETY: 有效的 NUL 结尾 C 字符串；wc_hilog 只读该指针。
                unsafe { wc_hilog(level, text.as_ptr()) };
            }
        }

        fn flush(&self) {}
    }

    static LOGGER: Hilog = Hilog;

    pub fn install() {
        if log::set_logger(&LOGGER).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
    }
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct Config {
    files: String,
    #[serde(default)]
    documents: String,
    #[serde(default = "default_scale")]
    scale: f32,
    #[serde(default)]
    language: String,
    /// 系统 locale（`zh-Hans-CN` 这类 BCP-47 标签），供「跟随系统」语言解析。
    #[serde(default, rename = "systemLocale")]
    system_locale: String,
    #[serde(default, rename = "displayP3")]
    display_p3: bool,
    #[serde(default, rename = "systemTheme")]
    system_theme: String,
    #[serde(default)]
    fullscreen: bool,
    #[serde(default, rename = "deviceType")]
    device_type: String,
    #[serde(default, rename = "widthVp")]
    width_vp: f32,
}
fn default_scale() -> f32 {
    1.
}

#[allow(dead_code)]
enum Message {
    Attach(usize, u32, u32),
    Resize(u32, u32),
    Detach,
    Frame,
    Active(bool),
    Input(input::Input),
    /// 媒体/工程文件：`(路径名, 字节)`。文件已由 ArkTS 落到沙箱 `.inbox`，这里只把沙箱路径交给上游。
    Open(String, Vec<u8>),
    Drop(String, Vec<u8>, f32, f32),
    DropFile(String, std::fs::File, f32, f32),
    Close,
    Wake(Duration),
}

static SEND: OnceLock<mpsc::Sender<Message>> = OnceLock::new();
fn send(message: Message) {
    if let Some(tx) = SEND.get() {
        let _ = tx.send(message);
    }
}

/// 把 ArkTS 上报的系统主题透传给 appearance 模块。
static SYSTEM_THEME_TOKEN: AtomicI8 = AtomicI8::new(0);

/// # Safety
/// `ptr`/`len` 必须在调用期间指向可读内存；调用方保证。
unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len > isize::MAX as usize || (ptr.is_null() && len != 0) {
        return None;
    }
    if len == 0 {
        return Some(&[]);
    }
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}

fn copy_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(data.len())
        .map_err(|e| format!("Not enough memory to open file: {e}"))?;
    bytes.extend_from_slice(data);
    Ok(bytes)
}

fn write_temp_file(dir: &str, name: &str, bytes: &[u8]) -> std::io::Result<String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let path = std::path::Path::new(dir).join(format!("{stamp}_{safe}"));
    std::fs::write(&path, bytes)?;
    Ok(path.to_string_lossy().into_owned())
}

// ===================== FFI 导出（C++ 边界调用） =====================

/// # Safety
/// 指针/长度对必须指向可读内存直到本调用返回；notify 回调在进程生命周期内保持有效。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wc_init(ptr: *const u8, len: usize, notify: bridge::Notify) -> bool {
    let Some(data) = (unsafe { bytes(ptr, len) }) else {
        return false;
    };
    let Ok(config) = serde_json::from_slice::<Config>(data) else {
        return false;
    };
    if !config.scale.is_finite() || config.scale <= 0. || config.scale > 8. {
        return false;
    }
    bridge::init(notify);
    #[cfg(target_env = "ohos")]
    glog::install();
    locale::install(&config.files, &config.system_locale, &config.language);
    if !config.system_theme.is_empty() {
        let dark = config.system_theme.eq_ignore_ascii_case("dark");
        SYSTEM_THEME_TOKEN.store(if dark { 1 } else { -1 }, Ordering::Release);
        appearance::set_dark(dark);
    }
    let (tx, rx) = mpsc::channel();
    if SEND.set(tx).is_err() {
        return true;
    }
    std::thread::Builder::new()
        .name("soundcraft-native".into())
        .spawn(move || {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker(config, rx)))
                .is_err()
            {
                bridge::notify(0, "error", "Native host initialization failed", &[]);
            }
        })
        .is_ok()
}

/// # Safety
/// 指针/长度对必须可读直到返回。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wc_input(ptr: *const u8, len: usize) {
    let Some(data) = (unsafe { bytes(ptr, len) }) else {
        return;
    };
    let Ok(value) = serde_json::from_slice(data) else {
        return;
    };
    send(Message::Input(value));
}

/// # Safety
/// 同 `wc_init`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wc_reply(
    id: u64,
    ok: bool,
    text: *const u8,
    text_len: usize,
    data: *const u8,
    len: usize,
) {
    let Some(text) = (unsafe { bytes(text, text_len) }) else {
        bridge::reply(id, Err("Invalid reply text buffer".into()));
        return;
    };
    let Some(data) = (unsafe { bytes(data, len) }) else {
        bridge::reply(id, Err("Invalid reply data buffer".into()));
        return;
    };
    let text = String::from_utf8_lossy(text).into_owned();
    bridge::reply(
        id,
        if ok {
            copy_bytes(data).map(|data| (text, data))
        } else {
            Err(text)
        },
    );
}

/// # Safety
/// 指针/长度对必须可读直到返回。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wc_open(text: *const u8, n: usize, data: *const u8, len: usize) {
    if let (Some(text), Some(data)) = (unsafe { bytes(text, n) }, unsafe { bytes(data, len) }) {
        match copy_bytes(data) {
            Ok(data) => send(Message::Open(String::from_utf8_lossy(text).into_owned(), data)),
            Err(error) => bridge::notify(0, "error", &error, &[]),
        }
    }
}

/// # Safety
/// 指针/长度对必须可读直到返回。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wc_drop(
    text: *const u8,
    n: usize,
    data: *const u8,
    len: usize,
    x: f32,
    y: f32,
) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    if let (Some(text), Some(data)) = (unsafe { bytes(text, n) }, unsafe { bytes(data, len) }) {
        send(Message::Drop(
            String::from_utf8_lossy(text).into_owned(),
            data.to_vec(),
            x,
            y,
        ));
    }
}

/// # Safety
/// `text`/`n` 必须可读且 `fd` 打开直到返回。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wc_drop_file(text: *const u8, n: usize, fd: i32, x: f32, y: f32) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    let Some(text) = (unsafe { bytes(text, n) }) else {
        return;
    };
    match unsafe { file_open::duplicate(fd) } {
        Ok(file) => send(Message::DropFile(
            String::from_utf8_lossy(text).into_owned(),
            file,
            x,
            y,
        )),
        Err(error) => bridge::notify(0, "error", &error, &[]),
    }
}

/// # Safety
/// `ptr`/`len` 为自由文本命令标识。SoundCraft 的控制通道是独立的 JSON-lines TCP 服务
/// （上游 `apps/soundcraft` 的 control_server），OHOS 首版不接；保留符号以满足 C++ 边界链接，
/// 调用即忽略。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wc_command(_ptr: *const u8, _len: usize) {}

/// # Safety
/// `window` 必须是存活的 OHNativeWindow，且已获取一个原生引用；该引用所有权转移给 worker 及其 wgpu surface。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wc_attach(window: usize, w: u32, h: u32) {
    if window != 0 {
        send(Message::Attach(window, w, h));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wc_resize(w: u32, h: u32) {
    send(Message::Resize(w, h));
}

#[unsafe(no_mangle)]
pub extern "C" fn wc_detach() {
    bridge::cancel();
    send(Message::Detach);
}

#[unsafe(no_mangle)]
pub extern "C" fn wc_frame() {
    send(Message::Frame);
}

#[unsafe(no_mangle)]
pub extern "C" fn wc_active(active: bool) {
    send(Message::Active(active));
}

#[unsafe(no_mangle)]
pub extern "C" fn wc_close() {
    send(Message::Close);
}

// ===================== 仅 OHOS 宿主逻辑 =====================

#[cfg(target_env = "ohos")]
unsafe extern "C" {
    fn wc_request_vsync();
}

/// 宿主 `Services`：文件/目录选择器走 ArkTS 系统选择器，回传沙箱路径（reply 的 name 字段）。
#[cfg(target_env = "ohos")]
fn services() -> Services {
    Services {
        pick_open: Some(Box::new(|purpose: &str, exts: &[&str]| {
            let req = serde_json::json!({ "purpose": purpose, "exts": exts.to_vec() }).to_string();
            pick_path("open", &req).map(PathBuf::from)
        })),
        pick_save: Some(Box::new(|purpose: &str, path: &std::path::Path| {
            let req = serde_json::json!({ "purpose": purpose, "name": path.to_string_lossy() }).to_string();
            pick_path("save", &req).map(PathBuf::from)
        })),
        pick_folder: Some(Box::new(|start: &std::path::Path| {
            let req = serde_json::json!({ "dir": start.to_string_lossy() }).to_string();
            pick_path("pickfolder", &req).map(PathBuf::from)
        })),
        // OHOS 系统选择器暂不支持多选（音频批量导入），返回 None 由上游走单文件路径。
        pick_open_many: None,
        // OHOS 宿主无独立退出钩子（进程由 ArkTS 生命周期管理），返回 None。
        at_exit: None,
    }
}

/// 单路径选择器：阻塞等 ArkTS 回包，返回 name（沙箱路径或 URI）；取消 / 空回 None。
#[cfg(target_env = "ohos")]
fn pick_path(kind: &str, text: &str) -> Option<String> {
    match bridge::request(kind, text, &[]) {
        Ok((name, _bytes)) if !name.is_empty() => Some(name),
        Ok((_name, _bytes)) => {
            log::warn!("[sc] pick {kind} empty name");
            None
        }
        Err(e) => {
            if e.to_ascii_lowercase().contains("cancel") {
                log::info!("[sc] pick {kind} cancelled");
            } else {
                log::warn!("[sc] pick {kind} failed: {e}");
                bridge::notify(0, "error", &e, &[]);
            }
            None
        }
    }
}

/// 把落沙箱的文件路径交给上游 `dialogs::open_path`（音频导入 / MIDI / 工程打开由上游按类型分流）。
/// 失败只记日志、不中断帧循环。
#[cfg(target_env = "ohos")]
fn open_into_app(app: &mut SoundApp, path: &str) {
    soundcraft_ui_egui::dialogs::open_path(app, std::path::Path::new(path));
}

/// 每帧驱动：pass 0 跑 `logic` + 关窗门控（对齐上游 `App::logic`），各 pass 跑 `ui`。
/// `SoundApp` 的 `logic`/`ui` 是固有方法，直接传 `&Context` / `&mut Ui`，不经 eframe::Frame。
#[cfg(target_env = "ohos")]
fn app_frame(app: &mut SoundApp, ctx: &egui::Context, raw: egui::RawInput) -> egui::FullOutput {
    ctx.run_ui(raw, |ui| {
        if ui.ctx().current_pass_index() == 0 {
            app.guarded(|a| a.logic(ctx));
            // 关窗门控（上游 apps/soundcraft App::logic 的同一套）：
            if app.quit_requested {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if ctx.input(|i| i.viewport().close_requested())
                && soundcraft_ui_egui::dialogs::ask_to_save(app, "app.quit", &serde_json::json!({}))
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        app.guarded(|a| a.ui(ui));
    })
}

#[cfg(target_env = "ohos")]
fn worker(config: Config, rx: mpsc::Receiver<Message>) {
    bridge::notify(0, "stage", "Rust worker entered", &[]);
    let ctx = egui::Context::default();
    let form = form_factor::Form::new(&config.device_type, config.width_vp);
    bridge::notify(
        0,
        "diagnostic",
        &format!("form factor {:?}, {:.0} vp, {:?}", form.device_type, form.width_vp, form.width_class),
        &[],
    );

    // 首开空工程；`Engine::default()` 自带空 session。文件打开走 `dialogs::open_path`。
    // 鸿蒙沙箱外路径 std::fs 写不了（DocumentViewPicker 只授予 URI 级权限）：选择器走
    // `Services`（ArkTS 系统选择器），沙箱内部文件（autosave / 预设 / 媒体缓存）仍走原生 std::fs。
    let engine = soundcraft_engine::Engine::default();
    let mut app = SoundApp::new(engine, None, services());
    app.set_system_fonts(false); // OHOS 无系统字体目录，用上游内嵌字体
    // 0.21.0 起上游自带本地化（localization + i18n/zh-Hans）：把界面默认设为简体中文，
    // 用户仍可在偏好「ui.language」里原生切换。
    app.ui.language = soundcraft_ui_egui::localization::Language::SimplifiedChinese;
    let base = PathBuf::from(config.files.clone());
    app.autosave_dir = Some(base.join("Autosave"));
    app.preset_dir = Some(base.join("Presets"));
    bridge::notify(0, "stage", "engine + app ready", &[]);

    let mut render = match render::Render::new(config.display_p3) {
        Ok(render) => render,
        Err(error) => {
            bridge::notify(0, "error", &error, &[]);
            return;
        }
    };
    let mut active = true;
    let mut visible = false;
    let mut deadline: Option<Instant> = None;
    let started = Instant::now();
    let mut events: Vec<egui::Event> = Vec::new();
    let mut input_state = input::State::default();
    let mut close = false;
    let mut exiting = false;
    // 软键盘是否已由宿主弹起：避免每帧重复通知，仅在 egui 文本焦点变化时切换。
    let mut ime_shown = false;

    ctx.set_request_repaint_callback(|info| send(Message::Wake(info.delay)));
    bridge::notify(0, "ready", "Native host initialized", &[]);

    loop {
        if exiting {
            break;
        }
        let wait = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        let message = match wait {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    deadline = None;
                    if active && visible && render.attached() {
                        unsafe { wc_request_vsync() };
                    }
                    continue;
                }
                Err(_) => break,
            },
            None => match rx.recv() {
                Ok(m) => m,
                Err(_) => break,
            },
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || -> Result<(), String> {
                match message {
                    Message::Attach(ptr, w, h) => {
                        visible = w > 0 && h > 0;
                        render.bind(render::Window(ptr), w, h)?;
                        bridge::resume();
                        deadline = Some(Instant::now());
                        // 重连后重置软键盘状态，下一帧按实际焦点重新评估显隐。
                        ime_shown = false;
                        bridge::notify(0, "ready", "Native egui / wgpu GLES", &[]);
                    }
                    Message::Resize(w, h) => {
                        visible = w > 0 && h > 0;
                        render.resize(w, h)?;
                        deadline = Some(Instant::now());
                    }
                    Message::Detach => {
                        visible = false;
                        deadline = None;
                        render.detach();
                        input_state.cancel(&mut events);
                        // 表面销毁时收起软键盘并重置状态，避免重连后状态错乱。
                        ime_shown = false;
                        bridge::notify(0, "ime", "hide", &[]);
                    }
                    Message::Active(value) => {
                        active = value;
                        if active {
                            bridge::resume();
                            deadline = Some(Instant::now());
                        } else {
                            deadline = None;
                            input_state.cancel(&mut events);
                        }
                    }
                    Message::Input(value) => {
                        if value.kind == "system_theme" {
                            let dark = value.text.eq_ignore_ascii_case("dark");
                            appearance::set_dark(dark);
                            deadline = Some(Instant::now());
                            return Ok(());
                        }
                        input_state.push(value, config.scale, &mut events);
                        deadline = Some(Instant::now());
                    }
                    Message::Open(name, data) => {
                        if let Ok(path) = write_temp_file(&config.files, &name, &data) {
                            open_into_app(&mut app, &path);
                        }
                        deadline = Some(Instant::now());
                    }
                    Message::Drop(name, data, _x, _y) => {
                        if let Ok(path) = write_temp_file(&config.files, &name, &data) {
                            open_into_app(&mut app, &path);
                        }
                        deadline = Some(Instant::now());
                    }
                    Message::DropFile(name, file, _x, _y) => {
                        match file_open::read(file) {
                            Ok(data) => {
                                if let Ok(path) = write_temp_file(&config.files, &name, &data) {
                                    open_into_app(&mut app, &path);
                                }
                            }
                            Err(e) => bridge::notify(0, "error", &e, &[]),
                        }
                        deadline = Some(Instant::now());
                    }
                    Message::Close => {
                        bridge::resume();
                        close = true;
                        deadline = Some(Instant::now());
                    }
                    Message::Wake(delay) => {
                        if active && visible {
                            if let Some(next) = Instant::now().checked_add(delay) {
                                deadline = Some(deadline.map_or(next, |d| d.min(next)));
                            }
                        }
                    }
                    Message::Frame => {
                        if !active || !visible {
                            return Ok(());
                        }
                        if !render.attached() {
                            return Ok(());
                        }
                        let size = egui::vec2(
                            render.width as f32 / config.scale,
                            render.height as f32 / config.scale,
                        );
                        let mut raw = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(size.x, size.y))),
                            time: Some(started.elapsed().as_secs_f64()),
                            events: std::mem::take(&mut events),
                            system_theme: appearance::current(),
                            ..Default::default()
                        };
                        let viewport = raw.viewports.entry(egui::ViewportId::ROOT).or_default();
                        viewport.native_pixels_per_point = Some(config.scale);
                        viewport.inner_rect = raw.screen_rect;
                        viewport.focused = Some(true);
                        // 关窗：本帧若注入了 Close，记录它用于门控判断。
                        let injected_close = close;
                        if close {
                            viewport.events.push(egui::ViewportEvent::Close);
                            close = false;
                        }
                        // 宿主缝：0.21.0 起 raw_input_hook 与 before_input 分两步（对齐 apps/soundcraft 宿主）。
                        app.raw_input_hook(&ctx, &mut raw);
                        app.before_input(&ctx);
                        let output = app_frame(&mut app, &ctx, raw);
                        for command in &output.platform_output.commands {
                            if let egui::OutputCommand::OpenUrl(url) = command {
                                bridge::notify(0, "url", &url.url, &[]);
                            }
                        }
                        // 软键盘随文本焦点自动弹起/收起：egui 在有文本字段获得焦点时把
                        // `platform_output.ime` 置为 Some，宿主据此显隐系统输入法键盘。
                        let ime_wanted = output.platform_output.ime.is_some();
                        if ime_wanted != ime_shown {
                            ime_shown = ime_wanted;
                            bridge::notify(0, "ime", if ime_wanted { "show" } else { "hide" }, &[]);
                        }
                        let mut commands = Vec::new();
                        let mut repaint_delay: Option<Duration> = None;
                        if let Some(v) = output.viewport_output.get(&egui::ViewportId::ROOT) {
                            commands.extend(v.commands.clone());
                            repaint_delay = Some(v.repaint_delay);
                        }
                        // 关窗门控：本帧注入了 Close 且未被 `CancelClose` 拦下（无脏工程），或
                        // 上游发 `Close`（用户已确认退出）→ 放行退出；否则继续正常绘制（对话框已弹出）。
                        if commands.contains(&egui::ViewportCommand::CancelClose) {
                            // 脏工程：「保存更改？」对话框已弹出，等用户选择。
                        } else if injected_close || commands.contains(&egui::ViewportCommand::Close) {
                            // 上游确认关闭：落盘 autosave、释放插件宿主，再通知宿主 terminateSelf()。
                            app.close_autosave();
                            soundcraft_engine::shutdown_plugin_hosts();
                            app.player = None;
                            bridge::notify(0, "close", "", &[]);
                            exiting = true;
                            return Ok(());
                        }
                        let painted = render.paint(&ctx, output)?;
                        if first_frame_marker(painted) {
                            bridge::notify(0, "first_frame", "Native UI presented", &[]);
                        }
                        // 按 egui 的 `repaint_delay` 排下一帧：时间线在动时它是 0（连续重绘），
                        // 静止时是一个很大的值或 MAX（等输入/vsync 唤醒），避免空转耗电。
                        if painted && active && visible && render.attached() {
                            deadline = match repaint_delay {
                                Some(delay) if delay.is_zero() => Some(Instant::now()),
                                Some(delay) if delay < Duration::from_secs(3600) => {
                                    Some(Instant::now() + delay)
                                }
                                _ => None,
                            };
                        }
                    }
                }
                Ok(())
            },
        ));
        let _ = result;
    }

    // 正常退出路径（Detach/断连）也要 flush autosave，确保恢复日志落盘。
    if !exiting {
        app.close_autosave();
    }
}

#[cfg(target_env = "ohos")]
#[allow(dead_code)]
fn first_frame_marker(painted: bool) -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FIRST: AtomicBool = AtomicBool::new(false);
    if painted && !FIRST.swap(true, Ordering::AcqRel) {
        true
    } else {
        false
    }
}

#[cfg(not(target_env = "ohos"))]
fn worker(_config: Config, _rx: mpsc::Receiver<Message>) {
    bridge::notify(0, "error", "Native host requires an OHOS target", &[]);
}
