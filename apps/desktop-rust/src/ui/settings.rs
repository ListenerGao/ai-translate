use super::*;
use crate::download;
use objc2_app_kit::NSAutoresizingMaskOptions as Mask;
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const GENERAL: isize = 40;
const SHORTCUTS: isize = 41;
const GLOSSARY: isize = 42;
pub const MODELS: isize = 44;
pub const ABOUT_PAGE: isize = 45;
pub const TARGET: isize = 46;
const SAVE: isize = 47;
const RELOAD: isize = 48;
const COPY_URL: isize = 49;
const COPY_KEY: isize = 50;
const APPLY_MIRROR: isize = 51;
const KEY1: isize = 56;
const KEY2: isize = 57;
pub const RESET_KEY1: isize = 58;
pub const RESET_KEY2: isize = 59;
const INSTALL_CLI: isize = 61;
const LOGIN: isize = 62;
const OPEN_AX: isize = 63;
pub const REFRESH_SERVICE: isize = 64;
pub const LAST: isize = 64;
pub const RESTART: isize = 65;

// 模型列表动态行按钮 Tag 区间
pub const MODEL_ROW_START: isize = 1000;
const MODEL_USE_BASE: isize = 1000;
const MODEL_DEL_BASE: isize = 1100;
const MODEL_DL_BASE: isize = 1200;
const MODEL_STOP: isize = 1300;
pub const MODEL_ROW_END: isize = 1399;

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

#[derive(Clone)]
struct ModelEntry {
    quant: String,
    size: u64,
    installed: bool,
    in_use: bool,
    partial: u64,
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
    ax_granted_icon: Retained<NSImageView>,
    ax_granted_label: Retained<NSTextField>,
    ax_open_box: Retained<NSBox>,
    controller: objc2::rc::Weak<Controller>,
    recording: Option<(usize, Retained<AnyObject>)>,
    glossary: Editor,
    loaded: Option<String>,
    // 模型页（滚动详细列表，对齐老版本 ModelsPage.swift）
    models_scroll: Retained<NSScrollView>,
    models_doc: Retained<FlippedView>,
    mirror_value: String,
    mirror_input: Option<Retained<NSTextField>>,
    download_pct_label: Option<Retained<NSTextField>>,
    local_models: Value,
    remote_models: Option<Vec<Value>>,
    remote_error: Option<String>,
    model_rows: Vec<ModelEntry>,
    downloading: Option<(String, u64, u64)>,
    switching: Option<String>,
    remote_job: Job,
    download_job: Job,
    job: Job,
    operation: isize,
    invalidate_memo: bool,
    keep_message_on_models: bool,
}

fn page_heading(view: &NSView, title: &str, h: f64) {
    label_styled(
        view,
        title,
        rect(32., h - 56., 400., 26.),
        18.,
        unsafe { NSFontWeightSemibold },
        &NSColor::labelColor(),
    );
}

fn group_label(view: &NSView, title: &str, y: f64, width: f64) {
    label_styled(
        view,
        title,
        rect(36., y, width, 16.),
        12.,
        unsafe { NSFontWeightSemibold },
        &NSColor::secondaryLabelColor(),
    );
}

fn section_card(view: &NSView, y: f64, width: f64, height: f64) -> Retained<NSBox> {
    box_view(
        view,
        rect(32., y, width, height),
        12.,
        &card_bg_color(),
        Some(&card_border_color()),
        1.,
    )
}

