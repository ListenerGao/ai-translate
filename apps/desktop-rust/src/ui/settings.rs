use super::*;
use crate::download;
use objc2_app_kit::NSAutoresizingMaskOptions as Mask;
use reqwest::Method;
use serde_json::{Value, json};

pub const GENERAL: isize = 40;
const GLOSSARY: isize = 42;
pub const MODELS: isize = 44;
pub const ABOUT_PAGE: isize = 45;
pub const TARGET: isize = 46;
const SAVE: isize = 47;
const RELOAD: isize = 48;
const COPY_URL: isize = 49;
const COPY_KEY: isize = 50;
const LIST: isize = 51;
const DOWNLOAD: isize = 52;
const SWITCH: isize = 53;
const DELETE: isize = 54;
const STOP: isize = 55;
const KEY1: isize = 56;
const KEY2: isize = 57;
const RESET_KEY1: isize = 58;
const RESET_KEY2: isize = 59;
const LOCAL: isize = 60;
const INSTALL_CLI: isize = 61;
const LOGIN: isize = 62;
const OPEN_AX: isize = 63;
pub const REFRESH_SERVICE: isize = 64;
pub const LAST: isize = 64;
pub const RESTART: isize = 65;

const PAGES: [(&str, &str, &str); 6] = [
    ("general", "通用", "gearshape"),
    ("shortcuts", "快捷键", "command"),
    ("glossary", "术语表", "character.book.closed"),
    ("service", "翻译服务", "server.rack"),
    ("models", "模型", "cube"),
    ("about", "关于", "info.circle"),
];

struct NavRow {
    bg: Retained<NSBox>,
    icon: Retained<NSImageView>,
    title: Retained<NSTextField>,
}

