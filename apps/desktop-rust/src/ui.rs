#[cfg(debug_assertions)]
mod probe;
mod settings;
mod translation;
mod widgets;
use crate::{
    client::{Aitd, Event},
    data,
    runtime::{self, Host},
    system,
};
use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::{
    MainThreadMarker, NSDictionary, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRange,
    NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer, NSURL, NSUserDefaults,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    runtime::Runtime,
    sync::{
        mpsc::{self, UnboundedReceiver, UnboundedSender},
        oneshot,
    },
    task::JoinHandle,
};
use translation::Pane;
use widgets::*;

fn s(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

#[derive(Clone)]
pub struct HostInfo {
    pub client: Aitd,
    pub port: u16,
    managed: bool,
}

impl HostInfo {
    fn from_host(host: &Host) -> Self {
        Self {
            client: host.client.clone(),
            port: host.port,
            managed: host.managed(),
        }
    }
    pub fn managed(&self) -> bool {
        self.managed
    }
    pub fn install_cli(&self, target: &Path) -> Result<(), String> {
        Host::install_cli_for_port(self.port, target)
    }
}

struct ControllerState {
    ui: RefCell<Option<Ui>>,
    host: Arc<Mutex<Option<Host>>>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ControllerState]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}
    unsafe impl NSApplicationDelegate for Controller {
        #[unsafe(method(applicationWillTerminate:))]
        fn terminate(&self,_:&NSNotification){
            // 先独立释放 Host（即使当前正在某个 .runModal() 弹窗内也能安全停服，杜绝 RefCell 双重借用崩溃）
            if let Ok(mut guard) = self.ivars().host.lock() {
                guard.take();
            }
            if let Ok(mut guard) = self.ivars().ui.try_borrow_mut() {
                guard.take();
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self,_:&NSApplication,_:bool)->bool{
            self.with_ui(|ui|ui.show_main());
            true
        }

        #[unsafe(method(application:openFile:))]
        fn open_file(&self,_:&NSApplication,path:&NSString)->bool{
            let mut opened=false;
            self.with_ui(|ui|{
                opened=ui.file.load(PathBuf::from(path.to_string()),ui.main.languages());
            });
            opened
        }
    }
    impl Controller {
        #[unsafe(method(action:))]
        fn action(&self,sender:&AnyObject){
            let tag:isize=unsafe{msg_send![sender,tag]};
            if tag==QUIT {
                NSApplication::sharedApplication(self.mtm()).terminate(None);
            }else{
                self.with_ui(|ui|ui.action(tag));
            }
        }

        #[unsafe(method(tick:))]
        fn tick(&self,_:&NSTimer){
            self.with_ui(Ui::tick);
        }
    }
);

impl Controller {
    fn with_ui(&self, action: impl FnOnce(&mut Ui)) {
        if let Ok(mut state) = self.ivars().ui.try_borrow_mut()
            && let Some(ui) = state.as_mut()
        {
            action(ui);
        }
    }
}

#[derive(Default)]
struct Job(Option<(JoinHandle<()>, UnboundedReceiver<Event>)>);

impl Job {
    fn start<F>(&mut self, rt: &Runtime, work: impl FnOnce(UnboundedSender<Event>) -> F)
    where
        F: std::future::Future<Output = Result<Event, String>> + Send + 'static,
    {
        self.cancel();
        let (tx, rx) = mpsc::unbounded_channel();
        let future = work(tx.clone());
        let task = rt.spawn(async move {
            let _ = tx.send(future.await.unwrap_or_else(Event::Failed));
        });
        self.0 = Some((task, rx));
    }

    fn cancel(&mut self) {
        if let Some((task, _)) = self.0.take() {
            task.abort();
        }
    }

    fn running(&self) -> bool {
        self.0.is_some()
    }

