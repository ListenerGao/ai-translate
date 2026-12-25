use super::*;
use crate::download;
use reqwest::Method;
use serde_json::{Value, json};

pub const GENERAL: isize = 40;
const GLOSSARY: isize = 42;
pub const MODELS: isize = 44;
pub const TARGET: isize = 45;
const SAVE: isize = 46;
const RELOAD: isize = 47;
const COPY_URL: isize = 48;
const COPY_KEY: isize = 49;
const LIST: isize = 50;
const DOWNLOAD: isize = 51;
const SWITCH: isize = 52;
const DELETE: isize = 53;
const STOP: isize = 54;
const KEY1: isize = 55;
const KEY2: isize = 56;
const LOCAL: isize = 57;
const INSTALL_CLI: isize = 58;
const LOGIN: isize = 59;
pub const LAST: isize = 59;
pub const RESTART: isize = 60;
const PAGES: [(&str, &str); 5] = [
    ("general", "通用"),
    ("shortcuts", "快捷键"),
    ("glossary", "术语表"),
    ("service", "服务"),
    ("models", "模型"),
];

pub struct Settings {
    window: Retained<NSWindow>,
    pages: Vec<Retained<NSView>>,
    status: Retained<NSTextField>,
    pub language: Retained<NSPopUpButton>,
    pub address: Retained<NSTextField>,
    login: Retained<NSButton>,
    pub service_status: Retained<NSTextField>,
    shortcuts: [Retained<NSButton>; 2],
    controller: objc2::rc::Weak<Controller>,
    recording: Option<(usize, Retained<AnyObject>)>,
    glossary: Editor,
    loaded: Option<String>,
    mirror: Retained<NSTextField>,
    local: Retained<NSPopUpButton>,
    remote: Retained<NSPopUpButton>,
    current: Retained<NSTextField>,
    models: Value,
    job: Job,
    operation: isize,
}

fn field(view: &NSView, value: &str, frame: NSRect) -> Retained<NSTextField> {
    let field = NSTextField::initWithFrame(view.mtm().alloc(), frame);
    field.setStringValue(&s(value));
    view.addSubview(&field);
    field
}

fn shortcut(event: &NSEvent) -> Option<system::Combo> {
    let flags = event.modifierFlags();
    let mut modifiers = 0;
    for (flag, mask) in [
        (NSEventModifierFlags::Control, 4096),
        (NSEventModifierFlags::Option, 2048),
        (NSEventModifierFlags::Shift, 512),
        (NSEventModifierFlags::Command, 256),
    ] {
        if flags.contains(flag) {
            modifiers |= mask;
        }
    }
    if modifiers & 0x1800 == 0 {
        return None;
    }
    let key = event
        .charactersIgnoringModifiers()?
        .to_string()
        .to_uppercase();
    if key.is_empty() || key.chars().any(char::is_control) {
        return None;
    }
    Some(system::Combo {
        key_code: event.keyCode().into(),
        modifiers,
        key,
    })
}

fn shortcut_title(combo: &system::Combo) -> String {
    let mut title = String::new();
    for (mask, ch) in [(4096, '⌃'), (2048, '⌥'), (512, '⇧'), (256, '⌘')] {
        if combo.modifiers & mask != 0 {
            title.push(ch);
        }
    }
    title.push_str(&combo.key);
    title
}

#[cfg(debug_assertions)]
pub fn check_shortcut() {
    let event = |flags| {
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,NSPoint::new(0.,0.),flags,0.,0,None,&s("D"),&s("d"),false,2
    ).unwrap()
    };
    let combo = shortcut(&event(
        NSEventModifierFlags::Option | NSEventModifierFlags::Shift,
    ))
    .unwrap();
    assert_eq!(shortcut_title(&combo), "⌥⇧D");
    assert_eq!(combo.key_code, 2);
    assert!(shortcut(&event(NSEventModifierFlags::Command)).is_none());
}