/// 量化版本说明（沿用老版本 Models.swift 盲评说明，并为其他常见量化提供清晰易懂的解释）
fn quant_note(quant: &str) -> &'static str {
    match quant {
        "Q8_0" => "默认版本；盲评与 Q4_K_M 打平，精度最高",
        "Q4_K_M" => "推荐；盲评与 Q8_0 打平，体积更小、快约两成",
        "Q6_K" => "6-bit 高精度量化，质量接近 Q8_0",
        "Q5_K_M" => "5-bit 均衡量化，兼顾体积与质量",
        "Q5_K_S" => "5-bit 轻量量化，较 Q5_K_M 更省内存",
        "Q4_K_S" => "4-bit 轻量量化，体积更小、速度更快",
        "IQ4_XS" => "4-bit 极简压缩，占用内存极低，质量略有下降",
        "Q3_K_M" | "Q3_K_L" | "Q3_K_S" => "3-bit 低位宽量化，仅建议低内存设备尝试",
        "Q2_K" => "2-bit 极限压缩，速度最快但质量明显下降",
        "F16" | "BF16" => "未量化原始半精度权重，体积与内存占用最大",
        _ => "GGUF 量化版本；文件越小越省内存，质量可能略有下降",
    }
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
        let (w, h) = (760., 580.);
        let sidebar_w = 172.;
        let content_w = w - sidebar_w;
        let cw = content_w - 64.; // 524pt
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
        divider(&view, rect(sidebar_w, 0., 1., h));

        let ver_foot = label_styled(
            &sbv,
            concat!("AI Translate · ", env!("CARGO_PKG_VERSION")),
            rect(12., 16., sidebar_w - 24., 16.),
            11.,
            unsafe { NSFontWeightRegular },
            &NSColor::tertiaryLabelColor(),
        );
        ver_foot.setAlignment(NSTextAlignment::Center);

        // 右侧内容底
        let content_bg = box_view(
            &view,
            rect(sidebar_w + 1., 0., content_w - 1., h),
            0.,
            &settings_content_color(),
            None,
            0.,
        );
        let cbv = content_bg.contentView().unwrap();

        let mut nav = Vec::new();
        let mut pages = Vec::new();
        for (index, (_, title, symbol)) in PAGES.iter().enumerate() {
            let y = h - 50. - 40. * (index as f64 + 1.);
            let row_bg = box_view(
                &sbv,
                rect(10., y + 2., sidebar_w - 20., 36.),
                8.,
                &NSColor::clearColor(),
                None,
                0.,
            );
            let rv = row_bg.contentView().unwrap();
            let icon = icon_view(
                &rv,
                symbol,
                14.5,
                unsafe { NSFontWeightMedium },
                &NSColor::secondaryLabelColor(),
                rect(12., 9., 18., 18.),
            );
            let lbl = label_styled(
                &rv,
                title,
                rect(38., 9., 104., 18.),
                13.5,
                unsafe { NSFontWeightRegular },
                &NSColor::labelColor(),
            );
            let hit = unsafe {
                NSButton::buttonWithTitle_target_action(&s(""), Some(c), Some(sel!(action:)), mtm)
            };
            hit.setBordered(false);
            hit.setTag(GENERAL + index as isize);
            hit.setFrame(rect(0., 0., sidebar_w - 20., 36.));
            rv.addSubview(&hit);
            nav.push(NavRow {
                bg: row_bg,
                icon,
                title: lbl,
            });

            let page = NSView::initWithFrame(mtm.alloc(), rect(0., 0., content_w - 1., h));
            page.setHidden(index != 0);
            cbv.addSubview(&page);
            pages.push(page);
        }

        let status = label_styled(
            &cbv,
            "",
            rect(32., 14., cw, 18.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );

        // =====================================================================
        // 页 0：通用
        // =====================================================================
        let general = &pages[0];
        page_heading(general, "通用", h);

        group_label(general, "翻译", 494., cw);
        let c1 = section_card(general, 408., cw, 78.);
        let v1 = c1.contentView().unwrap();
        label_styled(
            &v1,
            "默认翻译成",
            rect(18., 44., 260., 19.),
            13.5,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        wrapping_label(
            &v1,
            "选「自动翻译」时中英自动互译；窗口内临时切换不改这里",
            rect(18., 12., 360., 28.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        let (_, language_popup) =
            pill_language_popup(&v1, c, TARGET, rect(cw - 122., 25., 104., 28.), false);
        language_popup.selectItemAtIndex(language);

        group_label(general, "启动", 374., cw);
        let c2 = section_card(general, 294., cw, 72.);
        let v2 = c2.contentView().unwrap();
        label_styled(
            &v2,
            "登录时自动打开 AI Translate",
            rect(18., 38., 340., 19.),
            13.5,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        let login_caption = wrapping_label(
            &v2,
            "登录后自动常驻菜单栏，按快捷键即可随时划词翻译",
            rect(18., 12., 390., 20.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        let login = NSSwitch::initWithFrame(mtm.alloc(), rect(cw - 58., 25., 38., 22.));
        unsafe {
            login.setTarget(Some(c));
            login.setAction(Some(sel!(action:)));
        }
        login.setTag(LOGIN);
        login.setEnabled(false);
        v2.addSubview(&login);

        group_label(general, "命令行", 260., cw);
        let c3 = section_card(general, 174., cw, 78.);
        let v3 = c3.contentView().unwrap();
        label_styled(
            &v3,
            "命令行工具 ait",
            rect(18., 44., 260., 19.),
            13.5,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        wrapping_label(
            &v3,
            "安装到 ~/.local/bin/ait，在终端翻译文本、Markdown 和 SRT 字幕",
            rect(18., 12., 386., 28.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        let (_, cli_btn) = soft_button(
            &v3,
            c,
            "安装",
            INSTALL_CLI,
            rect(cw - 92., 25., 74., 28.),
            false,
        );
        set_soft_button_enabled(&cli_btn, defaults.is_some() && Host::cli_path().is_some());

        // =====================================================================
        // 页 1：快捷键
        // =====================================================================
        let shortcuts_page = &pages[1];
        page_heading(shortcuts_page, "快捷键", h);

        group_label(shortcuts_page, "全局快捷键", 494., cw);
        let sc = section_card(shortcuts_page, 372., cw, 114.);
        let sv = sc.contentView().unwrap();
        let mut s_btns = Vec::new();
        let mut s_boxes = Vec::new();
        for (i, (title, sub, fallback, tag, reset_tag)) in [
            (
                "划词翻译",
                "在任意应用选中文字后弹出译文卡片",
                "⌥D",
                KEY1,
                RESET_KEY1,
            ),
            (
                "打开翻译窗口",
                "唤起主窗口进行多段文本或文件翻译",
                "⌥A",
                KEY2,
                RESET_KEY2,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let row_bottom = if i == 0 { 57. } else { 0. };
            if i == 1 {
                divider(&sv, rect(18., 57., cw - 36., 1.));
            }
            label_styled(
                &sv,
                title,
                rect(18., row_bottom + 29., 220., 19.),
                13.5,
                unsafe { NSFontWeightMedium },
                &NSColor::labelColor(),
            );
            label_styled(
                &sv,
                sub,
                rect(18., row_bottom + 10., 260., 16.),
                12.,
                unsafe { NSFontWeightRegular },
                &NSColor::secondaryLabelColor(),
            );
            let (sbox, sbtn) = keycap_button(
                &sv,
                c,
                fallback,
                tag,
                rect(cw - 210., row_bottom + 14., 104., 28.),
            );
            set_soft_button_enabled(&sbtn, defaults.is_some());
            let (_, rbtn) = soft_button(
                &sv,
                c,
                "恢复默认",
                reset_tag,
                rect(cw - 98., row_bottom + 14., 80., 28.),
                false,
            );
            set_soft_button_enabled(&rbtn, defaults.is_some());
            s_boxes.push(sbox);
            s_btns.push(sbtn);
        }
        label_styled(
            shortcuts_page,
            "点击组合键后按下新的快捷键，按 Esc 取消、Delete 清空，需包含 ⌃ 或 ⌥。",
            rect(36., 346., cw, 18.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );

        group_label(shortcuts_page, "系统权限", 306., cw);
        let axc = section_card(shortcuts_page, 212., cw, 86.);
        let axv = axc.contentView().unwrap();
        label_styled(
            &axv,
            "辅助功能",
            rect(18., 52., 180., 19.),
            13.5,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        wrapping_label(
            &axv,
            "划词翻译仅在按下快捷键时读取一次选中文字，只发给本机服务，不记录。",
            rect(18., 14., 360., 34.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        let ax_granted_icon = icon_view(
            &axv,
            "checkmark.circle.fill",
            14.,
            unsafe { NSFontWeightMedium },
            &NSColor::systemGreenColor(),
            rect(cw - 84., 35., 16., 16.),
        );
        let ax_granted_label = label_styled(
            &axv,
            "已授权",
            rect(cw - 64., 34., 48., 18.),
            13.,
            unsafe { NSFontWeightMedium },
            &NSColor::systemGreenColor(),
        );
        let (ax_open_box, _) = soft_button(
            &axv,
            c,
            "打开系统设置",
            OPEN_AX,
            rect(cw - 124., 29., 106., 28.),
            true,
        );
        let ax_trusted = system::trusted();
        ax_granted_icon.setHidden(!ax_trusted);
        ax_granted_label.setHidden(!ax_trusted);
        ax_open_box.setHidden(ax_trusted);

        // =====================================================================
        // 页 2：术语表
        // =====================================================================
        let glossary_page = &pages[2];
        page_heading(glossary_page, "术语表", h);

        group_label(glossary_page, "我的术语（与插件、命令行共用）", 494., cw);
        let gc = section_card(glossary_page, 250., cw, 236.);
        let gv = gc.contentView().unwrap();
        let glossary = Editor::new(
            &gv,
            rect(8., 50., cw - 16., 180.),
            true,
            13.5,
            4.,
            NSColor::labelColor(),
        );
        glossary
            .scroll
            .setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);
        divider(&gv, rect(0., 46., cw, 1.));
        label_styled(
            &gv,
            "每行一条 原文=译文，以 # 开头为注释",
            rect(18., 14., 300., 18.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        soft_button(
            &gv,
            c,
            "重新读取",
            RELOAD,
            rect(cw - 182., 9., 82., 28.),
            false,
        );
        soft_button(&gv, c, "保存", SAVE, rect(cw - 90., 9., 72., 28.), true);

        group_label(
            glossary_page,
            "内置术语（始终生效，自定义同名项优先）",
            216.,
            cw,
        );
        let bc = section_card(glossary_page, 72., cw, 136.);
        let bv = bc.contentView().unwrap();
        for (i, (src_term, dst_term)) in [
            ("mockup", "设计稿"),
            ("single source of truth", "单一事实来源"),
            ("sequence transduction", "序列转导"),
            ("under the hood", "底层"),
        ]
        .into_iter()
        .enumerate()
        {
            let row_y = 136. - 34. * (i as f64 + 1.);
            if i > 0 {
                divider(&bv, rect(18., row_y + 34., cw - 36., 1.));
            }
            label_styled(
                &bv,
                src_term,
                rect(18., row_y + 8., 280., 18.),
                13.,
                unsafe { NSFontWeightRegular },
                &NSColor::labelColor(),
            );
            let dst = label_styled(
                &bv,
                dst_term,
                rect(cw - 180., row_y + 8., 162., 18.),
                13.,
                unsafe { NSFontWeightRegular },
                &NSColor::secondaryLabelColor(),
            );
            dst.setAlignment(NSTextAlignment::Right);
        }

        // =====================================================================
        // 页 3：翻译服务
        // =====================================================================
        let service = &pages[3];
        page_heading(service, "翻译服务", h);

        group_label(service, "本机服务 aitd", 494., cw);
        let svc = section_card(service, 276., cw, 210.);
        let svv = svc.contentView().unwrap();

        label_styled(
            &svv,
            "状态",
            rect(18., 180., 120., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let service_dot = status_dot(&svv, cw - 78., 186., 8., &NSColor::systemGreenColor());
        let service_status = label_styled(
            &svv,
            "检查中…",
            rect(cw - 66., 180., 48., 19.),
            13.5,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        service_status.setAlignment(NSTextAlignment::Right);
        divider(&svv, rect(18., 169., cw - 36., 1.));

        label_styled(
            &svv,
            "模型",
            rect(18., 139., 120., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let service_model = label_styled(
            &svv,
            "Index-Translate-2B",
            rect(180., 139., cw - 198., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        service_model.setAlignment(NSTextAlignment::Right);
        service_model.setSelectable(true);
        divider(&svv, rect(18., 128., cw - 36., 1.));

        label_styled(
            &svv,
            "版本",
            rect(18., 98., 120., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let service_version = label_styled(
            &svv,
            concat!("aitd ", env!("CARGO_PKG_VERSION")),
            rect(180., 98., cw - 198., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        service_version.setAlignment(NSTextAlignment::Right);
        service_version.setSelectable(true);
        divider(&svv, rect(18., 87., cw - 36., 1.));

        label_styled(
            &svv,
            "缓存和队列",
            rect(18., 57., 120., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let service_cache = label_styled(
            &svv,
            "缓存 0 条 · 排队 0，进行中 0",
            rect(160., 57., cw - 178., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        service_cache.setAlignment(NSTextAlignment::Right);
        divider(&svv, rect(0., 46., cw, 1.));

        soft_button(
            &svv,
            c,
            "刷新",
            REFRESH_SERVICE,
            rect(cw - 198., 9., 64., 28.),
            false,
        );
        soft_button(
            &svv,
            c,
            "重启翻译服务",
            RESTART,
            rect(cw - 124., 9., 106., 28.),
            false,
        );

        group_label(service, "Chrome / Edge 插件连接", 242., cw);
        let plc = section_card(service, 114., cw, 120.);
        let plv = plc.contentView().unwrap();
        label_styled(
            &plv,
            "服务地址",
            rect(18., 80., 120., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let address = label_styled(
            &plv,
            "http://127.0.0.1:8790",
            rect(150., 80., cw - 260., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        address.setAlignment(NSTextAlignment::Right);
        address.setSelectable(true);
        soft_button(
            &plv,
            c,
            "复制地址",
            COPY_URL,
            rect(cw - 102., 76., 84., 28.),
            false,
        );
        divider(&plv, rect(18., 62., cw - 36., 1.));

        label_styled(
            &plv,
            "连接密钥",
            rect(18., 31., 120., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        label_styled(
            &plv,
            "保存在本机，这里不显示",
            rect(18., 11., 240., 16.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        soft_button(
            &plv,
            c,
            "复制密钥",
            COPY_KEY,
            rect(cw - 102., 17., 84., 28.),
            false,
        );

        wrapping_label(
            service,
            "• 服务地址与插件设置保持一致即可；若 8790 被占用，App 会自动换端口。\n• 密钥仅供本机浏览器插件验证使用，请勿外传。",
            rect(36., 64., cw - 8., 40.),
            12.,
            &NSColor::secondaryLabelColor(),
        );

        // =====================================================================
        // 页 4：模型（可滚动详细列表，对齐老版本 ModelsPage.swift）
        // =====================================================================
        let model_page = &pages[4];
        let models_scroll =
            NSScrollView::initWithFrame(mtm.alloc(), rect(0., 36., content_w - 1., h - 36.));
        models_scroll.setHasVerticalScroller(true);
        models_scroll.setBorderType(NSBorderType::NoBorder);
        models_scroll.setDrawsBackground(false);
        let models_doc = flipped_view(mtm, rect(0., 0., content_w - 1., h - 36.));
        models_scroll.setDocumentView(Some(&models_doc));
        model_page.addSubview(&models_scroll);

        let mirror_value = defaults
            .and_then(|d| d.stringForKey(&s("modelEndpoint")))
            .map_or("https://huggingface.co".to_owned(), |v| v.to_string());

        // =====================================================================
        // 页 5：关于（内嵌在设置第 6 项）
        // =====================================================================
        let about_page = &pages[5];
        build_about_content(about_page, content_w - 1., h);

        let mut settings = Self {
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
            ax_granted_icon,
            ax_granted_label,
            ax_open_box,
            controller: objc2::rc::Weak::new(c),
            recording: None,
            glossary,
            loaded: None,
            models_scroll,
            models_doc,
            mirror_value,
            mirror_input: None,
            download_pct_label: None,
            local_models: Value::Null,
            remote_models: None,
            remote_error: None,
            model_rows: Vec::new(),
            downloading: None,
            switching: None,
            remote_job: Job::default(),
            download_job: Job::default(),
            job: Job::default(),
            operation: 0,
            invalidate_memo: false,
            keep_message_on_models: false,
        };
        settings.select(GENERAL);
        settings.rebuild_models_ui();
        settings.set_buttons();
        if defaults.is_some() {
            settings.refresh_login();
        }
        settings
    }

    // MARK: 模型列表合成与动态渲染（对齐 ModelsPage.swift + Models.swift）

    fn read_partials() -> BTreeMap<String, u64> {
        let mut map = BTreeMap::new();
        let dir = runtime::home().join("models");
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if let Some(quant) = name
                    .strip_prefix("Index-Translate-2B.")
                    .and_then(|s| s.strip_suffix(".gguf.part"))
                    && download::valid_quant(quant)
                    && let Ok(meta) = entry.metadata()
                    && meta.len() > 0
                {
                    map.insert(quant.to_owned(), meta.len());
                }
            }
        }
        map
    }

    fn rebuild_models_ui(&mut self) {
        let Some(controller) = self.controller.load() else {
            return;
        };
        if let Some(input) = &self.mirror_input {
            let current_text = input.stringValue().to_string();
            if !current_text.trim().is_empty() {
                self.mirror_value = current_text;
            }
        }
        // 合并本机已下载 + 远程版本 + .part 断点文件
        let partials = Self::read_partials();
        let current_quant = self.local_models["current"].as_str().unwrap_or("");
        let pinned = self.local_models["pinned"].as_bool().unwrap_or(false);
        let mut by_quant: BTreeMap<String, ModelEntry> = BTreeMap::new();

        if let Some(remote) = &self.remote_models {
            for item in remote {
                if let (Some(q), Some(sz)) = (item["quant"].as_str(), item["size"].as_u64()) {
                    by_quant.insert(
                        q.to_owned(),
                        ModelEntry {
                            quant: q.to_owned(),
                            size: sz,
                            installed: false,
                            in_use: false,
                            partial: partials.get(q).copied().unwrap_or(0),
                        },
                    );
                }
            }
        }
        for item in self.local_models["models"].as_array().into_iter().flatten() {
            if let Some(q) = item["quant"].as_str().filter(|q| download::valid_quant(q)) {
                let sz = item["size"].as_u64().unwrap_or(0);
                let entry = by_quant.entry(q.to_owned()).or_insert_with(|| ModelEntry {
                    quant: q.to_owned(),
                    size: sz,
                    installed: true,
                    in_use: false,
                    partial: 0,
                });
                entry.installed = true;
                if sz > 0 {
                    entry.size = sz;
                }
                entry.in_use = q == current_quant;
            }
        }

        let mut installed: Vec<ModelEntry> =
            by_quant.values().filter(|m| m.installed).cloned().collect();
        installed.sort_by_key(|m| (usize::from(!m.in_use), m.size));

        let mut downloadable: Vec<ModelEntry> = by_quant
            .values()
            .filter(|m| !m.installed)
            .cloned()
            .collect();
        downloadable.sort_by_key(|m| m.size);

        self.model_rows.clear();
        let installed_start = 0;
        self.model_rows.extend(installed.iter().cloned());
        let download_start = self.model_rows.len();
        self.model_rows.extend(downloadable.iter().cloned());

        self.download_pct_label = None;
        // 清空旧子视图并按 FlippedView 顶部向下坐标系重新构建
        let doc_view: &NSView = &self.models_doc;
        let old_subs: Vec<Retained<NSView>> = doc_view.subviews().iter().collect();
        for sub in old_subs {
            sub.removeFromSuperview();
        }

        let content_w = self.models_scroll.frame().size.width;
        let cw = content_w - 64.; // 524pt
        let mut y = 26.;

        // 页面标题
        label_styled(
            doc_view,
            "模型",
            rect(32., y, 200., 26.),
            18.,
            unsafe { NSFontWeightSemibold },
            &NSColor::labelColor(),
        );
        y += 40.;

        // =====================================================================
        // 分组 1：本机的版本
        // =====================================================================
        label_styled(
            doc_view,
            "本机的版本",
            rect(36., y, cw, 16.),
            12.,
            unsafe { NSFontWeightSemibold },
            &NSColor::secondaryLabelColor(),
        );
        y += 22.;

        if pinned {
            let banner = box_view(
                doc_view,
                rect(32., y, cw, 52.),
                10.,
                &NSColor::systemOrangeColor().colorWithAlphaComponent(0.11),
                None,
                0.,
            );
            let bv = banner.contentView().unwrap();
            icon_view(
                &bv,
                "lock.fill",
                13.,
                unsafe { NSFontWeightSemibold },
                &NSColor::systemOrangeColor(),
                rect(14., 18., 16., 16.),
            );
            label_styled(
                &bv,
                &format!(
                    "当前版本由环境变量 AIT_QUANT 固定为 {current_quant}，去掉后重启服务才可切换。"
                ),
                rect(36., 16., cw - 50., 19.),
                12.,
                unsafe { NSFontWeightMedium },
                &NSColor::labelColor(),
            );
            y += 62.;
        }

        let row_h = 60.;
        let inst_h = if installed.is_empty() {
            54.
        } else {
            installed.len() as f64 * row_h
        };
        let inst_card = box_view(
            doc_view,
            rect(32., y, cw, inst_h),
            12.,
            &card_bg_color(),
            Some(&card_border_color()),
            1.,
        );
        let iv = inst_card.contentView().unwrap();
        if installed.is_empty() {
            let hint = if self.local_models.is_null() {
                "正在读取本机模型…"
            } else {
                "本机还没有模型文件，请在下方选择一个版本下载"
            };
            label_styled(
                &iv,
                hint,
                rect(18., 17., cw - 36., 20.),
                13.,
                unsafe { NSFontWeightRegular },
                &NSColor::secondaryLabelColor(),
            );
        } else {
            for (idx, item) in installed.iter().enumerate() {
                let global_i = installed_start + idx;
                // NSBox contentView 内部仍是标准坐标（y=0 在底部），按从上到下换算
                let top_y = inst_h - (idx as f64 + 1.) * row_h;
                if idx > 0 {
                    divider(&iv, rect(18., top_y + row_h, cw - 36., 1.));
                }
                self.render_model_row(&iv, &controller, item, global_i, top_y, cw, pinned);
            }
        }
        y += inst_h + 8.;

        wrapping_label(
            doc_view,
            "切换时等当前段落翻译完，一般只需几秒；插件、命令行和桌面应用会同步切换，重启后依然保留。",
            rect(36., y, cw - 8., 34.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        y += 46.;

        // =====================================================================
        // 分组 2：可以下载
        // =====================================================================
        label_styled(
            doc_view,
            "可以下载（Index-Translate-2B · GGUF）",
            rect(36., y, cw, 16.),
            12.,
            unsafe { NSFontWeightSemibold },
            &NSColor::secondaryLabelColor(),
        );
        y += 22.;

        let dl_h = if downloadable.is_empty() {
            54.
        } else {
            downloadable.len() as f64 * row_h
        };
        let dl_card = box_view(
            doc_view,
            rect(32., y, cw, dl_h),
            12.,
            &card_bg_color(),
            Some(&card_border_color()),
            1.,
        );
        let dv = dl_card.contentView().unwrap();
        if downloadable.is_empty() {
            let hint = if self.remote_job.running() {
                "正在从下载地址读取可用版本列表…"
            } else if let Some(err) = &self.remote_error {
                err.as_str()
            } else if self.remote_models.is_some() {
                "所有可用版本均已下载到本机"
            } else {
                "点击下方「应用并刷新」获取可下载版本列表"
            };
            let color = if self.remote_error.is_some() {
                NSColor::systemRedColor()
            } else {
                NSColor::secondaryLabelColor()
            };
            label_styled(
                &dv,
                hint,
                rect(18., 17., cw - 36., 20.),
                13.,
                unsafe { NSFontWeightRegular },
                &color,
            );
        } else {
            for (idx, item) in downloadable.iter().enumerate() {
                let global_i = download_start + idx;
                let top_y = dl_h - (idx as f64 + 1.) * row_h;
                if idx > 0 {
                    divider(&dv, rect(18., top_y + row_h, cw - 36., 1.));
                }
                if let Some(pct_lbl) =
                    self.render_model_row(&dv, &controller, item, global_i, top_y, cw, pinned)
                {
                    self.download_pct_label = Some(pct_lbl);
                }
            }
        }
        y += dl_h + 8.;

        wrapping_label(
            doc_view,
            "目前仅 Q8_0 和 Q4_K_M 经过译文质量评测（盲评结果持平）；模型文件越小，速度越快、内存越少，但质量可能下降。一次下载一个，暂停后可从断点继续。",
            rect(36., y, cw - 8., 46.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        y += 58.;

        // =====================================================================
        // 分组 3：下载设置
        // =====================================================================
        label_styled(
            doc_view,
            "下载设置",
            rect(36., y, cw, 16.),
            12.,
            unsafe { NSFontWeightSemibold },
            &NSColor::secondaryLabelColor(),
        );
        y += 22.;

        let cfg_h = 108.;
        let cfg_card = box_view(
            doc_view,
            rect(32., y, cw, cfg_h),
            12.,
            &card_bg_color(),
            Some(&card_border_color()),
            1.,
        );
        let cv = cfg_card.contentView().unwrap();
        // NSBox contentView 内 y=0 在底部，上方行是「下载地址」，下方行是「本机剩余空间」
        label_styled(
            &cv,
            "下载地址",
            rect(18., 72., 70., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let mirror = styled_input(&cv, &self.mirror_value, rect(92., 67., cw - 216., 30.));
        self.mirror_input = Some(mirror);
        let (_, apply_btn) = soft_button(
            &cv,
            &controller,
            "应用并刷新",
            APPLY_MIRROR,
            rect(cw - 114., 68., 96., 28.),
            false,
        );
        set_soft_button_enabled(&apply_btn, !self.remote_job.running());
        divider(&cv, rect(18., 54., cw - 36., 1.));

        let free_bytes = free_disk_bytes(&runtime::home())
            .or_else(|| std::env::home_dir().and_then(|p| free_disk_bytes(&p)));
        let low_space = free_bytes.is_some_and(|b| b < 3_000_000_000);
        label_styled(
            &cv,
            "本机剩余空间",
            rect(18., 18., 140., 19.),
            13.5,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );
        let free_text = match free_bytes {
            Some(b) if low_space => format!("{}（空间偏紧，建议保留 3 GB 以上）", format_bytes(b)),
            Some(b) => format_bytes(b),
            None => "—".into(),
        };
        let free_color = if low_space {
            NSColor::systemOrangeColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        let free_lbl = label_styled(
            &cv,
            &free_text,
            rect(160., 18., cw - 178., 19.),
            13.,
            unsafe { NSFontWeightRegular },
            &free_color,
        );
        free_lbl.setAlignment(NSTextAlignment::Right);
        y += cfg_h + 8.;

        wrapping_label(
            doc_view,
            "从 Hugging Face（IndexTeam/Index-Translate-2B-GGUF）下载，遵循系统代理，下载完成后自动校验 SHA-256，不发送翻译内容。无法访问时可填镜像地址（如 https://hf-mirror.com）。",
            rect(36., y, cw - 8., 46.),
            12.,
            &NSColor::secondaryLabelColor(),
        );
        y += 62.;

        let min_h = self.models_scroll.frame().size.height;
        self.models_doc
            .setFrame(rect(0., 0., content_w - 1., y.max(min_h)));
    }

    #[allow(clippy::too_many_arguments)]
    fn render_model_row(
        &self,
        parent: &NSView,
        c: &Controller,
        item: &ModelEntry,
        row_idx: usize,
        bottom_y: f64,
        cw: f64,
        pinned: bool,
    ) -> Option<Retained<NSTextField>> {
        // 左侧：量化版本名 + 简明说明
        label_styled(
            parent,
            &item.quant,
            rect(18., bottom_y + 32., 200., 19.),
            13.5,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        label_styled(
            parent,
            quant_note(&item.quant),
            rect(18., bottom_y + 11., 290., 17.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );

        // 中右：精确文件体积
        let size_str = if item.size > 0 {
            format_bytes(item.size)
        } else {
            "—".into()
        };
        let size_lbl = label_styled(
            parent,
            &size_str,
            rect(cw - 208., bottom_y + 21., 72., 18.),
            12.5,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        size_lbl.setAlignment(NSTextAlignment::Right);

        // 最右侧：按状态显示清晰操作（无模糊禁用按钮）
        let is_switching = self.switching.as_deref() == Some(item.quant.as_str());
        let busy_switch = self.switching.is_some();
        let active_dl = self.downloading.as_ref();

        if is_switching {
            let lbl = label_styled(
                parent,
                "切换中…",
                rect(cw - 118., bottom_y + 21., 100., 18.),
                12.5,
                unsafe { NSFontWeightMedium },
                &brand_text_color(),
            );
            lbl.setAlignment(NSTextAlignment::Right);
            return None;
        }

        if item.installed {
            if item.in_use {
                icon_view(
                    parent,
                    "checkmark.circle.fill",
                    14.,
                    unsafe { NSFontWeightMedium },
                    &NSColor::systemGreenColor(),
                    rect(cw - 84., bottom_y + 22., 16., 16.),
                );
                label_styled(
                    parent,
                    "正在用",
                    rect(cw - 64., bottom_y + 21., 48., 18.),
                    13.,
                    unsafe { NSFontWeightMedium },
                    &NSColor::systemGreenColor(),
                );
            } else {
                let (_, use_btn) = soft_button(
                    parent,
                    c,
                    "设为当前",
                    MODEL_USE_BASE + row_idx as isize,
                    rect(cw - 128., bottom_y + 16., 78., 28.),
                    true,
                );
                set_soft_button_enabled(&use_btn, !busy_switch && !pinned);
                let del_btn = icon_button(
                    parent,
                    c,
                    "trash",
                    MODEL_DEL_BASE + row_idx as isize,
                    rect(cw - 44., bottom_y + 16., 28., 28.),
                    13.5,
                    unsafe { NSFontWeightRegular },
                    &NSColor::secondaryLabelColor(),
                );
                del_btn.setToolTip(Some(&s("删除这个版本的文件")));
                del_btn.setEnabled(!busy_switch);
            }
        } else if let Some((dl_quant, done, total)) = active_dl
            && dl_quant == &item.quant
        {
            let pct = if *total > 0 {
                ((*done as f64 / *total as f64) * 100.0).min(100.0) as u64
            } else {
                0
            };
            let pct_lbl = label_styled(
                parent,
                &format!("{pct}%"),
                rect(cw - 134., bottom_y + 21., 52., 18.),
                12.5,
                unsafe { NSFontWeightMedium },
                &brand_text_color(),
            );
            pct_lbl.setAlignment(NSTextAlignment::Right);
            soft_button(
                parent,
                c,
                "暂停",
                MODEL_STOP,
                rect(cw - 76., bottom_y + 16., 58., 28.),
                false,
            );
            return Some(pct_lbl);
        } else if item.partial > 0 {
            let pct = if item.size > 0 {
                ((item.partial as f64 / item.size as f64) * 100.0).min(99.0) as u64
            } else {
                0
            };
            let (_, cont_btn) = soft_button(
                parent,
                c,
                &format!("继续 {pct}%"),
                MODEL_DL_BASE + row_idx as isize,
                rect(cw - 128., bottom_y + 16., 78., 28.),
                true,
            );
            set_soft_button_enabled(&cont_btn, active_dl.is_none());
            let del_btn = icon_button(
                parent,
                c,
                "trash",
                MODEL_DEL_BASE + row_idx as isize,
                rect(cw - 44., bottom_y + 16., 28., 28.),
                13.5,
                unsafe { NSFontWeightRegular },
                &NSColor::secondaryLabelColor(),
            );
            del_btn.setToolTip(Some(&s("删掉下到一半的文件")));
            del_btn.setEnabled(active_dl.is_none());
        } else {
            let recommended = item.quant == "Q4_K_M";
            let (_, dl_btn) = soft_button(
                parent,
                c,
                "下载",
                MODEL_DL_BASE + row_idx as isize,
                rect(cw - 92., bottom_y + 16., 74., 28.),
                recommended,
            );
            set_soft_button_enabled(&dl_btn, active_dl.is_none());
        }
        None
    }

    fn fetch_remote_models(&mut self, rt: &Runtime) {
        if let Some(input) = &self.mirror_input {
            let text = input.stringValue().to_string();
            if !text.trim().is_empty() {
                self.mirror_value = text.trim().to_owned();
            }
        }
        let endpoint = self.mirror_value.clone();
        self.remote_error = None;
        self.remote_job.start(rt, |_| async move {
            Ok(Event::RemoteModels(download::list(&endpoint).await))
        });
        self.rebuild_models_ui();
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
        let ver = status["version"]
            .as_str()
            .unwrap_or(env!("CARGO_PKG_VERSION"));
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
            None => "将 AI Translate 拖进「应用程序」文件夹后才能设置",
            Some(2) => "请在「系统设置 → 通用 → 登录项」中允许 AI Translate",
            _ => "登录后自动常驻菜单栏，按快捷键即可随时划词翻译",
        };
        self.login_caption.setStringValue(&s(tip));
    }

    fn refresh_accessibility(&self) {
        let trusted = system::trusted();
        self.ax_granted_icon.setHidden(!trusted);
        self.ax_granted_label.setHidden(!trusted);
        self.ax_open_box.setHidden(trusted);
    }

    pub fn take_cache_invalidation(&mut self) -> bool {
        std::mem::take(&mut self.invalidate_memo)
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
            let icon_fg = if selected {
                NSColor::whiteColor()
            } else {
                NSColor::secondaryLabelColor()
            };
            let title_fg = if selected {
                NSColor::whiteColor()
            } else {
                NSColor::labelColor()
            };
            row.icon.setContentTintColor(Some(&icon_fg));
            row.title.setTextColor(Some(&title_fg));
            row.title.setFont(Some(&NSFont::systemFontOfSize_weight(
                13.5,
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
            set_soft_button_enabled(shortcut, true);
        }
        self.address.setStringValue(&s("http://127.0.0.1:8790"));
        self.update_service_status(&json!({
            "version": env!("CARGO_PKG_VERSION"),
            "model": {"state": "ready", "quant": "Q8_0"},
            "queue": {"pending": 0, "active": 0},
            "cache": {"entries": 6116}
        }));
        self.glossary.set("open source=开源\nlocal model=本地模型");
        self.loaded = Some(self.glossary.get());
        self.local_models = json!({
            "current": "Q8_0",
            "models": [
                {"quant": "Q8_0", "size": 2_050_000_000u64},
                {"quant": "Q4_K_M", "size": 1_312_164_352u64}
            ]
        });
        self.remote_models = Some(vec![
            json!({"quant": "IQ4_XS", "size": 1_070_000_000u64}),
            json!({"quant": "Q4_K_M", "size": 1_312_164_352u64}),
            json!({"quant": "Q5_K_M", "size": 1_480_000_000u64}),
            json!({"quant": "Q6_K", "size": 1_650_000_000u64}),
            json!({"quant": "Q8_0", "size": 2_050_000_000u64}),
        ]);
        self.rebuild_models_ui();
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

    pub fn show(&mut self, rt: &Runtime, host: Option<&HostInfo>, page: isize) {
        self.select(page);
        if page == SHORTCUTS {
            self.refresh_accessibility();
        }
        show(&self.window);
        if page == MODELS {
            if !self.job.running() {
                self.action(MODELS, rt, host, None);
            }
            if self.remote_models.is_none() && !self.remote_job.running() {
                self.fetch_remote_models(rt);
            }
        } else if !self.job.running() && page == GLOSSARY && self.loaded.is_none() {
            self.action(GLOSSARY, rt, host, None);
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
            self.shortcut_boxes[index].setBorderColor(&brand_color());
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
            self.shortcut_boxes[index].setFillColor(&keycap_bg_color());
            self.shortcut_boxes[index].setBorderColor(&keycap_border_color());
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
            if keys.is_registered(index)
                && current.as_ref().is_some_and(|existing| {
                    existing.key_code == combo.key_code && existing.modifiers == combo.modifiers
                })
            {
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
        self.enable(SAVE, ready && self.loaded.is_some());
        self.enable(RELOAD, ready);
    }

    pub fn action(
        &mut self,
        tag: isize,
        rt: &Runtime,
        host: Option<&HostInfo>,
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
            if tag == SHORTCUTS {
                self.refresh_accessibility();
            }
            if tag == MODELS {
                if self.remote_models.is_none() && !self.remote_job.running() {
                    self.fetch_remote_models(rt);
                }
                if self.job.running() {
                    return;
                }
            } else if tag != GLOSSARY || self.loaded.is_some() {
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
        if matches!(tag, KEY1 | KEY2) {
            if let Some(defaults) = defaults {
                self.record((tag - KEY1) as usize, defaults);
            }
            return;
        }
        if matches!(tag, RESET_KEY1 | RESET_KEY2) {
            return;
        }
        if tag == APPLY_MIRROR {
            if let Some(input) = &self.mirror_input {
                let text = input.stringValue().to_string().trim().to_owned();
                if text.is_empty() {
                    self.mirror_value = "https://huggingface.co".to_owned();
                    input.setStringValue(&s(&self.mirror_value));
                    if let Some(d) = defaults {
                        d.removeObjectForKey(&s("modelEndpoint"));
                    }
                } else {
                    match download::validate_mirror(&text) {
                        Ok(valid) => {
                            self.mirror_value = valid.clone();
                            input.setStringValue(&s(&valid));
                            if let Some(d) = defaults {
                                unsafe {
                                    d.setObject_forKey(Some(&s(&valid)), &s("modelEndpoint"));
                                }
                            }
                        }
                        Err(e) => {
                            self.message(&e);
                            return;
                        }
                    }
                }
            }
            self.fetch_remote_models(rt);
            return;
        }
        if tag == MODEL_STOP && self.downloading.is_some() {
            self.download_job.cancel();
            self.downloading = None;
            self.message("下载已暂停，可随时从断点继续。");
            self.rebuild_models_ui();
            self.set_buttons();
            return;
        }
        if (MODEL_DL_BASE..MODEL_STOP).contains(&tag) {
            if self.download_job.running() {
                return;
            }
            let idx = (tag - MODEL_DL_BASE) as usize;
            let Some(item) = self.model_rows.get(idx).cloned() else {
                return;
            };
            let endpoint = self.mirror_value.clone();
            let name = item.quant.clone();
            self.downloading = Some((name.clone(), item.partial, item.size));
            self.download_job.start(rt, |tx| async move {
                download::download(&endpoint, &runtime::home(), &name, tx).await?;
                Ok(Event::Downloaded(name))
            });
            self.message(&format!("正在下载 {}…", item.quant));
            self.rebuild_models_ui();
            self.set_buttons();
            return;
        }
        if (MODEL_DEL_BASE..MODEL_DL_BASE).contains(&tag) {
            let idx = (tag - MODEL_DEL_BASE) as usize;
            let Some(item) = self.model_rows.get(idx).cloned() else {
                return;
            };
            if !item.installed && item.partial > 0 {
                if self
                    .downloading
                    .as_ref()
                    .is_some_and(|(q, _, _)| q == &item.quant)
                {
                    return;
                }
                let alert = NSAlert::new(self.window.mtm());
                alert.setMessageText(&s(&format!("删掉 {} 下到一半的文件？", item.quant)));
                alert.setInformativeText(&s("删掉后需要从头下载。"));
                alert.addButtonWithTitle(&s("取消"));
                alert.addButtonWithTitle(&s("删除"));
                if alert.runModal() == NSAlertSecondButtonReturn {
                    let part = runtime::home()
                        .join("models")
                        .join(format!("Index-Translate-2B.{}.gguf.part", item.quant));
                    let _ = std::fs::remove_file(part);
                    self.rebuild_models_ui();
                }
                return;
            }
            if self.job.running() || item.in_use {
                return;
            }
            let Some(host) = host else {
                self.message("本机服务未连接");
                return;
            };
            let alert = NSAlert::new(self.window.mtm());
            alert.setMessageText(&s(&format!("删除 {}？", item.quant)));
            alert.setInformativeText(&s(&format!(
                "会删掉 {} 的模型文件，以后要用需重新下载。",
                format_bytes(item.size)
            )));
            alert.addButtonWithTitle(&s("取消"));
            alert.addButtonWithTitle(&s("删除"));
            if alert.runModal() != NSAlertSecondButtonReturn {
                return;
            }
            let client = host.client.clone();
            let name = item.quant;
            self.operation = tag;
            self.job.start(rt, |_| async move {
                client
                    .call(Method::DELETE, &format!("/api/models/{name}"), None)
                    .await
                    .map(Event::Models)
            });
            self.message("正在删除模型…");
            self.set_buttons();
            return;
        }
        if (MODEL_USE_BASE..MODEL_DEL_BASE).contains(&tag) {
            if self.job.running() {
                return;
            }
            let idx = (tag - MODEL_USE_BASE) as usize;
            let Some(item) = self.model_rows.get(idx).cloned() else {
                return;
            };
            if item.in_use || self.local_models["pinned"].as_bool().unwrap_or(false) {
                return;
            }
            let Some(host) = host else {
                self.message("本机服务未连接");
                return;
            };
            let client = host.client.clone();
            let name = item.quant.clone();
            self.switching = Some(name.clone());
            self.operation = tag;
            self.job.start(rt, |_| async move {
                client
                    .call(
                        Method::PUT,
                        "/api/models/current",
                        Some(json!({"quant": name})),
                    )
                    .await
                    .map(Event::Models)
            });
            self.message(&format!("正在切换到 {}…", item.quant));
            self.rebuild_models_ui();
            self.set_buttons();
            return;
        }

        // 本地同步动作不受异步任务（如模型下载/拉取列表）阻塞
        match tag {
            COPY_URL => {
                let Some(host) = host else {
                    self.message("本机服务未连接");
                    return;
                };
                system::copy(&host.client.address);
                self.message("已复制服务地址");
                return;
            }
            COPY_KEY => {
                let Some(host) = host else {
                    self.message("本机服务未连接");
                    return;
                };
                match host.client.key() {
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
                let Some(host) = host else {
                    self.message("本机服务未连接");
                    return;
                };
                let alert = NSAlert::new(self.window.mtm());
                alert.setMessageText(&s("安装命令行工具 ait？"));
                alert.setInformativeText(&s(
                    "将在 ~/.local/bin/ait 创建或更新启动脚本，非本应用创建的文件不会被覆盖。",
                ));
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
            _ => {}
        }

        if self.job.running() || tag == TARGET {
            return;
        }
        let Some(host) = host else {
            self.message("本机服务未连接");
            return;
        };
        let client = host.client.clone();
        self.operation = tag;
        match tag {
            GLOSSARY | RELOAD => {
                let dirty = self
                    .loaded
                    .as_ref()
                    .is_some_and(|old| *old != self.glossary.get());
                if dirty {
                    if tag == GLOSSARY {
                        self.message("术语表有未保存的修改，请先保存。");
                        return;
                    }
                    let alert = NSAlert::new(self.window.mtm());
                    alert.setMessageText(&s("放弃未保存的修改并重新读取术语表？"));
                    alert.setInformativeText(&s("当前编辑区里尚未保存的内容将会丢失。"));
                    alert.addButtonWithTitle(&s("取消"));
                    alert.addButtonWithTitle(&s("重新读取"));
                    if alert.runModal() != NSAlertSecondButtonReturn {
                        return;
                    }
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
        self.cancel_recording(defaults);
        if tag == RESET_KEY1 {
            self.reset_hotkey(0, keys, defaults);
        } else if tag == RESET_KEY2 {
            self.reset_hotkey(1, keys, defaults);
        }
    }

    pub fn tick(
        &mut self,
        rt: &Runtime,
        host: Option<&HostInfo>,
        defaults: Option<&NSUserDefaults>,
    ) {
        if self.recording.is_some()
            && !self.window.isKeyWindow()
            && let Some(defaults) = defaults
        {
            self.cancel_recording(defaults);
        }
        while let Some(event) = self.remote_job.receive() {
            if let Event::RemoteModels(result) = event {
                match result {
                    Ok(list) => {
                        self.remote_models = Some(list);
                        self.remote_error = None;
                    }
                    Err(e) => {
                        self.remote_error = Some(e);
                    }
                }
                self.rebuild_models_ui();
            }
        }
        // 独立的模型下载任务循环：原地更新百分比标签，避免频繁销毁重建整个模型页
        while let Some(event) = self.download_job.receive() {
            match event {
                Event::Downloaded(name) => {
                    self.downloading = None;
                    self.message(&format!("{name} 已下载并校验通过"));
                    self.rebuild_models_ui();
                    if let Some(host) = host
                        && !self.job.running()
                    {
                        self.keep_message_on_models = true;
                        let client = host.client.clone();
                        self.operation = MODELS;
                        self.job.start(rt, |_| async move {
                            client
                                .call(Method::GET, "/api/models", None)
                                .await
                                .map(Event::Models)
                        });
                    }
                }
                Event::DownloadProgress(done, total) => {
                    let info = if let Some((q, d, t)) = &mut self.downloading {
                        *d = done;
                        *t = total;
                        Some(q.clone())
                    } else {
                        None
                    };
                    if let Some(q) = info {
                        let pct = (done * 100).checked_div(total).unwrap_or(0);
                        self.message(&format!(
                            "正在下载 {q}：{pct}%（{} / {}）",
                            format_bytes(done),
                            format_bytes(total)
                        ));
                        if let Some(lbl) = &self.download_pct_label {
                            lbl.setStringValue(&s(&format!("{pct}%")));
                        }
                    }
                }
                Event::Failed(error) => {
                    self.downloading = None;
                    self.rebuild_models_ui();
                    self.message(&error);
                }
                _ => {}
            }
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
                    self.invalidate_memo = true;
                    self.message("术语表已保存");
                }
                Event::Models(value) => {
                    let switched = self.switching.is_some();
                    self.local_models = value;
                    self.switching = None;
                    if switched {
                        self.invalidate_memo = true;
                    }
                    self.rebuild_models_ui();
                    if !std::mem::take(&mut self.keep_message_on_models) {
                        self.message("");
                    }
                }
                Event::Failed(error) => {
                    self.switching = None;
                    self.keep_message_on_models = false;
                    self.rebuild_models_ui();
                    self.message(&error);
                }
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

/// 关于页内容（设置第 6 页与独立关于窗口共用）：柔和品牌底座图标 + 产品名 + 极简 3 行信息卡 + 底部署名
pub fn build_about_content(parent: &NSView, width: f64, height: f64) {
    let mtm = parent.mtm();
    let card_w = (width - 56.).min(372.);
    let card_x = (width - card_w) / 2.;
    let block_h = 316.;
    let base_y = ((height - block_h) / 2.).max(44.);

    let halo = box_view(
        parent,
        rect((width - 102.) / 2., base_y + 214., 102., 102.),
        26.,
        &brand_soft_color(),
        None,
        0.,
    );
    let icon_img = app_icon_image(mtm);
    let icon = NSImageView::initWithFrame(mtm.alloc(), rect(10., 10., 82., 82.));
    icon.setImage(Some(&icon_img));
    icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    halo.contentView().unwrap().addSubview(&icon);

    let title = label_styled(
        parent,
        "AI Translate",
        rect(24., base_y + 174., width - 48., 30.),
        22.,
        unsafe { NSFontWeightBold },
        &NSColor::labelColor(),
    );
    title.setAlignment(NSTextAlignment::Center);
    title.setSelectable(true);

    let desc = label_styled(
        parent,
        "本地模型离线翻译，内容不出本机",
        rect(24., base_y + 148., width - 48., 19.),
        13.,
        unsafe { NSFontWeightRegular },
        &NSColor::secondaryLabelColor(),
    );
    desc.setAlignment(NSTextAlignment::Center);
    desc.setSelectable(true);

    let info_card = box_view(
        parent,
        rect(card_x, base_y + 12., card_w, 118.),
        12.,
        &card_bg_color(),
        Some(&card_border_color()),
        1.,
    );
    let version_text = app_version_text();
    let iv = info_card.contentView().unwrap();
    for (i, (k, v)) in [
        ("版本", version_text.as_str()),
        ("模型引擎", "Index-Translate-2B · llama.cpp"),
        ("运行方式", "Rust 原生 · Apple Silicon 离线"),
    ]
    .into_iter()
    .enumerate()
    {
        let row_y = 118. - 39.3 * (i as f64 + 1.);
        if i > 0 {
            divider(&iv, rect(16., row_y + 39.3, card_w - 32., 1.));
        }
        label_styled(
            &iv,
            k,
            rect(16., row_y + 10., 68., 18.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        let val = label_styled(
            &iv,
            v,
            rect(88., row_y + 10., card_w - 104., 18.),
            13.,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        val.setAlignment(NSTextAlignment::Right);
        val.setSelectable(true);
    }

    let credit = label_styled(
        parent,
        "Made by ListenerGao · MIT License",
        rect(24., 18., width - 48., 18.),
        12.,
        unsafe { NSFontWeightMedium },
        &NSColor::tertiaryLabelColor(),
    );
    credit.setAlignment(NSTextAlignment::Center);
    credit.setSelectable(true);
}

fn app_version_text() -> String {
    let info = objc2_foundation::NSBundle::mainBundle().infoDictionary();
    let read = |key: &str| -> Option<String> {
        let dict = info.as_ref()?;
        let obj = dict.objectForKey(&s(key))?;
        obj.downcast::<NSString>().ok().map(|v| v.to_string())
    };
    let ver =
        read("CFBundleShortVersionString").unwrap_or_else(|| env!("CARGO_PKG_VERSION").into());
    let build = read("CFBundleVersion").unwrap_or_else(|| "11".into());
    format!("V{ver} (Build {build})")
}