pub struct Settings {
    window: Retained<NSWindow>,
    nav: Vec<NavRow>,
    pages: Vec<Retained<NSView>>,
    status: Retained<NSTextField>,
    pub language: Retained<NSPopUpButton>,
    pub address: Retained<NSTextField>,
    login: Retained<NSSwitch>,
    login_caption: Retained<NSTextField>,
    service_dot: Retained<NSBox>,
    pub service_status: Retained<NSTextField>,
    service_model: Retained<NSTextField>,
    service_version: Retained<NSTextField>,
    service_cache: Retained<NSTextField>,
    shortcuts: [Retained<NSButton>; 2],
    shortcut_boxes: [Retained<NSBox>; 2],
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

fn input_field(view: &NSView, value: &str, frame: NSRect) -> Retained<NSTextField> {
    let field = NSTextField::initWithFrame(view.mtm().alloc(), frame);
    field.setStringValue(&s(value));
    field.setFont(Some(&NSFont::systemFontOfSize(13.)));
    view.addSubview(&field);
    field
}

fn section_title(view: &NSView, title: &str, y: f64, width: f64) {
    label_styled(
        view,
        title,
        rect(40., y, width, 22.),
        15.,
        unsafe { NSFontWeightSemibold },
        &NSColor::labelColor(),
    );
    divider(view, rect(40., y - 10., width, 1.));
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
    pub fn new(c: &Controller, defaults: Option<&NSUserDefaults>, language: isize) -> Self {
        // 对齐 docs/images/desktop-service.png：760×560，左侧 168pt 导航栏 + 右侧 592pt 内容区
        let (w, h) = (760., 560.);
        let sidebar_w = 168.;
        let content_w = w - sidebar_w;
        let inner_w = content_w - 80.;
        let window = window_unified(c.mtm(), "AI Translate 设置", w, h, false, true);
        let view = window.contentView().unwrap();
        let mtm = c.mtm();

        // 左侧边栏
        let sidebar = box_view(
            &view,
            rect(0., 0., sidebar_w, h),
            0.,
            &settings_sidebar_color(),
            None,
            0.,
        );
        let sbv = sidebar.contentView().unwrap();

        // 右侧内容底
        let content_bg = box_view(
            &view,
            rect(sidebar_w, 0., content_w, h),
            0.,
            &settings_content_color(),
            None,
            0.,
        );
        let cbv = content_bg.contentView().unwrap();

        let mut nav = Vec::new();
        let mut pages = Vec::new();
        for (index, (_, title, symbol)) in PAGES.iter().enumerate() {
            let y = h - 44. - 40. * (index as f64 + 1.);
            let row_bg = box_view(
                &sbv,
                rect(0., y, sidebar_w, 40.),
                0.,
                &NSColor::clearColor(),
                None,
                0.,
            );
            let rv = row_bg.contentView().unwrap();
            let icon = icon_view(
                &rv,
                symbol,
                15.,
                unsafe { NSFontWeightRegular },
                &NSColor::labelColor(),
                rect(20., 11., 20., 18.),
            );
            let lbl = label_styled(
                &rv,
                title,
                rect(50., 11., 104., 18.),
                14.,
                unsafe { NSFontWeightRegular },
                &NSColor::labelColor(),
            );
            // 透明点击按钮铺满整行
            let hit = unsafe {
                NSButton::buttonWithTitle_target_action(&s(""), Some(c), Some(sel!(action:)), mtm)
            };
            hit.setBordered(false);
            hit.setTag(GENERAL + index as isize);
            hit.setFrame(rect(0., 0., sidebar_w, 40.));
            rv.addSubview(&hit);
            nav.push(NavRow {
                bg: row_bg,
                icon,
                title: lbl,
            });

            let page = NSView::initWithFrame(mtm.alloc(), rect(0., 0., content_w, h));
            page.setHidden(index != 0);
            cbv.addSubview(&page);
            pages.push(page);
        }

        // 底部全局状态提示条（位于右侧内容区左下角）
        let status = label_styled(
            &cbv,
            "",
            rect(40., 14., inner_w, 18.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );

        // =====================================================================
        // 页 0：通用
        // =====================================================================
        let general = &pages[0];
        section_title(general, "翻译", h - 72., inner_w);
        label_styled(
            general,
            "默认翻译成",
            rect(40., h - 114., 220., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        wrapping_label(
            general,
            "翻译窗口和划词翻译默认使用该语言；在窗口、卡片里临时换的不改这里",
            rect(40., h - 150., 360., 32.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        let (_, language_popup) = pill_language_popup(
            general,
            c,
            TARGET,
            rect(content_w - 140., h - 122., 100., 28.),
            false,
        );
        language_popup.selectItemAtIndex(language - 1);

        section_title(general, "启动", h - 208., inner_w);
        label_styled(
            general,
            "登录时自动打开 AI Translate",
            rect(40., h - 252., 300., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let login_caption = wrapping_label(
            general,
            "",
            rect(40., h - 284., 380., 28.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        let login = NSSwitch::initWithFrame(mtm.alloc(), rect(content_w - 78., h - 254., 38., 22.));
        unsafe {
            login.setTarget(Some(c));
            login.setAction(Some(sel!(action:)));
        }
        login.setTag(LOGIN);
        login.setEnabled(false);
        general.addSubview(&login);

        section_title(general, "命令行", h - 336., inner_w);
        label_styled(
            general,
            "命令行工具 ait",
            rect(40., h - 378., 220., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        wrapping_label(
            general,
            "在终端中使用 ait 翻译文本、Markdown 和字幕；安装到 ~/.local/bin/ait，直接使用 App 自带的运行环境",
            rect(40., h - 418., 390., 36.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        let (_, cli_btn) = soft_button(
            general,
            c,
            "安装",
            INSTALL_CLI,
            rect(content_w - 114., h - 388., 74., 28.),
            false,
        );
        cli_btn.setEnabled(defaults.is_some() && Host::cli_path().is_some());

        // =====================================================================
        // 页 1：快捷键
        // =====================================================================
        let shortcuts_page = &pages[1];
        section_title(shortcuts_page, "全局快捷键", h - 72., inner_w);
        let mut s_btns = Vec::new();
        let mut s_boxes = Vec::new();
        for (i, (title, fallback, tag, reset_tag)) in [
            ("划词翻译", "⌥D", KEY1, RESET_KEY1),
            ("打开翻译窗口", "⌥A", KEY2, RESET_KEY2),
        ]
        .into_iter()
        .enumerate()
        {
            let row_y = h - 122. - 54. * i as f64;
            if i > 0 {
                divider(shortcuts_page, rect(40., row_y + 38., inner_w, 1.));
            }
            label_styled(
                shortcuts_page,
                title,
                rect(40., row_y + 4., 200., 20.),
                14.,
                unsafe { NSFontWeightRegular },
                &NSColor::labelColor(),
            );
            let (sbox, sbtn) = soft_button(
                shortcuts_page,
                c,
                fallback,
                tag,
                rect(content_w - 246., row_y, 112., 28.),
                false,
            );
            sbtn.setEnabled(defaults.is_some());
            let (_, rbtn) = soft_button(
                shortcuts_page,
                c,
                "恢复默认",
                reset_tag,
                rect(content_w - 124., row_y, 84., 28.),
                false,
            );
            rbtn.setEnabled(defaults.is_some());
            s_boxes.push(sbox);
            s_btns.push(sbtn);
        }
        wrapping_label(
            shortcuts_page,
            "点组合键后按下新的组合键，按 Esc 取消，按 Delete 清空。需包含 ⌃ 或 ⌥。",
            rect(40., h - 224., inner_w, 30.),
            12.,
            &NSColor::secondaryLabelColor(),
        );

        section_title(shortcuts_page, "权限", h - 278., inner_w);
        label_styled(
            shortcuts_page,
            "辅助功能",
            rect(40., h - 320., 160., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        wrapping_label(
            shortcuts_page,
            "划词翻译需读取其他 App 中选中的文字，仅在按下快捷键时读取一次，且只传给本机翻译服务，不记录。打开翻译窗口不需要此权限。",
            rect(40., h - 374., 360., 48.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        if system::trusted() {
            icon_view(
                shortcuts_page,
                "checkmark.circle.fill",
                14.,
                unsafe { NSFontWeightRegular },
                &NSColor::systemGreenColor(),
                rect(content_w - 102., h - 318., 16., 16.),
            );
            label_styled(
                shortcuts_page,
                "已打开",
                rect(content_w - 82., h - 320., 50., 18.),
                13.,
                unsafe { NSFontWeightRegular },
                &NSColor::systemGreenColor(),
            );
        } else {
            soft_button(
                shortcuts_page,
                c,
                "打开系统设置",
                OPEN_AX,
                rect(content_w - 146., h - 326., 106., 28.),
                true,
            );
        }

        // =====================================================================
        // 页 2：术语表
        // =====================================================================
        let glossary_page = &pages[2];
        section_title(glossary_page, "我的术语", h - 72., inner_w);
        let ed_box = box_view(
            glossary_page,
            rect(40., h - 280., inner_w, 186.),
            8.,
            &card_bg_color(),
            Some(&card_border_color()),
            1.,
        );
        let glossary = Editor::new(
            &ed_box.contentView().unwrap(),
            rect(4., 4., inner_w - 8., 178.),
            true,
            13.,
            3.,
            NSColor::labelColor(),
        );
        glossary
            .scroll
            .setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);
        soft_button(
            glossary_page,
            c,
            "重新读取",
            RELOAD,
            rect(content_w - 208., h - 320., 84., 28.),
            false,
        );
        soft_button(
            glossary_page,
            c,
            "保存",
            SAVE,
            rect(content_w - 114., h - 320., 74., 28.),
            true,
        );
        wrapping_label(
            glossary_page,
            "每行一条「原文=译文」，以 # 开头的行是注释。术语表保存在本机 aitd 中，插件、命令行和桌面应用共用。",
            rect(40., h - 366., inner_w, 34.),
            12.,
            &NSColor::secondaryLabelColor(),
        );

        section_title(glossary_page, "内置术语", h - 414., inner_w);
        wrapping_label(
            glossary_page,
            "mockup=设计稿  ·  single source of truth=单一事实来源\nsequence transduction=序列转导  ·  under the hood=底层\n始终生效；若自定义了相同的原文，以你的设置为准。",
            rect(40., h - 492., inner_w, 60.),
            12.,
            &NSColor::secondaryLabelColor(),
        );

        // =====================================================================
        // 页 3：翻译服务（精确对齐 docs/images/desktop-service.png）
        // =====================================================================
        let service = &pages[3];
        section_title(service, "本机翻译服务 aitd", h - 72., inner_w);

        // 行 1：状态
        label_styled(
            service,
            "状态",
            rect(40., h - 116., 120., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let service_dot = status_dot(
            service,
            content_w - 104.,
            h - 110.,
            8.,
            &NSColor::systemGreenColor(),
        );
        let service_status = label_styled(
            service,
            "检查中…",
            rect(content_w - 92., h - 116., 52., 20.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        service_status.setAlignment(NSTextAlignment::Right);
        divider(service, rect(40., h - 132., inner_w, 1.));

        // 行 2：模型
        label_styled(
            service,
            "模型",
            rect(40., h - 166., 120., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let service_model = label_styled(
            service,
            "Index-Translate-2B",
            rect(200., h - 166., content_w - 240., 20.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        service_model.setAlignment(NSTextAlignment::Right);
        service_model.setSelectable(true);
        divider(service, rect(40., h - 182., inner_w, 1.));

        // 行 3：版本
        label_styled(
            service,
            "版本",
            rect(40., h - 216., 120., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let service_version = label_styled(
            service,
            "aitd 0.2.4",
            rect(200., h - 216., content_w - 240., 20.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        service_version.setAlignment(NSTextAlignment::Right);
        service_version.setSelectable(true);
        divider(service, rect(40., h - 232., inner_w, 1.));

        // 行 4：缓存和队列
        label_styled(
            service,
            "缓存和队列",
            rect(40., h - 266., 120., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let service_cache = label_styled(
            service,
            "缓存 0 条 · 排队 0，进行中 0",
            rect(180., h - 266., content_w - 220., 20.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        service_cache.setAlignment(NSTextAlignment::Right);
        divider(service, rect(40., h - 282., inner_w, 1.));

        // 按钮行：刷新 + 重启翻译服务
        soft_button(
            service,
            c,
            "刷新",
            REFRESH_SERVICE,
            rect(content_w - 224., h - 322., 64., 28.),
            false,
        );
        soft_button(
            service,
            c,
            "重启翻译服务",
            RESTART,
            rect(content_w - 150., h - 322., 110., 28.),
            false,
        );

        // 分组 2：Chrome 插件连接
        section_title(service, "Chrome 插件连接", h - 374., inner_w);
        label_styled(
            service,
            "本机翻译服务地址",
            rect(40., h - 418., 160., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let address = label_styled(
            service,
            "http://127.0.0.1:8790",
            rect(200., h - 418., content_w - 340., 20.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        address.setAlignment(NSTextAlignment::Right);
        address.setSelectable(true);
        soft_button(
            service,
            c,
            "复制地址",
            COPY_URL,
            rect(content_w - 128., h - 422., 88., 28.),
            false,
        );
        divider(service, rect(40., h - 434., inner_w, 1.));

        label_styled(
            service,
            "密钥",
            rect(40., h - 466., 120., 20.),
            14.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        label_styled(
            service,
            "存在本机，这里不显示",
            rect(40., h - 486., 200., 16.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        soft_button(
            service,
            c,
            "复制密钥",
            COPY_KEY,
            rect(content_w - 128., h - 476., 88., 28.),
            false,
        );
        wrapping_label(
            service,
            "• 本机翻译服务地址：与上方一致即可，无需修改。若 8790 端口被占用，App 会自动换端口。\n• 密钥：粘贴此处复制的密钥。密钥仅供本机插件使用，请勿外传。",
            rect(40., h - 544., inner_w, 46.),
            11.5,
            &NSColor::secondaryLabelColor(),
        );

        // =====================================================================
        // 页 4：模型
        // =====================================================================
        let model = &pages[4];
        section_title(model, "本机模型", h - 72., inner_w);
        let current = label_styled(
            model,
            "当前模型 · 正在读取…",
            rect(40., h - 114., inner_w, 20.),
            14.,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        let local = popup(model, c, LOCAL, rect(40., h - 156., 280., 28.));
        soft_button(
            model,
            c,
            "设为当前",
            SWITCH,
            rect(334., h - 156., 96., 28.),
            true,
        );
        soft_button(
            model,
            c,
            "删除…",
            DELETE,
            rect(440., h - 156., 112., 28.),
            false,
        );

        section_title(model, "下载新版本", h - 214., inner_w);
        label_styled(
            model,
            "下载地址",
            rect(40., h - 256., 80., 20.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        let endpoint = defaults
            .and_then(|d| d.stringForKey(&s("modelEndpoint")))
            .map_or("https://huggingface.co".to_owned(), |v| v.to_string());
        let mirror = input_field(model, &endpoint, rect(120., h - 260., 318., 26.));
        soft_button(
            model,
            c,
            "获取列表",
            LIST,
            rect(448., h - 261., 104., 28.),
            false,
        );
        let remote = popup(model, c, LOCAL, rect(40., h - 308., 280., 28.));
        soft_button(
            model,
            c,
            "下载 / 继续",
            DOWNLOAD,
            rect(334., h - 308., 116., 28.),
            true,
        );
        let (_, stop_btn) = soft_button(
            model,
            c,
            "暂停",
            STOP,
            rect(460., h - 308., 92., 28.),
            false,
        );
        stop_btn.setEnabled(false);
        wrapping_label(
            model,
            "支持 Range 断点续传，文件下载完毕后自动校验 SHA-256。访问不了 Hugging Face 时可填写镜像地址（如 https://hf-mirror.com）。",
            rect(40., h - 364., inner_w, 40.),
            12.,
            &NSColor::secondaryLabelColor(),
        );

        // =====================================================================
        // 页 5：关于（内嵌在设置第 6 项，对齐 AboutWindow.swift）
        // =====================================================================
        let about_page = &pages[5];
        build_about_content(about_page, content_w, h);

        let settings = Self {
            window,
            nav,
            pages,
            status,
            language: language_popup,
            address,
            login,
            login_caption,
            service_dot,
            service_status,
            service_model,
            service_version,
            service_cache,
            shortcuts: s_btns.try_into().unwrap(),
            shortcut_boxes: s_boxes.try_into().unwrap(),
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
        settings.select(GENERAL);
        settings.set_buttons();
        if defaults.is_some() {
            settings.refresh_login();
        }
        settings
    }

    pub fn update_service_status(&self, status: &Value) {
        let model = &status["model"];
        let (title, color) = match model["state"].as_str() {
            Some("ready") => ("运行中", NSColor::systemGreenColor()),
            Some("starting") => ("启动中", NSColor::systemOrangeColor()),
            Some("stopped") => ("已休眠", NSColor::secondaryLabelColor()),
            _ => ("出错", NSColor::systemRedColor()),
        };
        self.service_dot.setFillColor(&color);
        self.service_status.setStringValue(&s(title));
        let quant = model["quant"].as_str().unwrap_or("");
        self.service_model.setStringValue(&s(&if quant.is_empty() {
            "Index-Translate-2B".to_owned()
        } else {
            format!("Index-Translate-2B · {quant}")
        }));
        let ver = status["version"].as_str().unwrap_or("0.2.4");
        self.service_version
            .setStringValue(&s(&format!("aitd {ver}")));
        let entries = status["cache"]["entries"].as_u64().unwrap_or(0);
        let pending = status["queue"]["pending"].as_u64().unwrap_or(0);
        let active = status["queue"]["active"].as_u64().unwrap_or(0);
        self.service_cache.setStringValue(&s(&format!(
            "缓存 {entries} 条 · 排队 {pending}，进行中 {active}"
        )));
    }

    pub fn set_service_error(&self, detail: &str) {
        self.service_dot.setFillColor(&NSColor::systemRedColor());
        self.service_status.setStringValue(&s("未连接"));
        self.service_cache.setStringValue(&s(detail));
    }

    fn refresh_login(&self) {
        let state = system::login_status();
        self.login.setEnabled(state.is_some());
        self.login.setState(if state == Some(1) {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        let tip = match state {
            None => "将 AI Translate 安装到 ~/Applications 后才能设置",
            Some(2) => "请在「系统设置 → 通用 → 登录项」中允许 AI Translate",
            _ => "",
        };
        self.login_caption.setStringValue(&s(tip));
    }

    fn message(&self, text: &str) {
        self.status.setStringValue(&s(text));
    }

    fn select(&self, page: isize) {
        let active = (page - GENERAL).clamp(0, (self.pages.len() - 1) as isize) as usize;
        for (index, view) in self.pages.iter().enumerate() {
            let selected = index == active;
            view.setHidden(!selected);
            let row = &self.nav[index];
            let bg = if selected {
                brand_color()
            } else {
                NSColor::clearColor()
            };
            row.bg.setFillColor(&bg);
            let fg = if selected {
                NSColor::whiteColor()
            } else {
                NSColor::labelColor()
            };
            row.icon.setContentTintColor(Some(&fg));
            row.title.setTextColor(Some(&fg));
            row.title.setFont(Some(&NSFont::systemFontOfSize_weight(
                14.,
                if selected {
                    unsafe { NSFontWeightMedium }
                } else {
                    unsafe { NSFontWeightRegular }
                },
            )));
        }
        if !self.job.running() {
            self.message("");
        }
    }

    pub fn preview(&mut self, page: &str) -> &NSWindow {
        let index = PAGES
            .iter()
            .position(|(id, _, _)| *id == page)
            .unwrap_or_default();
        self.select(GENERAL + index as isize);
        for shortcut in &self.shortcuts {
            shortcut.setEnabled(true);
        }
        self.address.setStringValue(&s("http://127.0.0.1:8790"));
        self.update_service_status(&json!({
            "version": "0.2.4",
            "model": {"state": "ready", "quant": "Q8_0"},
            "queue": {"pending": 0, "active": 0},
            "cache": {"entries": 16}
        }));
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
                set_soft_button_title(button, "未设置", false);
                continue;
            };
            set_soft_button_title(button, &shortcut_title(&combo), false);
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
            self.shortcut_boxes[index].setFillColor(&brand_color());
            set_soft_button_title(&self.shortcuts[index], "按下组合键…", true);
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
            self.shortcut_boxes[index].setFillColor(&soft_btn_bg_color());
            set_soft_button_title(&self.shortcuts[index], &title, false);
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

    fn reset_hotkey(
        &mut self,
        index: usize,
        keys: &mut system::Hotkeys,
        defaults: &NSUserDefaults,
    ) {
        let combo = system::Combo {
            key_code: if index == 0 { 2 } else { 0 },
            modifiers: 1 << 11,
            key: if index == 0 { "D" } else { "A" }.into(),
        };
        if keys.register(index, &combo) {
            system::store_combo(defaults, index, Some(&combo));
            set_soft_button_title(&self.shortcuts[index], &shortcut_title(&combo), false);
            self.message("已恢复默认快捷键");
        } else {
            self.message("默认快捷键已被其他应用占用");
        }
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
            format!("当前使用 · Index-Translate-2B {current}")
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
            set_soft_button_enabled(&button, enabled);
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
        if (GENERAL..=ABOUT_PAGE).contains(&tag) {
            self.select(tag);
            if tag == GENERAL && defaults.is_some() {
                self.refresh_login();
            }
            if tag != MODELS && (tag != GLOSSARY || self.loaded.is_some()) {
                return;
            }
        }
        if tag == OPEN_AX {
            let _ = std::process::Command::new("/usr/bin/open")
                .arg(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                )
                .spawn();
            return;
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
        if matches!(tag, RESET_KEY1 | RESET_KEY2) {
            if let Some(defaults) = defaults
                && let Some(c) = self.controller.load()
            {
                // 延迟到外层 Ui::action 处理，避免借用冲突
                let _ = (c, defaults);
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

    pub fn handle_reset(
        &mut self,
        tag: isize,
        keys: &mut system::Hotkeys,
        defaults: &NSUserDefaults,
    ) {
        if tag == RESET_KEY1 {
            self.reset_hotkey(0, keys, defaults);
        } else if tag == RESET_KEY2 {
            self.reset_hotkey(1, keys, defaults);
        }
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

pub fn build_about_content(parent: &NSView, width: f64, height: f64) {
    let mtm = parent.mtm();
    let center_y = height / 2.;
    let icon_img = app_icon_image(mtm);
    let icon = NSImageView::initWithFrame(
        mtm.alloc(),
        rect((width - 92.) / 2., center_y + 22., 92., 92.),
    );
    icon.setImage(Some(&icon_img));
    icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    parent.addSubview(&icon);

    let title = label_styled(
        parent,
        "AI Translate",
        rect(20., center_y - 12., width - 40., 26.),
        20.,
        unsafe { NSFontWeightSemibold },
        &NSColor::labelColor(),
    );
    title.setAlignment(NSTextAlignment::Center);
    title.setSelectable(true);

    let version = label_styled(
        parent,
        "V0.2.4 · Build 9",
        rect(20., center_y - 36., width - 40., 18.),
        12.,
        unsafe { NSFontWeightRegular },
        &NSColor::secondaryLabelColor(),
    );
    version.setAlignment(NSTextAlignment::Center);
    version.setSelectable(true);

    let desc = label_styled(
        parent,
        "本地模型离线翻译，内容不出本机",
        rect(20., center_y - 68., width - 40., 18.),
        12.,
        unsafe { NSFontWeightRegular },
        &NSColor::secondaryLabelColor(),
    );
    desc.setAlignment(NSTextAlignment::Center);
    desc.setSelectable(true);

    let credit = label_styled(
        parent,
        "Made by ListenerGao",
        rect(20., 24., width - 40., 18.),
        13.,
        unsafe { NSFontWeightMedium },
        &NSColor::secondaryLabelColor(),
    );
    credit.setAlignment(NSTextAlignment::Center);
    credit.setSelectable(true);
}