impl Settings {
    pub fn new(c: &Controller, defaults: Option<&NSUserDefaults>, target: isize) -> Self {
        let window = window(c.mtm(), "设置", 610., 380., false);
        let view = window.contentView().unwrap();
        let mut pages = Vec::new();
        for (index, (_, name)) in PAGES.iter().enumerate() {
            button(
                &view,
                c,
                name,
                GENERAL + index as isize,
                rect(18. + index as f64 * 114., 328., 110., 34.),
            );
            let page = NSView::initWithFrame(c.mtm().alloc(), rect(0., 56., 610., 260.));
            page.setHidden(index != 0);
            view.addSubview(&page);
            pages.push(page);
        }
        let status = label(&view, "", rect(22., 12., 565., 34.), 12.);
        status.setMaximumNumberOfLines(2);
        let general = &pages[0];
        label(general, "默认目标语言", rect(24., 203., 180., 26.), 15.);
        let language = language_popup(general, c, TARGET, rect(211., 201., 175., 32.), false);
        language.selectItemAtIndex(target - 1);
        let login = button(
            general,
            c,
            "登录时自动打开 AI Translate",
            LOGIN,
            rect(24., 150., 430., 26.),
        );
        login.setButtonType(NSButtonType::Switch);
        login.setEnabled(false);
        label(
            general,
            "关闭窗口后，可从菜单栏的「译」重新打开。",
            rect(24., 116., 556., 26.),
            13.,
        );
        button(general, c, "使用指南", GUIDE, rect(20., 20., 110., 32.));
        button(
            general,
            c,
            "关于 AI Translate",
            ABOUT,
            rect(136., 20., 154., 32.),
        );
        let keys = &pages[1];
        let shortcuts = std::array::from_fn(|i| {
            let y = 205. - i as f64 * 47.;
            label(
                keys,
                ["划词翻译", "打开翻译窗口"][i],
                rect(24., y, 180., 26.),
                15.,
            );
            let button = button(
                keys,
                c,
                if i == 0 { "⌥D" } else { "⌥A" },
                KEY1 + i as isize,
                rect(211., y - 2., 175., 32.),
            );
            button.setEnabled(defaults.is_some());
            button
        });
        label(
            keys,
            "划词取词需在系统设置 → 隐私与安全性 → 辅助功能中授权。",
            rect(24., 88., 570., 28.),
            13.,
        );
        let words = &pages[2];
        label(
            words,
            "每行一条「原文=译文」，以 # 开头的行是注释。",
            rect(22., 227., 562., 24.),
            13.,
        );
        let glossary = Editor::new(words, rect(22., 49., 566., 170.), true, 14.);
        button(words, c, "重新读取", RELOAD, rect(18., 4., 112., 34.));
        button(words, c, "保存术语表", SAVE, rect(468., 4., 120., 34.)).setEnabled(false);
        let service = &pages[3];
        let service_status = label(service, "本机翻译服务", rect(24., 203., 400., 25.), 13.);
        button(
            service,
            c,
            "重启服务…",
            RESTART,
            rect(432., 200., 145., 34.),
        );
        let address = label(service, "未连接", rect(24., 157., 380., 28.), 15.);
        button(
            service,
            c,
            "复制地址",
            COPY_URL,
            rect(432., 154., 145., 34.),
        );
        label(
            service,
            "浏览器插件连接本机服务时需要密钥。",
            rect(24., 104., 400., 25.),
            13.,
        );
        button(
            service,
            c,
            "复制密钥",
            COPY_KEY,
            rect(432., 100., 145., 34.),
        );
        label(
            service,
            "命令行入口  ·  ~/.local/bin/ait",
            rect(24., 52., 400., 25.),
            13.,
        );
        button(
            service,
            c,
            "安装命令行…",
            INSTALL_CLI,
            rect(432., 48., 145., 34.),
        )
        .setEnabled(defaults.is_some() && Host::cli_path().is_some());
        let model = &pages[4];
        let current = label(model, "本机模型", rect(22., 219., 560., 26.), 15.);
        let local = popup(model, c, LOCAL, rect(20., 168., 284., 32.));
        button(model, c, "切换", SWITCH, rect(313., 168., 114., 32.));
        button(model, c, "删除…", DELETE, rect(436., 168., 150., 32.));
        label(model, "下载地址", rect(22., 119., 95., 25.), 13.);
        let endpoint = defaults
            .and_then(|d| d.stringForKey(&s("modelEndpoint")))
            .map_or("https://huggingface.co".to_owned(), |v| v.to_string());
        let mirror = field(model, &endpoint, rect(119., 118., 310., 28.));
        button(model, c, "获取列表", LIST, rect(436., 115., 150., 32.));
        let remote = popup(model, c, LOCAL, rect(20., 66., 284., 32.));
        button(
            model,
            c,
            "下载 / 继续",
            DOWNLOAD,
            rect(313., 66., 114., 32.),
        );
        button(model, c, "暂停", STOP, rect(436., 66., 150., 32.)).setEnabled(false);
        label(
            model,
            "文件下载完毕后会校验 SHA-256。",
            rect(22., 17., 550., 25.),
            13.,
        );
        let settings = Self {
            window,
            pages,
            status,
            language,
            address,
            login,
            service_status,
            shortcuts,
            controller: objc2::rc::Weak::new(c),
            recording: None,
            glossary,
            loaded: None,
            mirror,
            local,
            remote,
            current,
            models: Value::Null,
            job: Job::default(),
            operation: 0,
        };
        settings.set_buttons();
        if defaults.is_some() {
            settings.refresh_login();
        }
        settings
    }