    fn receive(&mut self) -> Option<Event> {
        let (_, rx) = self.0.as_mut()?;
        match rx.try_recv() {
            Ok(event) => {
                if !matches!(
                    event,
                    Event::Row(..)
                        | Event::Progress(..)
                        | Event::File(..)
                        | Event::DownloadProgress(..)
                ) {
                    self.0 = None;
                }
                Some(event)
            }
            Err(mpsc::error::TryRecvError::Empty) => None,
            Err(mpsc::error::TryRecvError::Disconnected) => {
                self.0 = None;
                Some(Event::Failed("任务意外中断".into()))
            }
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

const SHOW: isize = 1;
const FILE: isize = 2;
const SETTINGS: isize = 3;
const ABOUT: isize = 4;
const QUIT: isize = 5;
const GUIDE: isize = 6;
const CLOSE: isize = 7;
const GUIDE_CLOSE: isize = 8;

struct Ui {
    app: Retained<NSApplication>,
    main: Pane,
    card: Pane,
    file: translation::FilePane,
    settings: settings::Settings,
    about: Retained<NSWindow>,
    guide: Retained<NSWindow>,
    defaults: Option<Retained<NSUserDefaults>>,
    hotkeys: Option<system::Hotkeys>,
    speaker: Option<system::Speaker>,
    menu_status: Option<Retained<NSMenuItem>>,
    status_job: Job,
    start_rx: Option<oneshot::Receiver<Result<Host, String>>>,
    monitors: Vec<Retained<AnyObject>>,
    next_status: Instant,
    host_slot: Arc<Mutex<Option<Host>>>,
    host: Option<HostInfo>,
    rt: Runtime,
}

impl Drop for Ui {
    fn drop(&mut self) {
        for monitor in self.monitors.drain(..) {
            unsafe {
                NSEvent::removeMonitor(&monitor);
            }
        }
    }
}

fn show(window: &NSWindow) {
    window.makeKeyAndOrderFront(None);
    NSApplication::sharedApplication(window.mtm()).activate();
}

/// 关于独立窗口（392×392，对齐设置内嵌关于页）
fn about_window(c: &Controller) -> Retained<NSWindow> {
    let window = window_unified(c.mtm(), "关于 AI Translate", 392., 392., false, true);
    let view = window.contentView().unwrap();
    let bg = box_view(
        &view,
        rect(0., 0., 392., 392.),
        0.,
        &settings_content_color(),
        None,
        0.,
    );
    settings::build_about_content(&bg.contentView().unwrap(), 392., 392.);
    window
}

/// 新手引导窗口（480×360，对齐 docs/images/desktop-onboarding.png）
fn guide_window(c: &Controller) -> Retained<NSWindow> {
    let (w, h) = (480., 360.);
    let window = window_unified(c.mtm(), "欢迎使用 AI Translate", w, h, false, true);
    let view = window.contentView().unwrap();
    let mtm = c.mtm();

    // 顶部品牌图标 + 标题 + 副标题
    let icon_img = app_icon_image(mtm);
    let icon = NSImageView::initWithFrame(mtm.alloc(), rect(24., h - 98., 56., 56.));
    icon.setImage(Some(&icon_img));
    icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    view.addSubview(&icon);

    label_styled(
        &view,
        "下载翻译模型",
        rect(94., h - 68., 350., 24.),
        18.,
        unsafe { NSFontWeightSemibold },
        &NSColor::labelColor(),
    );
    label_styled(
        &view,
        "本地模型离线翻译，内容不出本机",
        rect(94., h - 90., 350., 18.),
        12.,
        unsafe { NSFontWeightRegular },
        &NSColor::secondaryLabelColor(),
    );

    // 两段说明正文
    wrapping_label(
        &view,
        "第一次用要先下载一个模型：Index-Translate-2B 的 Q4_K_M 版本，约 1.31 GB。盲评和更大的 Q8_0 打平，翻得更快；以后可以在「设置 → 模型」里换。",
        rect(24., h - 184., w - 48., 66.),
        13.,
        &NSColor::labelColor(),
    );
    wrapping_label(
        &view,
        "下载走系统的网络设置（系统代理自动生效），下完校验文件；访问不了 Hugging Face 时，到「设置 → 模型」换镜像地址。",
        rect(24., h - 238., w - 48., 44.),
        12.,
        &NSColor::secondaryLabelColor(),
    );

    // 底部操作行：左下蓝字链接 + 右下「稍后」「下载」
    plain_button(
        &view,
        c,
        "在「设置 → 模型」里选别的版本",
        settings::MODELS,
        rect(24., 24., 210., 22.),
        12.,
        unsafe { NSFontWeightRegular },
        &brand_text_color(),
        NSTextAlignment::Left,
    );
    soft_button(
        &view,
        c,
        "稍后",
        GUIDE_CLOSE,
        rect(w - 178., 22., 70., 28.),
        false,
    );
    soft_button(
        &view,
        c,
        "下载",
        settings::MODELS,
        rect(w - 98., 22., 74., 28.),
        true,
    );
    window
}

fn menus(c: &Controller, app: &NSApplication) -> (Retained<NSStatusItem>, Retained<NSMenuItem>) {
    let mtm = c.mtm();
    let bar = NSStatusBar::systemStatusBar();
    let item = bar.statusItemWithLength(-1.);
    if let Some(btn) = item.button(mtm) {
        btn.setImage(Some(&translate_status_icon()));
    }
    let menu = NSMenu::new(mtm);
    let service = unsafe {
        menu.addItemWithTitle_action_keyEquivalent(&s("正在连接本机服务…"), None, &s(""))
    };
    service.setEnabled(false);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    for (title, tag, key) in [("打开翻译窗口", SHOW, ""), ("翻译文件…", FILE, "")] {
        menu_item(&menu, c, title, tag, key);
    }
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    for (title, tag, key) in [
        ("设置…", SETTINGS, ","),
        ("重启翻译服务", settings::RESTART, ""),
        ("使用指南", GUIDE, ""),
        ("关于 AI Translate", ABOUT, ""),
    ] {
        menu_item(&menu, c, title, tag, key);
    }
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu_item(&menu, c, "退出 AI Translate", QUIT, "q");
    item.setMenu(Some(&menu));

    let main = NSMenu::new(mtm);
    let root =
        unsafe { main.addItemWithTitle_action_keyEquivalent(&s("AI Translate"), None, &s("")) };
    let submenu = NSMenu::new(mtm);
    menu_item(&submenu, c, "关于 AI Translate", ABOUT, "");
    menu_item(&submenu, c, "设置…", SETTINGS, ",");
    menu_item(&submenu, c, "关闭窗口", CLOSE, "w");
    menu_item(&submenu, c, "退出 AI Translate", QUIT, "q");
    root.setSubmenu(Some(&submenu));
    let root = unsafe { main.addItemWithTitle_action_keyEquivalent(&s("编辑"), None, &s("")) };
    let edit = NSMenu::new(mtm);
    for (title, action, key) in [
        ("撤销", sel!(undo:), "z"),
        ("重做", sel!(redo:), "Z"),
        ("剪切", sel!(cut:), "x"),
        ("复制", sel!(copy:), "c"),
        ("粘贴", sel!(paste:), "v"),
        ("全选", sel!(selectAll:), "a"),
    ] {
        unsafe {
            edit.addItemWithTitle_action_keyEquivalent(&s(title), Some(action), &s(key));
        }
    }
    root.setSubmenu(Some(&edit));
    app.setMainMenu(Some(&main));
    (item, service)
}

impl Ui {
    fn new(c: &Controller, app: Retained<NSApplication>) -> Self {
        let defaults = (!runtime::isolated()).then(NSUserDefaults::standardUserDefaults);
        let target = defaults
            .as_ref()
            .and_then(|d| d.stringForKey(&s("target")))
            .map_or(0, |value| data::language_index(&value.to_string()));
        let main = Pane::new(c, false, target);
        let settings = settings::Settings::new(c, defaults.as_deref(), target);
        let mut hotkeys = defaults.as_ref().map(|_| system::Hotkeys::new());
        if let (Some(keys), Some(d)) = (&mut hotkeys, &defaults) {
            settings.register(keys, d);
        }
        main.window.makeFirstResponder(Some(&main.input.text));
        Self {
            app,
            main,
            card: Pane::new(c, true, target),
            file: translation::FilePane::new(c, defaults.as_deref()),
            settings,
            about: about_window(c),
            guide: guide_window(c),
            defaults,
            hotkeys,
            speaker: None,
            menu_status: None,
            status_job: Job::default(),
            start_rx: None,
            next_status: Instant::now(),
            host_slot: c.ivars().host.clone(),
            host: None,
            rt: Runtime::new().unwrap(),
            monitors: Vec::new(),
        }
    }

    fn apply_started(&mut self, result: Result<Host, String>) {
        match result {
            Ok(host) => {
                let info = HostInfo::from_host(&host);
                if let Some(d) = &self.defaults {
                    d.setInteger_forKey(info.port as isize, &s("aitdPort"));
                }
                self.settings
                    .address
                    .setStringValue(&s(&info.client.address));
                if self.defaults.is_some() {
                    let client = info.client.clone();
                    self.status_job.start(&self.rt, |_| async move {
                        client
                            .call(reqwest::Method::GET, "/api/models", None)
                            .await
                            .map(Event::Models)
                    });
                }
                if let Ok(mut guard) = self.host_slot.lock() {
                    *guard = Some(host);
                }
                self.host = Some(info);
                self.next_status = Instant::now();
                if !self.main.input.get().trim().is_empty() && self.main.output.get().is_empty() {
                    self.main.schedule(Duration::ZERO);
                }
            }
            Err(error) => self.set_error_status(&error),
        }
    }

    fn start(&mut self) {
        if self.start_rx.is_some() {
            return;
        }
        let saved = self
            .defaults
            .as_ref()
            .and_then(|d| u16::try_from(d.integerForKey(&s("aitdPort"))).ok());
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let _ = tx.send(Host::start(saved).await);
        });
        self.start_rx = Some(rx);
    }

    #[cfg(debug_assertions)]
    fn start_blocking(&mut self) {
        let saved = self
            .defaults
            .as_ref()
            .and_then(|d| u16::try_from(d.integerForKey(&s("aitdPort"))).ok());
        let result = self.rt.block_on(Host::start(saved));
        self.apply_started(result);
    }

    fn set_error_status(&self, text: &str) {
        self.settings.set_service_error(text);
        if let Some(item) = &self.menu_status {
            item.setTitle(&s(text));
        }
    }

    fn show_main(&self) {
        show(&self.main.window);
        self.main
            .window
            .makeFirstResponder(Some(&self.main.input.text));
    }

    fn action(&mut self, tag: isize) {
        match tag {
            SHOW => self.show_main(),
            FILE => self.file.open(self.main.languages()),
            SETTINGS => self
                .settings
                .show(&self.rt, self.host.as_ref(), settings::GENERAL),
            ABOUT => show(&self.about),
            GUIDE => show(&self.guide),
            GUIDE_CLOSE => self.guide.close(),
            CLOSE => {
                if let Some(w) = self.app.keyWindow() {
                    w.close();
                }
            }
            settings::RESTART => self.restart(),
            settings::REFRESH_SERVICE => {
                if self.host.is_none() {
                    self.start();
                } else {
                    self.next_status = Instant::now();
                }
            }
            settings::MODELS if self.guide.isVisible() => {
                self.guide.close();
                self.settings
                    .show(&self.rt, self.host.as_ref(), settings::MODELS);
            }
            settings::RESET_KEY1 | settings::RESET_KEY2 => {
                if let (Some(keys), Some(defaults)) = (&mut self.hotkeys, &self.defaults) {
                    self.settings.handle_reset(tag, keys, defaults);
                }
            }
            settings::GENERAL..=settings::LAST
            | settings::MODEL_ROW_START..=settings::MODEL_ROW_END => {
                self.settings
                    .action(tag, &self.rt, self.host.as_ref(), self.defaults.as_deref())
            }
            translation::FILE_ACTION..=translation::FILE_LAST => {
                self.file
                    .action(tag, &self.rt, self.host.as_ref(), self.defaults.as_deref())
            }
            translation::CARD_ACTION..=translation::CARD_LAST => {
                if tag == translation::SPEAK {
                    let speaker = self.speaker.get_or_insert_with(system::Speaker::new);
                    if let Err(e) = speaker.toggle(&self.card.input.get()) {
                        self.card.message(&e);
                    }
                } else {
                    self.card.action(tag);
                }
            }
            _ => self.main.action(tag),
        }
        // 目标语言只有设置页改动才写回默认值（对齐 2026-11-09 决策）；翻译窗口内切换仅临时生效
        if tag == settings::TARGET {
            let index = self.settings.language.indexOfSelectedItem();
            self.main.target.selectItemAtIndex(index);
            if let Some(d) = &self.defaults {
                unsafe {
                    d.setObject_forKey(Some(&s(data::language(index))), &s("target"));
                }
            }
            self.main.action(translation::TARGET);
        }
    }

    fn restart(&mut self) {
        if self.host.as_ref().is_some_and(|host| !host.managed()) {
            self.set_error_status("当前服务由其他程序管理，请从原启动入口重启。");
            return;
        }
        let alert = NSAlert::new(self.app.mtm());
        alert.setMessageText(&s("重启本机翻译服务？"));
        alert.setInformativeText(&s("当前翻译会中断，重启后可重新翻译。"));
        alert.addButtonWithTitle(&s("取消"));
        alert.addButtonWithTitle(&s("重启"));
        if alert.runModal() != NSAlertSecondButtonReturn {
            return;
        }
        self.status_job.cancel();
        self.start_rx = None;
        self.file.cancel();
        self.card.window.close();
        self.host = None;
        if let Ok(mut guard) = self.host_slot.lock() {
            guard.take();
        }
        self.main.clear_memo();
        self.card.clear_memo();
        self.start();
        self.main.schedule(Duration::ZERO);
    }

    fn monitor_card(&mut self) {
        let mask =
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
        let global = block2::RcBlock::new(|_: std::ptr::NonNull<NSEvent>| {
            OUTSIDE_CLICK.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let card_win_num = self.card.window.windowNumber();
        let card_win = self.card.window.clone();
        let local = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
            let ev = unsafe { event.as_ref() };
            // 点击落在划词卡片窗口内或其弹窗菜单内时不视为外部点击，避免选语言/点按钮后误关
            let in_card_window = ev.windowNumber() == card_win_num;
            let in_card_rect =
                objc2_foundation::NSPointInRect(NSEvent::mouseLocation(), card_win.frame());
            if !in_card_window && !in_card_rect {
                OUTSIDE_CLICK.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            event.as_ptr()
        });
        self.monitors
            .extend(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
                mask, &global,
            ));
        self.monitors
            .extend(unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) });
    }

    fn tick(&mut self) {
        if let Some(rx) = &mut self.start_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.start_rx = None;
                    self.apply_started(result);
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.start_rx = None;
                    self.set_error_status("本机服务启动异常");
                }
            }
        }
        if OUTSIDE_CLICK.swap(false, std::sync::atomic::Ordering::Relaxed)
            && !self.card.pinned
            && self.card.window.isVisible()
            && !objc2_foundation::NSPointInRect(NSEvent::mouseLocation(), self.card.window.frame())
        {
            self.card.window.close();
        }
        match system::Hotkeys::take() {
            1 => {
                if let Some(speaker) = &self.speaker {
                    speaker.stop();
                }
                self.card.clear();
                self.card
                    .target
                    .selectItemAtIndex(self.main.target.indexOfSelectedItem());
                self.card
                    .window
                    .setFrameOrigin(system::card_frame(self.app.mtm(), 420., 312.).origin);
                match system::capture() {
                    Ok(text) => self.card.input.set(&text),
                    Err(e) => self.card.set_card_error(&e),
                }
                self.card.window.orderFrontRegardless();
                if self.monitors.is_empty() {
                    self.monitor_card();
                }
            }
            3 => self.show_main(),
            _ => {}
        }
        self.main.tick(&self.rt, self.host.as_ref());
        if self.card.window.isVisible() {
            self.card.tick(&self.rt, self.host.as_ref());
        } else if !self.monitors.is_empty() {
            for monitor in self.monitors.drain(..) {
                unsafe {
                    NSEvent::removeMonitor(&monitor);
                }
            }
            self.card.clear();
            if let Some(speaker) = &self.speaker {
                speaker.stop();
            }
        }
        self.file.tick();
        self.settings
            .tick(&self.rt, self.host.as_ref(), self.defaults.as_deref());
        if self.settings.take_cache_invalidation() {
            self.main.clear_memo();
            self.card.clear_memo();
        }
        if let Some(event) = self.status_job.receive() {
            match event {
                Event::Models(models) if models["models"].as_array().is_some_and(Vec::is_empty) => {
                    show(&self.guide)
                }
                Event::Status(value) => {
                    self.settings.update_service_status(&value);
                    if let Some(item) = &self.menu_status {
                        item.setTitle(&s(&Aitd::format_status(&value)));
                    }
                }
                Event::Failed(text) => self.set_error_status(&text),
                _ => {}
            }
        }
        if Instant::now() >= self.next_status && !self.status_job.running() {
            self.next_status = Instant::now() + Duration::from_secs(4);
            if let Some(host) = &self.host {
                let client = host.client.clone();
                self.status_job.start(&self.rt, |_| async move {
                    client.status().await.map(Event::Status)
                });
            }
        }
    }

    fn screenshot(&mut self, args: &[String], path: &Path) -> Result<(), String> {
        let has = |flag: &str| args.iter().any(|arg| arg == flag);
        let value = |flag: &str| {
            args.windows(2)
                .find(|pair| pair[0] == flag)
                .map(|p| p[1].as_str())
        };
        if has("--dark") {
            self.app.setAppearance(
                NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref(),
            );
        }
        let window = if let Some(page) = value("--settings") {
            self.settings.preview(page)
        } else if has("--about") {
            &self.about
        } else if has("--guide") {
            &self.guide
        } else if has("--file") {
            self.file.preview()
        } else {
            let pane = if has("--card") {
                &mut self.card
            } else {
                &mut self.main
            };
            let text = if let Some(path) = value("--translate-text") {
                std::fs::read_to_string(path).map_err(|_| "读不了预览文件")?
            } else {
                "A small step forward.\n\nThe first light of morning fell across the river.".into()
            };
            let output = if let Some(path) = value("--preview-output") {
                Some(std::fs::read_to_string(path).map_err(|_| "读不了预览译文文件")?)
            } else {
                None
            };
            pane.preview_with_output(&text, output.as_deref(), has("--error"));
            if has("--selection") {
                pane.input.text.setSelectedRange(NSRange::new(0, 5));
                pane.tick(&self.rt, None);
            }
            &pane.window
        };
        snapshot(window, path)
    }
}

