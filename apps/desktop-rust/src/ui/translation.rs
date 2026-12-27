use super::*;
use objc2_app_kit::NSAutoresizingMaskOptions as Mask;

pub const TARGET: isize = 10;
pub const SWAP: isize = 11;
const SOURCE: isize = 12;
const CLEAR: isize = 13;
const COPY: isize = 14;
const RETRY: isize = 15;
pub const CARD_ACTION: isize = 20;
pub const SPEAK: isize = 20;
const PIN: isize = 21;
const CARD_COPY: isize = 22;
const CARD_TARGET: isize = 23;
const CARD_CLOSE: isize = 24;
pub const CARD_LAST: isize = 24;

pub struct Pane {
    pub window: Retained<NSWindow>,
    pub input: Editor,
    pub output: Editor,
    pub target: Retained<NSPopUpButton>,
    source: Option<Retained<NSPopUpButton>>,
    progress: Retained<NSTextField>,
    copy: Retained<NSButton>,
    // 仅主窗口使用
    source_count: Option<Retained<NSTextField>>,
    clear_btn: Option<Retained<NSButton>>,
    source_placeholder: Option<Retained<NSTextField>>,
    empty_hint: Option<Retained<NSView>>,
    error_banner: Option<(
        Retained<NSBox>,
        Retained<NSTextField>,
        Retained<NSTextField>,
    )>,
    source_card: Option<Retained<NSBox>>,
    result_card: Option<Retained<NSBox>>,
    lang_bar: Option<Retained<NSView>>,
    swap_btn: Option<Retained<NSButton>>,
    // 仅划词卡片使用
    card_dot: Option<Retained<NSBox>>,
    pin_btn: Option<Retained<NSButton>>,
    copied_until: Option<Instant>,
    // 翻译状态
    job: Job,
    translation: data::Translation,
    resolved_target: &'static str,
    previous: String,
    pending: Option<Instant>,
    scroll: (f64, f64),
    size: NSSize,
    anchors: (Vec<f64>, Vec<f64>),
    ranges: (Vec<NSRange>, Vec<NSRange>),
    selection: Option<(NSRange, NSRange)>,
    pub pinned: bool,
}

impl Pane {
    pub fn new(c: &Controller, card: bool, language: isize) -> Self {
        if card {
            Self::new_card(c, language)
        } else {
            Self::new_main(c, language)
        }
    }

    fn new_main(c: &Controller, language: isize) -> Self {
        let (width, height) = (920., 580.);
        let window = window_unified(c.mtm(), "AI Translate", width, height, true, false);
        window.setContentMinSize(NSSize::new(720., 440.));
        let view = window.contentView().unwrap();
        let mtm = c.mtm();

        // 一体化顶栏（高 44pt）：居中语言条 + 右上角品牌 Logo
        let bar_w = 242.;
        let lang_bar = NSView::initWithFrame(
            mtm.alloc(),
            rect((width - bar_w) / 2., height - 38., bar_w, 28.),
        );
        lang_bar.setAutoresizingMask(
            Mask::ViewMinXMargin | Mask::ViewMaxXMargin | Mask::ViewMinYMargin,
        );
        let (_, source) = pill_language_popup(&lang_bar, c, SOURCE, rect(0., 0., 100., 28.), true);
        let swap_btn = icon_button(
            &lang_bar,
            c,
            "arrow.left.arrow.right",
            SWAP,
            rect(108., 1., 26., 26.),
            11.,
            unsafe { NSFontWeightSemibold },
            &NSColor::tertiaryLabelColor(),
        );
        let (_, target) =
            pill_language_popup(&lang_bar, c, TARGET, rect(142., 0., 100., 28.), false);
        view.addSubview(&lang_bar);

        // 右上角 App 图标按钮（点开设置；不原地 setSize 以免缩小全局 applicationIconImage 单例）
        let logo_btn = unsafe {
            NSButton::buttonWithTitle_target_action(&s(""), Some(c), Some(sel!(action:)), mtm)
        };
        logo_btn.setBordered(false);
        logo_btn.setImagePosition(NSCellImagePosition::ImageOnly);
        logo_btn.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        let logo_img = app_icon_image(mtm);
        logo_btn.setImage(Some(&logo_img));
        logo_btn.setTag(SETTINGS);
        logo_btn.setFrame(rect(width - 42., height - 37., 26., 26.));
        logo_btn.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMinYMargin);
        logo_btn.setToolTip(Some(&s("设置（⌘,）")));
        view.addSubview(&logo_btn);

        // 左右两张 12pt 圆角卡片
        let card_w = (width - 40.) / 2.;
        let card_h = height - 62.;
        let source_card = box_view(
            &view,
            rect(14., 14., card_w, card_h),
            12.,
            &card_bg_color(),
            Some(&card_border_color()),
            1.,
        );
        let result_card = box_view(
            &view,
            rect(26. + card_w, 14., card_w, card_h),
            12.,
            &result_card_bg_color(),
            Some(&card_border_color()),
            1.,
        );

