#[cfg(debug_assertions)]
mod probe;
mod settings;
mod translation;
mod widgets;
use crate::{
    client::Event,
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
    NSRect, NSSize, NSString, NSTimer, NSURL, NSUserDefaults,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::{
    runtime::Runtime,
    sync::mpsc::{self, UnboundedReceiver, UnboundedSender},
    task::JoinHandle,
};
use translation::Pane;
use widgets::*;

fn s(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<Ui>>]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}
    unsafe impl NSApplicationDelegate for Controller {
        #[unsafe(method(applicationWillTerminate:))]
        fn terminate(&self,_:&NSNotification){
            self.ivars().borrow_mut().take();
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
        if let Ok(mut state) = self.ivars().try_borrow_mut()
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
    status: Retained<NSTextField>,
    menu_status: Option<Retained<NSMenuItem>>,
    status_job: Job,
    monitors: Vec<Retained<AnyObject>>,
    next_status: Instant,
    host: Option<Host>,
    rt: Runtime,
}

fn show(window: &NSWindow) {
    window.makeKeyAndOrderFront(None);
    NSApplication::sharedApplication(window.mtm()).activate();
}

fn info(c: &Controller, guide: bool) -> Retained<NSWindow> {
    let title = if guide {
        "欢迎使用 AI Translate"
    } else {
        "关于 AI Translate"
    };
    let window = window(c.mtm(), title, 470., 248., false);
    let view = window.contentView().unwrap();
    label(&view, title, rect(24., 189., 420., 36.), 22.);
    let lines = if guide {
        [
            "先在「设置 → 模型」中下载 Index-Translate-2B。",
            "在翻译窗口输入文字，或选择 Markdown 和 SRT 文件。",
            "在其他应用选中文字，按 ⌥D 翻译。首次使用需授权辅助功能。",
        ]
    } else {
        [
            "AI Translate  ·  0.2.4",
            "在本机使用 Index-Translate-2B 翻译文字和文件。",
            "翻译内容只在本机处理。",
        ]
    };
    for (i, line) in lines.iter().enumerate() {
        label(
            &view,
            line,
            rect(24., 149. - 30. * i as f64, 430., 22.),
            13.,
        );
    }
    if guide {
        button(
            &view,
            c,
            "选择模型",
            settings::MODELS,
            rect(302., 18., 140., 34.),
        );
    }
    window
}

fn menus(c: &Controller, app: &NSApplication) -> (Retained<NSStatusItem>, Retained<NSMenuItem>) {
    let mtm = c.mtm();
    let bar = NSStatusBar::systemStatusBar();
    let item = bar.statusItemWithLength(-1.);
    item.button(mtm).unwrap().setTitle(&s("译"));
    let menu = NSMenu::new(mtm);
    for (title, tag, key) in [
        ("打开翻译窗口", SHOW, ""),
        ("翻译文件…", FILE, ""),
        ("设置…", SETTINGS, ","),
        ("使用指南", GUIDE, ""),
        ("关于 AI Translate", ABOUT, ""),
        ("退出 AI Translate", QUIT, "q"),
    ] {
        menu_item(&menu, c, title, tag, key);
    }
    let service = unsafe {
        menu.addItemWithTitle_action_keyEquivalent(&s("正在连接本机服务…"), None, &s(""))
    };
    service.setEnabled(false);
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
            .map_or(1, |value| data::language_index(&value.to_string()).max(1));
        let main = Pane::new(c, false, target);
        let status = label(
            &main.window.contentView().unwrap(),
            "",
            rect(20., 12., 670., 22.),
            12.,
        );
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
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
            about: info(c, false),
            guide: info(c, true),
            defaults,
            hotkeys,
            speaker: None,
            status,
            menu_status: None,
            status_job: Job::default(),
            next_status: Instant::now(),
            host: None,
            rt: Runtime::new().unwrap(),
            monitors: Vec::new(),
        }
    }

    fn start(&mut self) {
        let saved = self
            .defaults
            .as_ref()
            .and_then(|d| u16::try_from(d.integerForKey(&s("aitdPort"))).ok());
        match self.rt.block_on(Host::start(saved)) {
            Ok(host) => {
                if let Some(d) = &self.defaults {
                    d.setInteger_forKey(host.port as isize, &s("aitdPort"));
                }
                self.settings
                    .address
                    .setStringValue(&s(&host.client.address));
                if self.defaults.is_some() {
                    let client = host.client.clone();
                    self.status_job.start(&self.rt, |_| async move {
                        client
                            .call(reqwest::Method::GET, "/api/models", None)
                            .await
                            .map(Event::Models)
                    });
                }
                self.host = Some(host);
                self.next_status = Instant::now();
            }
            Err(error) => self.set_status(&error),
        }
    }

    fn set_status(&self, text: &str) {
        self.status.setStringValue(&s(text));
        self.settings.service_status.setStringValue(&s(text));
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
            CLOSE => {
                if let Some(w) = self.app.keyWindow() {
                    w.close();
                }
            }
            settings::RESTART => self.restart(),
            settings::GENERAL..=settings::LAST => {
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
        if tag == settings::TARGET {
            self.main.action(translation::TARGET);
        }
        if matches!(
            tag,
            translation::TARGET | translation::SWAP | settings::TARGET
        ) {
            let index = if tag == settings::TARGET {
                self.settings.language.indexOfSelectedItem() + 1
            } else {
                self.main.target.indexOfSelectedItem() + 1
            };
            self.settings.language.selectItemAtIndex(index - 1);
            self.main.target.selectItemAtIndex(index - 1);
            if let Some(d) = &self.defaults {
                unsafe {
                    d.setObject_forKey(Some(&s(data::language(index))), &s("target"));
                }
            }
        }
    }

    fn restart(&mut self) {
        if self.host.as_ref().is_some_and(|host| !host.managed()) {
            self.set_status("当前服务由其他程序管理，请从原启动入口重启。");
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
        self.file.cancel();
        self.card.window.close();
        self.host.take();
        self.start();
        self.main.schedule(Duration::ZERO);
    }

    fn monitor_card(&mut self) {
        let mask =
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
        let global = block2::RcBlock::new(|_: std::ptr::NonNull<NSEvent>| {
            OUTSIDE_CLICK.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let local = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| {
            OUTSIDE_CLICK.store(true, std::sync::atomic::Ordering::Relaxed);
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
                    .setFrameOrigin(system::card_frame(self.app.mtm(), 420., 300.).origin);
                match system::capture() {
                    Ok(text) => self.card.input.set(&text),
                    Err(e) => self.card.message(&e),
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
        if let Some(event) = self.status_job.receive() {
            match event {
                Event::Models(models) if models["models"].as_array().is_some_and(Vec::is_empty) => {
                    show(&self.guide)
                }
                Event::Status(text) | Event::Failed(text) => self.set_status(&text),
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
            pane.preview(&text, has("--error"));
            if has("--selection") {
                pane.input.text.setSelectedRange(NSRange::new(0, 5));
                pane.tick(&self.rt, None);
            }
            self.status.setStringValue(&s(if has("--error") {
                "本机服务未连接"
            } else {
                "Index-Translate-2B Q8_0 · 运行中"
            }));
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
            super(Controller::alloc(mtm).set_ivars(RefCell::new(None))),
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
    let (_status, menu_status) = menus(&controller, &app);
    let mut ui = Ui::new(&controller, app.clone());
    ui.menu_status = Some(menu_status);
    ui.start();
    ui.show_main();
    *controller.ivars().borrow_mut() = Some(ui);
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
    app.run();
    timer.invalidate();
    controller.ivars().borrow_mut().take();
}