static OUTSIDE_CLICK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn run() {
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    let args = std::env::args().collect::<Vec<_>>();
    let preview = args.windows(2).find(|p| p[0] == "--snapshot");
    if args.iter().any(|arg| arg == "--check-service") {
        if let Err(e) = runtime::check_service() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let controller: Retained<Controller> = unsafe {
        msg_send![
            super(Controller::alloc(mtm).set_ivars(ControllerState {
                ui: RefCell::new(None),
                host: Arc::new(Mutex::new(None)),
            })),
            init
        ]
    };
    #[cfg(debug_assertions)]
    if args.iter().any(|a| a == "--probe") {
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        app.finishLaunching();
        probe::check(&controller, app);
        return;
    }
    if let Some(pair) = preview {
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        app.finishLaunching();
        let mut ui = Ui::new(&controller, app);
        if let Err(e) = ui.screenshot(&args, Path::new(&pair[1])) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    if !runtime::isolated() && system::is_translocated() {
        app.activate();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&s("先把 AI Translate 拖进「应用程序」文件夹"));
        alert.setInformativeText(&s(
            "从「下载」等位置直接打开时，系统会把 App 放到一个临时位置运行，下次就找不到了。请在访达里把 AI Translate 拖进「应用程序」，再从那里打开。",
        ));
        alert.addButtonWithTitle(&s("好"));
        alert.runModal();
        return;
    }
    let (_status, menu_status) = menus(&controller, &app);
    let mut ui = Ui::new(&controller, app.clone());
    ui.menu_status = Some(menu_status);
    ui.start();
    ui.show_main();
    *controller.ivars().ui.borrow_mut() = Some(ui);
    app.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    let timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            0.05,
            &controller,
            sel!(tick:),
            None,
            true,
        )
    };
    unsafe {
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
    app.run();
    timer.invalidate();
    if let Ok(mut guard) = controller.ivars().host.lock() {
        guard.take();
    }
    if let Ok(mut guard) = controller.ivars().ui.try_borrow_mut() {
        guard.take();
    }
}