    fn refresh_login(&self) {
        let state = system::login_status();
        self.login.setEnabled(state.is_some());
        self.login.setState(if state == Some(1) {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        if state == Some(2) {
            self.message("请在系统设置 → 通用 → 登录项中允许 AI Translate。");
        }
    }

    fn message(&self, text: &str) {
        self.status.setStringValue(&s(text));
    }
    fn select(&self, page: isize) {
        for (index, view) in self.pages.iter().enumerate() {
            view.setHidden(index as isize + GENERAL != page);
        }
        if !self.job.running() {
            self.message("");
        }
    }

    pub fn preview(&mut self, page: &str) -> &NSWindow {
        let index = PAGES
            .iter()
            .position(|(id, _)| *id == page)
            .unwrap_or_default();
        self.select(GENERAL + index as isize);
        for shortcut in &self.shortcuts {
            shortcut.setEnabled(true);
        }
        self.address.setStringValue(&s("http://127.0.0.1:8790"));
        self.service_status
            .setStringValue(&s("Index-Translate-2B Q8_0 · 运行中"));
        self.glossary.set("open source=开源\nlocal model=本地模型");
        self.loaded = Some(self.glossary.get());
        self.update_models(
            json!({"current":"Q8_0","models":[{"quant":"Q8_0","size":2200000000u64}]}),
        );
        self.remote.addItemWithTitle(&s("Q4_K_M"));
        self.set_buttons();
        &self.window
    }
    pub fn register(&self, keys: &mut system::Hotkeys, defaults: &NSUserDefaults) {
        for (index, button) in self.shortcuts.iter().enumerate() {
            let Some(combo) = system::stored_combo(defaults, index) else {
                button.setTitle(&s("未设置"));
                continue;
            };
            button.setTitle(&s(&shortcut_title(&combo)));
            if !keys.register(index, &combo) {
                self.message("快捷键已被占用，请在设置中重新选择。");
            }
        }
    }

    pub fn show(&mut self, rt: &Runtime, host: Option<&Host>, page: isize) {
        self.select(page);
        show(&self.window);
        if !self.job.running() && (page == MODELS || page == GLOSSARY && self.loaded.is_none()) {
            self.action(page, rt, host, None);
        }
    }

    fn record(&mut self, index: usize, defaults: &NSUserDefaults) {
        self.cancel_recording(defaults);
        let controller = self.controller.clone();
        let monitor = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
            let mut consumed = false;
            if let Some(c) = controller.load() {
                c.with_ui(|ui| {
                    if let (Some(keys), Some(defaults)) = (&mut ui.hotkeys, &ui.defaults) {
                        consumed =
                            ui.settings
                                .record_key(unsafe { event.as_ref() }, keys, defaults);
                    }
                });
            }
            if consumed {
                std::ptr::null_mut()
            } else {
                event.as_ptr()
            }
        });
        if let Some(token) = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &monitor)
        } {
            self.recording = Some((index, token));
            self.shortcuts[index].setTitle(&s("请按快捷键…"));
            self.message("按 ⌃ 或 ⌥ 加按键，Delete 停用，Esc 取消。");
        }
    }

    fn cancel_recording(&mut self, defaults: &NSUserDefaults) {
        if let Some((index, token)) = self.recording.take() {
            unsafe {
                NSEvent::removeMonitor(&token);
            }
            let title = system::stored_combo(defaults, index)
                .as_ref()
                .map_or("未设置".to_owned(), shortcut_title);
            self.shortcuts[index].setTitle(&s(&title));
            self.message("");
        }
    }

    fn record_key(
        &mut self,
        event: &NSEvent,
        keys: &mut system::Hotkeys,
        defaults: &NSUserDefaults,
    ) -> bool {
        let Some((index, _)) = self.recording.as_ref() else {
            return false;
        };
        let index = *index;
        if event.window(self.window.mtm()).as_deref() != Some(&*self.window) {
            self.cancel_recording(defaults);
            return false;
        }
        if event.keyCode() == 53 {
            self.cancel_recording(defaults);
            return true;
        }
        if event.keyCode() == 51 {
            keys.clear(index);
            system::store_combo(defaults, index, None);
        } else {
            let Some(combo) = shortcut(event) else {
                self.message("请至少使用 ⌃ 或 ⌥。");
                return true;
            };
            let current = system::stored_combo(defaults, index);
            if current.as_ref().is_some_and(|existing| {
                existing.key_code == combo.key_code && existing.modifiers == combo.modifiers
            }) {
                self.cancel_recording(defaults);
                return true;
            }
            if !keys.register(index, &combo) {
                self.message("快捷键被占用，请另选组合。");
                return true;
            }
            system::store_combo(defaults, index, Some(&combo));
        }
        self.cancel_recording(defaults);
        self.message("快捷键已保存");
        true
    }

    fn update_models(&mut self, value: Value) {
        self.local.removeAllItems();
        for item in value["models"].as_array().into_iter().flatten() {
            if let Some(name) = item["quant"].as_str().filter(|q| download::valid_quant(q)) {
                self.local.addItemWithTitle(&s(name));
            }
        }
        let current = value["current"].as_str().unwrap_or("");
        self.local.selectItemWithTitle(&s(current));
        let message = if self.local.numberOfItems() == 0 {
            "尚未下载模型".into()
        } else {
            format!("当前模型  ·  {current}")
        };
        self.current.setStringValue(&s(&message));
        self.models = value;
        self.set_buttons();
    }

    fn enable(&self, tag: isize, enabled: bool) {
        if let Some(button) = self
            .window
            .contentView()
            .unwrap()
            .viewWithTag(tag)
            .and_then(|v| v.downcast::<NSButton>().ok())
        {
            button.setEnabled(enabled);
        }
    }

    fn set_buttons(&self) {
        let ready = !self.job.running();
        let selected = self.local.titleOfSelectedItem().map(|v| v.to_string());
        let other = selected.is_some() && selected.as_deref() != self.models["current"].as_str();
        self.enable(
            SWITCH,
            ready && other && !self.models["pinned"].as_bool().unwrap_or(false),
        );
        self.enable(DELETE, ready && other);
        self.enable(SAVE, ready && self.loaded.is_some());
        self.enable(RELOAD, ready);
        self.enable(LIST, ready);
        self.enable(DOWNLOAD, ready && self.remote.numberOfItems() > 0);
        self.enable(STOP, !ready && self.operation == DOWNLOAD);
    }

    pub fn action(
        &mut self,
        tag: isize,
        rt: &Runtime,
        host: Option<&Host>,
        defaults: Option<&NSUserDefaults>,
    ) {
        if let Some(defaults) = defaults {
            self.cancel_recording(defaults);
        }
        if (GENERAL..=MODELS).contains(&tag) {
            self.select(tag);
            if tag == GENERAL && defaults.is_some() {
                self.refresh_login();
            }
            if tag != MODELS && (tag != GLOSSARY || self.loaded.is_some()) {
                return;
            }
        }
        if tag == LOGIN && defaults.is_some() {
            let on = self.login.state() == NSControlStateValueOn;
            let alert = NSAlert::new(self.window.mtm());
            alert.setMessageText(&s(if on {
                "登录时自动打开 AI Translate？"
            } else {
                "停用自动打开？"
            }));
            alert.setInformativeText(&s("可在「设置 → 通用」中再次更改。"));
            alert.addButtonWithTitle(&s("取消"));
            alert.addButtonWithTitle(&s("确认"));
            if alert.runModal() == NSAlertSecondButtonReturn
                && let Err(e) = system::set_login(on)
            {
                self.message(&e);
            }
            self.refresh_login();
            return;
        }
        if tag == LOCAL {
            self.set_buttons();
            return;
        }
        if matches!(tag, KEY1 | KEY2) {
            if let Some(defaults) = defaults {
                self.record((tag - KEY1) as usize, defaults);
            }
            return;
        }
        if tag == STOP && self.operation == DOWNLOAD {
            self.job.cancel();
            self.message("下载已暂停，点击「下载 / 继续」恢复。");
            self.set_buttons();
            return;
        }
        if self.job.running() || tag == TARGET {
            return;
        }
        let Some(host) = host else {
            self.message("本机服务未连接");
            return;
        };
        let client = host.client.clone();
        let endpoint = self.mirror.stringValue().to_string();
        self.operation = tag;
        match tag {
            COPY_URL => {
                system::copy(&client.address);
                self.message("已复制服务地址");
                return;
            }
            COPY_KEY => {
                match client.key() {
                    Ok(key) => {
                        system::copy(&key);
                        self.message("已复制密钥");
                    }
                    Err(e) => self.message(&e),
                }
                return;
            }
            INSTALL_CLI => {
                if defaults.is_none() {
                    return;
                }
                let alert = NSAlert::new(self.window.mtm());
                alert.setMessageText(&s("安装命令行工具 ait？"));
                alert
                    .setInformativeText(&s("将在 ~/.local/bin/ait 创建启动脚本。已有入口会保留。"));
                alert.addButtonWithTitle(&s("取消"));
                alert.addButtonWithTitle(&s("安装"));
                if alert.runModal() == NSAlertSecondButtonReturn {
                    let target = std::env::home_dir().unwrap().join(".local/bin/ait");
                    self.message(
                        &host
                            .install_cli(&target)
                            .err()
                            .unwrap_or_else(|| "已安装命令行工具".into()),
                    );
                }
                return;
            }
            GLOSSARY | RELOAD => {
                if self
                    .loaded
                    .as_ref()
                    .is_some_and(|old| *old != self.glossary.get())
                {
                    self.message("术语表有未保存的修改，请先保存。");
                    return;
                }
                self.job.start(rt, |_| async move {
                    client.glossary().await.map(Event::Glossary)
                });
            }
            SAVE => {
                let text = self.glossary.get();
                self.glossary.text.setEditable(false);
                self.job.start(rt, |_| async move {
                    client.save_glossary(text).await?;
                    Ok(Event::Saved)
                });
            }
            MODELS => self.job.start(rt, |_| async move {
                client
                    .call(Method::GET, "/api/models", None)
                    .await
                    .map(Event::Models)
            }),
            LIST => {
                self.remote.removeAllItems();
                if let Some(d) = defaults {
                    unsafe {
                        d.setObject_forKey(Some(&s(&endpoint)), &s("modelEndpoint"));
                    }
                }
                self.job.start(rt, |_| async move {
                    download::list(&endpoint)
                        .await
                        .map(|list| Event::Models(Value::Array(list)))
                });
            }
            DOWNLOAD => {
                let Some(name) = self.remote.titleOfSelectedItem().map(|v| v.to_string()) else {
                    return;
                };
                self.job.start(rt, |tx| async move {
                    download::download(&endpoint, &runtime::home(), &name, tx).await?;
                    Ok(Event::Downloaded(name))
                });
            }
            SWITCH | DELETE => {
                let Some(name) = self.local.titleOfSelectedItem().map(|v| v.to_string()) else {
                    return;
                };
                if !download::valid_quant(&name) || self.models["current"] == name {
                    return;
                }
                if tag == DELETE {
                    let alert = NSAlert::new(self.window.mtm());
                    alert.setMessageText(&s(&format!("删除模型 {name}？")));
                    alert.setInformativeText(&s("删除后，需要重新下载才能使用这个版本。"));
                    alert.addButtonWithTitle(&s("取消"));
                    alert.addButtonWithTitle(&s("删除"));
                    if alert.runModal() != NSAlertSecondButtonReturn {
                        return;
                    }
                }
                self.job.start(rt, |_| async move {
                    if tag == SWITCH {
                        client
                            .call(
                                Method::PUT,
                                "/api/models/current",
                                Some(json!({"quant":name})),
                            )
                            .await
                    } else {
                        client
                            .call(Method::DELETE, &format!("/api/models/{name}"), None)
                            .await
                    }
                    .map(Event::Models)
                });
            }
            _ => return,
        }
        self.message("处理中…");
        self.set_buttons();
    }

    pub fn tick(&mut self, rt: &Runtime, host: Option<&Host>, defaults: Option<&NSUserDefaults>) {
        if self.recording.is_some()
            && !self.window.isKeyWindow()
            && let Some(defaults) = defaults
        {
            self.cancel_recording(defaults);
        }
        while let Some(event) = self.job.receive() {
            match event {
                Event::Glossary(value) => {
                    self.glossary.set(&value);
                    self.loaded = Some(value);
                    self.message("");
                }
                Event::Saved => {
                    self.loaded = Some(self.glossary.get());
                    self.message("术语表已保存");
                }
                Event::Models(value) if self.operation == LIST => {
                    for model in value.as_array().into_iter().flatten() {
                        if let Some(name) = model["quant"].as_str() {
                            self.remote.addItemWithTitle(&s(name));
                        }
                    }
                    self.message("选择一个版本下载");
                }
                Event::Models(value) => {
                    self.update_models(value);
                    self.message("");
                }
                Event::Downloaded(name) => {
                    self.action(MODELS, rt, host, None);
                    self.message(&format!("{name} 已下载"));
                }
                Event::DownloadProgress(done, total) => self.message(&format!(
                    "已下载 {:.1} / {:.1} MB",
                    done as f64 / 1e6,
                    total as f64 / 1e6
                )),
                Event::Failed(error) => self.message(&error),
                _ => {}
            }
            if !self.job.running() {
                self.glossary.text.setEditable(true);
                self.set_buttons();
            }
        }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        if let Some((_, token)) = self.recording.take() {
            unsafe {
                NSEvent::removeMonitor(&token);
            }
        }
    }
}