        // --- 左卡：原文 ---
        let sv = source_card.contentView().unwrap();
        let src_title = label_styled(
            &sv,
            "原文",
            rect(15., card_h - 28., 60., 18.),
            12.,
            unsafe { NSFontWeightSemibold },
            &NSColor::secondaryLabelColor(),
        );
        src_title.setAutoresizingMask(Mask::ViewMaxXMargin | Mask::ViewMinYMargin);

        let source_count = label_styled(
            &sv,
            "",
            rect(card_w - 120., card_h - 27., 76., 16.),
            11.,
            unsafe { NSFontWeightRegular },
            &NSColor::tertiaryLabelColor(),
        );
        source_count.setAlignment(NSTextAlignment::Right);
        source_count.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMinYMargin);

        let clear_btn = icon_button(
            &sv,
            c,
            "xmark.circle.fill",
            CLEAR,
            rect(card_w - 36., card_h - 30., 22., 22.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::tertiaryLabelColor(),
        );
        clear_btn.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMinYMargin);
        clear_btn.setToolTip(Some(&s("清空")));
        clear_btn.setHidden(true);

        // 占位提示先于透明输入框加入视图层，确保点击首行直接聚焦输入框
        let source_placeholder = label_styled(
            &sv,
            "粘贴或输入要翻译的文字，空行分段",
            rect(18., card_h - 62., card_w - 36., 22.),
            15.,
            unsafe { NSFontWeightRegular },
            &NSColor::tertiaryLabelColor(),
        );
        source_placeholder.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewMinYMargin);

        let input = Editor::file_drop(&sv, rect(4., 36., card_w - 8., card_h - 74.), true, c);
        input
            .scroll
            .setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);

        // 左卡底栏（34pt）：文件拖入提示 + 翻译 ⌘↩
        let file_icon = icon_view(
            &sv,
            "doc.badge.plus",
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
            rect(15., 10., 14., 14.),
        );
        file_icon.setAutoresizingMask(Mask::ViewMaxXMargin | Mask::ViewMaxYMargin);
        let file_hint = plain_button(
            &sv,
            c,
            "拖入 .md、.srt 文件可整份翻译",
            FILE,
            rect(32., 8., 210., 18.),
            11.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
            NSTextAlignment::Left,
        );
        file_hint.setAutoresizingMask(Mask::ViewMaxXMargin | Mask::ViewMaxYMargin);

        let translate_btn = plain_button(
            &sv,
            c,
            "翻译 ⌘↩",
            RETRY,
            rect(card_w - 76., 8., 62., 18.),
            11.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
            NSTextAlignment::Right,
        );
        translate_btn.setKeyEquivalent(&s("\r"));
        translate_btn.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
        translate_btn.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMaxYMargin);
        translate_btn.setToolTip(Some(&s("立即翻译")));

        // --- 右卡：译文 ---
        let rv = result_card.contentView().unwrap();
        let res_title = label_styled(
            &rv,
            "译文",
            rect(15., card_h - 28., 60., 18.),
            12.,
            unsafe { NSFontWeightSemibold },
            &NSColor::secondaryLabelColor(),
        );
        res_title.setAutoresizingMask(Mask::ViewMaxXMargin | Mask::ViewMinYMargin);

        let progress = label_styled(
            &rv,
            "",
            rect(card_w - 234., card_h - 27., 190., 16.),
            11.,
            unsafe { NSFontWeightRegular },
            &NSColor::tertiaryLabelColor(),
        );
        progress.setAlignment(NSTextAlignment::Right);
        progress.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMinYMargin);

        let copy = icon_button(
            &rv,
            c,
            "square.on.square",
            COPY,
            rect(card_w - 38., card_h - 30., 24., 22.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        copy.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMinYMargin);
        copy.setToolTip(Some(&s("复制全部译文")));
        copy.setEnabled(false);

        // 错误提示 Callout（默认隐藏）
        let err_box = box_view(
            &rv,
            rect(14., card_h - 102., card_w - 28., 60.),
            9.,
            &NSColor::systemRedColor().colorWithAlphaComponent(0.09),
            None,
            0.,
        );
        err_box.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewMinYMargin);
        let ev = err_box.contentView().unwrap();
        icon_view(
            &ev,
            "exclamationmark.triangle.fill",
            14.,
            unsafe { NSFontWeightSemibold },
            &NSColor::systemRedColor(),
            rect(12., 34., 16., 16.),
        );
        let err_title = label_styled(
            &ev,
            "",
            rect(34., 33., card_w - 74., 18.),
            13.,
            unsafe { NSFontWeightSemibold },
            &NSColor::labelColor(),
        );
        err_title.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewMinYMargin);
        let err_detail = label_styled(
            &ev,
            "",
            rect(34., 11., card_w - 74., 18.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        err_detail.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewMinYMargin);
        err_box.setHidden(true);

        let output = Editor::file_drop(&rv, rect(4., 14., card_w - 8., card_h - 52.), false, c);
        output
            .scroll
            .setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);

        // 空态提示（居中图标 + 文案）
        let empty_hint = NSView::initWithFrame(
            mtm.alloc(),
            rect((card_w - 160.) / 2., (card_h - 64.) / 2., 160., 64.),
        );
        empty_hint.setAutoresizingMask(
            Mask::ViewMinXMargin
                | Mask::ViewMaxXMargin
                | Mask::ViewMinYMargin
                | Mask::ViewMaxYMargin,
        );
        icon_view(
            &empty_hint,
            "character.bubble",
            28.,
            unsafe { NSFontWeightLight },
            &NSColor::quaternaryLabelColor(),
            rect(62., 26., 36., 34.),
        );
        let empty_lbl = label_styled(
            &empty_hint,
            "译文会显示在这里",
            rect(0., 2., 160., 18.),
            13.,
            unsafe { NSFontWeightRegular },
            &NSColor::quaternaryLabelColor(),
        );
        empty_lbl.setAlignment(NSTextAlignment::Center);
        rv.addSubview(&empty_hint);

        target.selectItemAtIndex(language);
        Self {
            window,
            input,
            output,
            target,
            source: Some(source),
            progress,
            copy,
            source_count: Some(source_count),
            clear_btn: Some(clear_btn),
            source_placeholder: Some(source_placeholder),
            empty_hint: Some(empty_hint),
            error_banner: Some((err_box, err_title, err_detail)),
            source_card: Some(source_card),
            result_card: Some(result_card),
            lang_bar: Some(lang_bar),
            swap_btn: Some(swap_btn),
            card_dot: None,
            pin_btn: None,
            copied_until: None,
            job: Job::default(),
            translation: Default::default(),
            resolved_target: "zh",
            previous: String::new(),
            pending: None,
            scroll: (0., 0.),
            size: view.bounds().size,
            anchors: Default::default(),
            ranges: Default::default(),
            selection: None,
            pinned: false,
        }
    }

    fn new_card(c: &Controller, language: isize) -> Self {
        // 对齐 docs/images/desktop-card.png：420px 宽，圆角 12pt，白底细描边
        let (width, height) = (420., 312.);
        let window = card_window(c.mtm(), width, height);
        let view = window.contentView().unwrap();
        let mtm = c.mtm();

        let shell = box_view(
            &view,
            rect(0., 0., width, height),
            12.,
            &card_bg_color(),
            Some(&card_line_color()),
            1.,
        );
        let root = shell.contentView().unwrap();

        // 顶部 44pt（y = 268..312）：「中→A」图标 + 翻译 + 胶囊目标语言 + 图钉 + 关闭
        let icon_img = translate_status_icon();
        let icon_holder =
            NSImageView::initWithFrame(mtm.alloc(), rect(14., height - 31., 20., 18.));
        icon_holder.setImage(Some(&icon_img));
        icon_holder.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        root.addSubview(&icon_holder);

        label_styled(
            &root,
            "翻译",
            rect(38., height - 32., 60., 20.),
            15.,
            unsafe { NSFontWeightSemibold },
            &NSColor::labelColor(),
        );

        let (_, target) = pill_language_popup(
            &root,
            c,
            CARD_TARGET,
            rect(width - 178., height - 36., 100., 28.),
            false,
        );
        let pin_btn = icon_button(
            &root,
            c,
            "pin",
            PIN,
            rect(width - 72., height - 37., 30., 30.),
            13.,
            unsafe { NSFontWeightMedium },
            &NSColor::secondaryLabelColor(),
        );
        pin_btn.setToolTip(Some(&s("固定：点别处不关闭")));

        let close_btn = icon_button(
            &root,
            c,
            "xmark",
            CARD_CLOSE,
            rect(width - 38., height - 37., 30., 30.),
            13.,
            unsafe { NSFontWeightMedium },
            &NSColor::secondaryLabelColor(),
        );
        close_btn.setKeyEquivalent(&s("\u{1b}"));
        close_btn.setToolTip(Some(&s("关闭（Esc）")));

        divider(&root, rect(0., height - 45., width, 1.));

        // 原文区（y = 160..267）：14pt 次色文字 + 左下角喇叭图标 + 细分割线
        let input = Editor::new(
            &root,
            rect(4., 188., width - 8., 74.),
            false,
            14.,
            3.,
            NSColor::secondaryLabelColor(),
        );
        let speak_btn = icon_button(
            &root,
            c,
            "speaker.wave.2",
            SPEAK,
            rect(10., 162., 28., 26.),
            13.,
            unsafe { NSFontWeightMedium },
            &NSColor::secondaryLabelColor(),
        );
        speak_btn.setToolTip(Some(&s("朗读原文")));

        divider(&root, rect(14., 158., width - 28., 1.));

        // 译文区（y = 41..157）：15pt 正文 + 左下角复制图标 + 细分割线
        let output = Editor::new(
            &root,
            rect(4., 70., width - 8., 82.),
            false,
            15.,
            4.,
            NSColor::labelColor(),
        );
        let copy = icon_button(
            &root,
            c,
            "square.on.square",
            CARD_COPY,
            rect(10., 44., 28., 26.),
            13.,
            unsafe { NSFontWeightMedium },
            &NSColor::secondaryLabelColor(),
        );
        copy.setToolTip(Some(&s("复制译文")));
        copy.setEnabled(false);

        divider(&root, rect(0., 40., width, 1.));

        // 底部 40pt（y = 0..40）：引擎状态胶囊（绿点 + Index-Translate-2B · 本机）+ 右侧 Esc 关闭
        let pill = box_view(
            &root,
            rect(14., 9., 178., 22.),
            11.,
            &NSColor::clearColor(),
            Some(&card_line_color()),
            1.,
        );
        let pv = pill.contentView().unwrap();
        let card_dot = status_dot(&pv, 10., 7.5, 7., &NSColor::systemGreenColor());
        label_styled(
            &pv,
            "Index-Translate-2B · 本机",
            rect(23., 3., 150., 16.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::labelColor(),
        );

        let progress = label_styled(
            &root,
            "Esc 关闭",
            rect(width - 206., 12., 192., 16.),
            11.,
            unsafe { NSFontWeightRegular },
            &NSColor::tertiaryLabelColor(),
        );
        progress.setAlignment(NSTextAlignment::Right);

        target.selectItemAtIndex(language);
        Self {
            window,
            input,
            output,
            target,
            source: None,
            progress,
            copy,
            source_count: None,
            clear_btn: None,
            source_placeholder: None,
            empty_hint: None,
            error_banner: None,
            source_card: None,
            result_card: None,
            lang_bar: None,
            swap_btn: None,
            card_dot: Some(card_dot),
            pin_btn: Some(pin_btn),
            copied_until: None,
            job: Job::default(),
            translation: Default::default(),
            resolved_target: "zh",
            previous: String::new(),
            pending: None,
            scroll: (0., 0.),
            size: view.bounds().size,
            anchors: Default::default(),
            ranges: Default::default(),
            selection: None,
            pinned: false,
        }
    }

    pub fn languages(&self) -> (&'static str, &'static str) {
        let source = self.source.as_ref().map_or(0, |v| v.indexOfSelectedItem());
        (
            data::language(source),
            data::language(self.target.indexOfSelectedItem()),
        )
    }

    fn refresh_chrome(&self) {
        let text = self.input.get();
        let has_input = !text.is_empty();
        if let Some(count) = &self.source_count {
            if has_input {
                count.setStringValue(&s(&format!("{} 字", text.chars().count())));
            } else {
                count.setStringValue(&s(""));
            }
        }
        if let Some(btn) = &self.clear_btn {
            btn.setHidden(!has_input);
        }
        if let Some(ph) = &self.source_placeholder {
            ph.setHidden(has_input);
        }
        if let Some(swap) = &self.swap_btn {
            let can_swap = self
                .source
                .as_ref()
                .is_some_and(|s| s.indexOfSelectedItem() > 0)
                && self.target.indexOfSelectedItem() > 0;
            swap.setEnabled(can_swap);
            let tint = if can_swap {
                NSColor::secondaryLabelColor()
            } else {
                NSColor::tertiaryLabelColor()
            };
            swap.setContentTintColor(Some(&tint));
        }
        if let Some(empty) = &self.empty_hint {
            let has_error = self
                .error_banner
                .as_ref()
                .is_some_and(|(b, _, _)| !b.isHidden());
            empty.setHidden(!self.output.get().is_empty() || has_error);
        }
    }

    fn set_error(&self, title: Option<&str>, detail: Option<&str>) {
        if let Some((box_v, t_lbl, d_lbl)) = &self.error_banner {
            if let Some(t) = title {
                t_lbl.setStringValue(&s(t));
                d_lbl.setStringValue(&s(detail.unwrap_or("")));
                box_v.setHidden(false);
                self.output.scroll.setHidden(true);
            } else {
                box_v.setHidden(true);
                self.output.scroll.setHidden(false);
            }
        }
        if let Some(dot) = &self.card_dot {
            let dot_color = if title.is_some() {
                NSColor::systemRedColor()
            } else {
                NSColor::systemGreenColor()
            };
            dot.setFillColor(&dot_color);
        }
        self.refresh_chrome();
    }

    pub fn set_card_error(&self, message: &str) {
        self.set_error(Some("取词失败"), Some(message));
        self.output.set(message);
        self.message("Esc 关闭");
    }

    pub fn clear_memo(&mut self) {
        self.translation.clear_memo();
    }

    pub fn message(&self, text: &str) {
        if self.source.is_none() && text.is_empty() {
            self.progress.setStringValue(&s("Esc 关闭"));
        } else {
            self.progress.setStringValue(&s(text));
        }
    }

    #[cfg(debug_assertions)]
    pub fn preview(&mut self, text: &str, error: bool) {
        self.preview_with_output(text, None, error);
    }

    pub fn preview_with_output(&mut self, text: &str, output: Option<&str>, error: bool) {
        self.input.set(text);
        self.previous = text.to_owned();
        self.pending = None;
        if error {
            self.set_error(
                Some("本机翻译服务未连接"),
                Some("请检查菜单栏服务状态，或点击「设置 → 翻译服务」重启服务。"),
            );
            self.output.set("");
            self.message("连接失败");
            return;
        }
        self.set_error(None, None);
        let (source, target) = self.languages();
        let resolved = data::resolve_target(source, target, text);
        self.resolved_target = resolved;
        let _ = self.translation.begin(text, source, resolved);
        let provided = output.and_then(|raw| data::paragraphs(raw).ok());
        for i in 0..self.translation.original.len() {
            let value = if let Some(line) = provided.as_ref().and_then(|v| v.get(i)) {
                line.as_str()
            } else if resolved == "en" {
                if i % 2 == 0 {
                    "A small step forward."
                } else {
                    "The first light of morning fell across the river."
                }
            } else if i % 2 == 0 {
                "向前迈了一小步。"
            } else {
                "清晨的第一缕阳光洒在河面上。"
            };
            self.translation.update(i, Ok(value.into()));
        }
        self.render(true);
        self.refresh_chrome();
    }

    pub fn clear(&mut self) {
        if self.pinned {
            self.action(PIN);
        }
        self.job.cancel();
        self.input.set("");
        self.output.set("");
        self.previous.clear();
        self.translation.original.clear();
        self.translation.result.clear();
        self.translation.errors.clear();
        self.translation.clear_memo();
        self.ranges = Default::default();
        self.anchors = Default::default();
        self.pending = None;
        self.copy.setEnabled(false);
        self.set_error(None, None);
        self.message("");
        self.refresh_chrome();
    }

    pub fn action(&mut self, tag: isize) {
        match tag {
            CLEAR => self.clear(),
            COPY | CARD_COPY if self.copy.isEnabled() && self.input.get() == self.previous => {
                system::copy(&self.translation.output(false));
                if let Some(img) = sf_icon("checkmark", 13., unsafe { NSFontWeightMedium }) {
                    self.copy.setImage(Some(&img));
                    self.copy
                        .setContentTintColor(Some(&NSColor::systemGreenColor()));
                }
                self.copied_until = Some(Instant::now() + Duration::from_millis(1500));
            }
            CARD_CLOSE => self.window.close(),
            PIN => {
                self.pinned = !self.pinned;
                if let Some(btn) = &self.pin_btn {
                    let sym = if self.pinned { "pin.fill" } else { "pin" };
                    if let Some(img) = sf_icon(sym, 13., unsafe { NSFontWeightMedium }) {
                        btn.setImage(Some(&img));
                    }
                    let tint = if self.pinned {
                        brand_color()
                    } else {
                        NSColor::secondaryLabelColor()
                    };
                    btn.setContentTintColor(Some(&tint));
                    btn.setToolTip(Some(&s(if self.pinned {
                        "取消固定"
                    } else {
                        "固定：点别处不关闭"
                    })));
                }
            }
            SWAP => {
                let Some(source) = &self.source else {
                    return;
                };
                let source_index = source.indexOfSelectedItem();
                let target_index = self.target.indexOfSelectedItem();
                if source_index == 0 || target_index == 0 {
                    self.message("请先选定具体的原文和目标语言");
                    return;
                }
                source.selectItemAtIndex(target_index);
                self.target.selectItemAtIndex(source_index);
                if self.copy.isEnabled() {
                    self.input.set(&self.translation.output(false));
                }
                self.refresh_chrome();
                self.schedule(Duration::ZERO);
            }
            RETRY => {
                self.translation.clear_memo();
                self.refresh_chrome();
                self.schedule(Duration::ZERO);
            }
            SOURCE | TARGET | CARD_TARGET => {
                self.refresh_chrome();
                self.schedule(Duration::ZERO);
            }
            _ => {}
        }
    }

    pub fn schedule(&mut self, delay: Duration) {
        self.job.cancel();
        self.copy.setEnabled(false);
        self.set_error(None, None);
        self.output.set("");
        self.previous = self.input.get();
        self.ranges = Default::default();
        self.input.highlight(&[], &[], NSRange::new(0, 0));
        self.anchors = Default::default();
        self.pending = (!self.previous.trim().is_empty()).then(|| Instant::now() + delay);
        self.message(if self.pending.is_some() {
            if self.source.is_none() {
                "翻译中…"
            } else {
                "准备翻译…"
            }
        } else {
            ""
        });
        self.refresh_chrome();
    }

    fn begin(&mut self, rt: &Runtime, host: Option<&HostInfo>) {
        let (source, target) = self.languages();
        let resolved = data::resolve_target(source, target, &self.previous);
        self.resolved_target = resolved;
        let segments = match self.translation.begin(&self.previous, source, resolved) {
            Ok(value) => value,
            Err(e) => {
                self.set_error(Some("无法翻译"), Some(&e));
                self.message(&e);
                return;
            }
        };
        if segments.is_empty() {
            self.render(true);
            return;
        }
        let Some(host) = host else {
            self.set_error(
                Some("本机翻译服务未连接"),
                Some("请检查菜单栏状态或在设置中重启服务。"),
            );
            self.message("本机服务未连接");
            return;
        };
        let client = host.client.clone();
        self.job.start(rt, |tx| async move {
            client.translate(segments, source, resolved, tx).await?;
            Ok(Event::Finished)
        });
        self.render(false);
    }

    fn render(&mut self, finished: bool) {
        let done = self.translation.done();
        let total = self.translation.original.len();
        let old = self.output.offset();
        self.output.set(&self.translation.output(true));
        self.output.scroll_to(old);
        self.scroll.1 = self.output.offset();
        self.copy.setEnabled(finished && done > 0);
        let auto_prefix = if self.languages().1 == "auto" {
            format!("译为{} · ", data::language_name(self.resolved_target))
        } else {
            String::new()
        };
        if self.source.is_none() {
            self.message(&if finished {
                format!("{auto_prefix}Esc 关闭")
            } else {
                format!("{auto_prefix}翻译中…")
            });
        } else if finished {
            self.message(&if done == total {
                format!("{auto_prefix}{total} 段")
            } else {
                format!("{auto_prefix}{} 段失败，可重试", total - done)
            });
        } else {
            self.message(&format!("{auto_prefix}{done}/{total}"));
        }
        self.anchors = Default::default();
        self.ranges = Default::default();
        self.selection = None;
        self.refresh_chrome();
    }

    fn sync(&mut self) {
        let size = self.window.contentView().unwrap().bounds().size;
        if size != self.size {
            self.size = size;
            let card_w = (size.width - 40.) / 2.;
            let card_h = size.height - 62.;
            if let Some(sc) = &self.source_card {
                sc.setFrame(rect(14., 14., card_w, card_h));
            }
            if let Some(rc) = &self.result_card {
                rc.setFrame(rect(26. + card_w, 14., card_w, card_h));
            }
            if let Some(bar) = &self.lang_bar {
                bar.setFrame(rect((size.width - 242.) / 2., size.height - 38., 242., 28.));
            }
            self.anchors = Default::default();
        }
        let offsets = (self.input.offset(), self.output.offset());
        if self.pending.is_some() || self.translation.original.is_empty() {
            return;
        }
        let selected = (
            self.input.text.selectedRange(),
            self.output.text.selectedRange(),
        );
        let scrolling = self.scroll != offsets;
        if self.selection == Some(selected) && !scrolling {
            return;
        }
        if self.ranges.0.is_empty() {
            self.ranges.0 = self.input.ranges(&self.translation.original);
            let values = self
                .translation
                .result
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    v.clone()
                        .or_else(|| self.translation.errors[i].clone())
                        .unwrap_or("翻译中…".into())
                })
                .collect::<Vec<_>>();
            self.ranges.1 = self.output.ranges(&values);
        }
        if self.selection != Some(selected) {
            self.output
                .highlight(&self.ranges.1, &self.ranges.0, selected.0);
            self.input
                .highlight(&self.ranges.0, &self.ranges.1, selected.1);
            self.selection = Some(selected);
        }
        if !scrolling {
            return;
        }
        if self.anchors.0.is_empty() {
            self.anchors.0 = self.input.anchors(&self.ranges.0);
            self.anchors.1 = self.output.anchors(&self.ranges.1);
        }
        let (from, to, src, dest) = if self.scroll.0 != offsets.0 {
            (&self.input, &self.output, &self.anchors.0, &self.anchors.1)
        } else {
            (&self.output, &self.input, &self.anchors.1, &self.anchors.0)
        };
        to.scroll_to(data::scroll_position(
            from.offset(),
            src,
            dest,
            from.extent(),
            to.extent(),
        ));
        self.scroll = (self.input.offset(), self.output.offset());
    }

    pub fn tick(&mut self, rt: &Runtime, host: Option<&HostInfo>) {
        if self.copied_until.is_some_and(|t| Instant::now() >= t) {
            self.copied_until = None;
            if let Some(img) = sf_icon("square.on.square", 13., unsafe { NSFontWeightRegular }) {
                self.copy.setImage(Some(&img));
                self.copy
                    .setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            }
        }
        if self.input.get() != self.previous {
            self.schedule(if self.source.is_none() {
                Duration::ZERO
            } else {
                Duration::from_millis(480)
            });
        }
        if self.pending.is_some_and(|when| Instant::now() >= when) {
            self.pending = None;
            self.begin(rt, host);
        }
        let mut changed = false;
        while let Some(event) = self.job.receive() {
            match event {
                Event::Row(i, result) => {
                    self.translation.update(i, result);
                    changed = true;
                }
                Event::Finished => {
                    self.render(true);
                    changed = false;
                }
                Event::Failed(e) => {
                    self.set_error(Some("翻译失败"), Some(&e));
                    self.message(&e);
                    if self.source.is_none() {
                        self.output.set(&e);
                    }
                    changed = false;
                }
                _ => {}
            }
        }
        if changed {
            self.render(false);
        }
        if self.source.is_some() {
            self.sync();
        }
    }
}

// MARK: 文件翻译卡片（对齐 FileJobCard.swift）

pub const FILE_ACTION: isize = 30;
const TRANSLATE: isize = 30;
const CANCEL: isize = 31;
const SAVE: isize = 32;
const BILINGUAL: isize = 33;
pub const FILE_LAST: isize = 33;

pub struct FilePane {
    window: Retained<NSWindow>,
    title: Retained<NSTextField>,
    subtitle: Retained<NSTextField>,
    progress: Retained<NSTextField>,
    bilingual: Retained<NSSwitch>,
    translate: Retained<NSButton>,
    cancel: Retained<NSButton>,
    save: Retained<NSButton>,
    doc: Option<data::Document>,
    languages: (&'static str, &'static str),
    result: Option<String>,
    job: Job,
}

impl FilePane {
    pub fn new(c: &Controller, defaults: Option<&NSUserDefaults>) -> Self {
        let (w, h) = (470., 294.);
        let window = window_unified(c.mtm(), "翻译文件", w, h, false, true);
        let view = window.contentView().unwrap();
        let mtm = c.mtm();

        // 顶部图标（42×42 品牌蓝圆角方块 + 白色文档图标）与标题
        let badge = box_view(
            &view,
            rect(24., h - 78., 42., 42.),
            10.,
            &brand_color(),
            None,
            0.,
        );
        icon_view(
            &badge.contentView().unwrap(),
            "doc.text",
            19.,
            unsafe { NSFontWeightMedium },
            &NSColor::whiteColor(),
            rect(9., 9., 24., 24.),
        );
        let title = label_styled(
            &view,
            "",
            rect(78., h - 57., w - 102., 20.),
            15.,
            unsafe { NSFontWeightSemibold },
            &NSColor::labelColor(),
        );
        let subtitle = label_styled(
            &view,
            "",
            rect(78., h - 76., w - 102., 16.),
            12.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );

        // 分组卡片 1：双语开关
        let g1 = box_view(
            &view,
            rect(24., 138., w - 48., 58.),
            10.,
            &group_fill_color(),
            None,
            0.,
        );
        let g1v = g1.contentView().unwrap();
        label_styled(
            &g1v,
            "双语",
            rect(14., 31., 180., 18.),
            13.,
            unsafe { NSFontWeightMedium },
            &NSColor::labelColor(),
        );
        label_styled(
            &g1v,
            "每段原文后面接译文（字幕原文在上、译文在下）",
            rect(14., 11., 320., 15.),
            11.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        let bilingual = NSSwitch::initWithFrame(mtm.alloc(), rect(w - 100., 17., 38., 22.));
        unsafe {
            bilingual.setTarget(Some(c));
            bilingual.setAction(Some(sel!(action:)));
        }
        bilingual.setTag(BILINGUAL);
        if defaults.is_some_and(|d| d.boolForKey(&s("bilingual"))) {
            bilingual.setState(NSControlStateValueOn);
        }
        g1v.addSubview(&bilingual);

        // 分组卡片 2：输出与进度
        let g2 = box_view(
            &view,
            rect(24., 68., w - 48., 58.),
            10.,
            &group_fill_color(),
            None,
            0.,
        );
        let g2v = g2.contentView().unwrap();
        icon_view(
            &g2v,
            "arrow.down.doc",
            15.,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
            rect(14., 21., 18., 18.),
        );
        let progress = wrapping_label(
            &g2v,
            "",
            rect(40., 10., w - 102., 38.),
            12.,
            &NSColor::secondaryLabelColor(),
        );

        // 底部按钮行（右侧对齐，软圆角按钮）
        let (_, cancel) = soft_button(&view, c, "取消", CANCEL, rect(148., 20., 72., 28.), false);
        let (_, save) = soft_button(
            &view,
            c,
            "保存译文…",
            SAVE,
            rect(228., 20., 104., 28.),
            false,
        );
        let (_, translate) = soft_button(
            &view,
            c,
            "开始翻译",
            TRANSLATE,
            rect(340., 20., 106., 28.),
            true,
        );
        set_soft_button_enabled(&save, false);
        set_soft_button_enabled(&cancel, false);

        Self {
            window,
            title,
            subtitle,
            progress,
            bilingual,
            translate,
            cancel,
            save,
            doc: None,
            languages: ("auto", "zh"),
            result: None,
            job: Job::default(),
        }
    }

    pub fn preview(&self) -> &NSWindow {
        self.title.setStringValue(&s("Travel notes.md"));
        self.subtitle
            .setStringValue(&s("Markdown · 翻译成简体中文"));
        self.progress
            .setStringValue(&s("正在翻译 · 12 / 30 段（插件的翻译优先，文件排在后面）"));
        set_soft_button_enabled(&self.translate, false);
        set_soft_button_enabled(&self.cancel, true);
        &self.window
    }

    fn reset(&mut self) {
        self.job.cancel();
        self.result = None;
        set_soft_button_enabled(&self.translate, self.doc.is_some());
        self.bilingual.setEnabled(true);
        set_soft_button_enabled(&self.cancel, false);
        set_soft_button_enabled(&self.save, false);
    }

    pub fn open(&mut self, languages: (&'static str, &'static str)) {
        if self.job.running() {
            show(&self.window);
            return;
        }
        let panel = NSOpenPanel::openPanel(self.window.mtm());
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let Some(path) = panel.URL().and_then(|u| u.path()) else {
            return;
        };
        self.load(PathBuf::from(path.to_string()), languages);
    }

    pub fn load(&mut self, path: PathBuf, languages: (&'static str, &'static str)) -> bool {
        if self.job.running() {
            return false;
        }
        self.reset();
        self.title
            .setStringValue(&s(&path.file_name().unwrap_or_default().to_string_lossy()));
        self.doc = match data::Document::read(&path) {
            Ok(doc) => {
                let resolved = data::resolve_target(languages.0, languages.1, &doc.text);
                self.languages = (languages.0, resolved);
                let target_name = data::language_name(resolved);
                let kind = if doc.format == "srt" {
                    "SRT 字幕"
                } else {
                    "Markdown"
                };
                let label = if languages.1 == "auto" {
                    format!("{kind} · 自动译为{target_name}")
                } else {
                    format!("{kind} · 翻译成{target_name}")
                };
                self.subtitle.setStringValue(&s(&label));
                let out = doc.output(resolved);
                self.progress.setStringValue(&s(&format!(
                    "建议输出到 {}\n点击「开始翻译」处理文档。",
                    out.file_name().unwrap_or_default().to_string_lossy()
                )));
                set_soft_button_enabled(&self.translate, true);
                Some(doc)
            }
            Err(e) => {
                self.languages = (
                    languages.0,
                    if languages.1 == "auto" {
                        "zh"
                    } else {
                        languages.1
                    },
                );
                self.subtitle.setStringValue(&s("不支持的文件格式"));
                set_soft_button_enabled(&self.translate, false);
                self.progress.setStringValue(&s(&e));
                None
            }
        };
        show(&self.window);
        self.doc.is_some()
    }

    pub fn cancel(&mut self) {
        if self.job.running() {
            self.reset();
            self.progress.setStringValue(&s("已取消"));
        }
    }

    pub fn action(
        &mut self,
        tag: isize,
        rt: &Runtime,
        host: Option<&HostInfo>,
        defaults: Option<&NSUserDefaults>,
    ) {
        let bilingual = self.bilingual.state() == NSControlStateValueOn;
        match tag {
            BILINGUAL => {
                if let Some(d) = defaults {
                    d.setBool_forKey(bilingual, &s("bilingual"));
                }
                self.reset();
                self.progress
                    .setStringValue(&s("已更新双语选项，点击「开始翻译」"));
            }
            CANCEL => {
                self.reset();
                self.progress.setStringValue(&s("已取消"));
            }
            TRANSLATE => {
                let Some(doc) = self.doc.clone() else {
                    return;
                };
                let Some(host) = host else {
                    self.progress.setStringValue(&s("本机服务未连接"));
                    return;
                };
                let client = host.client.clone();
                let (source, target) = self.languages;
                self.reset();
                set_soft_button_enabled(&self.translate, false);
                self.bilingual.setEnabled(false);
                set_soft_button_enabled(&self.cancel, true);
                self.progress.setStringValue(&s("正在翻译…"));
                self.job.start(rt, |tx| async move {
                    client.document(doc, source, target, bilingual, tx).await?;
                    Ok(Event::Finished)
                });
            }
            SAVE => {
                let (Some(doc), Some(text)) = (&self.doc, &self.result) else {
                    return;
                };
                let panel = NSSavePanel::savePanel(self.window.mtm());
                let suggested = doc.output(self.languages.1);
                panel.setNameFieldStringValue(&s(&suggested
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()));
                if let Some(dir) = suggested.parent() {
                    panel
                        .setDirectoryURL(Some(&NSURL::fileURLWithPath(&s(&dir.to_string_lossy()))));
                }
                if panel.runModal() != NSModalResponseOK {
                    return;
                }
                let Some(path) = panel.URL().and_then(|u| u.path()) else {
                    return;
                };
                let path = PathBuf::from(path.to_string());
                let result = if path == doc.source
                    || path.canonicalize().ok() == doc.source.canonicalize().ok() && path.exists()
                {
                    Err("请选择其他文件名".into())
                } else {
                    data::save_text(&path, text, true)
                };
                self.progress
                    .setStringValue(&s(&result.err().unwrap_or_else(|| "译文已保存".into())));
            }
            _ => {}
        }
    }

    pub fn tick(&mut self) {
        if !self.window.isVisible() && self.job.running() {
            self.reset();
            return;
        }
        while let Some(event) = self.job.receive() {
            match event {
                Event::Progress(done, total) => self
                    .progress
                    .setStringValue(&s(&format!("正在翻译 · {done} / {total} 段"))),
                Event::File(text, failed) => {
                    self.result = Some(text);
                    let message = if failed.is_empty() {
                        "翻译完成，点击「保存译文…」写入文件。".to_string()
                    } else {
                        format!(
                            "{} 处失败，已保留原文（首处在第 {} 行）",
                            failed.len(),
                            failed[0]
                        )
                    };
                    self.progress.setStringValue(&s(&message));
                }
                Event::Finished => {
                    set_soft_button_enabled(&self.save, self.result.is_some());
                    set_soft_button_enabled(&self.translate, true);
                    set_soft_button_enabled(&self.cancel, false);
                    self.bilingual.setEnabled(true);
                }
                Event::Failed(e) => {
                    self.reset();
                    self.progress.setStringValue(&s(&e));
                }
                _ => {}
            }
        }
    }
}
