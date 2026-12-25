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
    job: Job,
    translation: data::Translation,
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
        let (width, height) = if card { (420., 300.) } else { (920., 580.) };
        let window = if card {
            card_window(c.mtm(), width, height)
        } else {
            window(c.mtm(), "AI Translate", width, height, true)
        };
        let view = window.contentView().unwrap();
        let (input, output, source, target, progress, copy) = if card {
            let target = language_popup(&view, c, CARD_TARGET, rect(12., 257., 126., 32.), false);
            let progress = label(&view, "", rect(146., 260., 254., 23.), 12.);
            let input = Editor::new(&view, rect(14., 166., 392., 82.), false, 15.);
            let output = Editor::new(&view, rect(14., 53., 392., 104.), false, 17.);
            button(&view, c, "朗读原文", SPEAK, rect(12., 12., 102., 32.));
            let copy = button(&view, c, "复制译文", CARD_COPY, rect(116., 12., 102., 32.));
            button(&view, c, "固定", PIN, rect(220., 12., 82., 32.));
            button(&view, c, "关闭", CARD_CLOSE, rect(304., 12., 102., 32.))
                .setKeyEquivalent(&s("\u{1b}"));
            (input, output, None, target, progress, copy)
        } else {
            let source = language_popup(&view, c, SOURCE, rect(18., 528., 144., 34.), true);
            let swap = button(&view, c, "⇄", SWAP, rect(168., 528., 52., 34.));
            swap.setAutoresizingMask(Mask::ViewMaxXMargin | Mask::ViewMinYMargin);
            let target = language_popup(&view, c, TARGET, rect(224., 528., 144., 34.), false);
            for (title, tag, x, w) in [
                ("清空", CLEAR, 554., 76.),
                ("翻译文件…", FILE, 634., 114.),
                ("设置…", SETTINGS, 752., 76.),
                ("重试", RETRY, 832., 70.),
            ] {
                let button = button(&view, c, title, tag, rect(x, 528., w, 34.));
                button.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMinYMargin);
                if tag == RETRY {
                    button.setKeyEquivalent(&s("\r"));
                    button.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
                }
            }
            let input = Editor::file_drop(&view, rect(20., 56., 432., 458.), true, c);
            let output = Editor::file_drop(&view, rect(468., 56., 432., 458.), false, c);
            let progress = label(&view, "", rect(374., 532., 173., 24.), 12.);
            progress.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewMinYMargin);
            source.setAutoresizingMask(Mask::ViewMaxXMargin | Mask::ViewMinYMargin);
            target.setAutoresizingMask(Mask::ViewMaxXMargin | Mask::ViewMinYMargin);
            let copy = button(&view, c, "复制译文", COPY, rect(792., 8., 110., 32.));
            copy.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMaxYMargin);
            (input, output, Some(source), target, progress, copy)
        };
        target.selectItemAtIndex(language - 1);
        copy.setEnabled(false);
        Self {
            window,
            input,
            output,
            source,
            target,
            progress,
            copy,
            job: Job::default(),
            translation: Default::default(),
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
            data::language(self.target.indexOfSelectedItem() + 1),
        )
    }
    pub fn message(&self, text: &str) {
        self.progress.setStringValue(&s(text));
    }
    pub fn preview(&mut self, text: &str, error: bool) {
        self.input.set(text);
        self.previous = text.to_owned();
        self.pending = None;
        if error {
            self.message("连接失败，请重试");
            self.output.set("本机翻译服务连接失败，请检查服务状态。");
            return;
        }
        let _ = self.translation.begin(text, "auto", "zh");
        for i in 0..self.translation.original.len() {
            let value = if i % 2 == 0 {
                "向前迈了一小步。"
            } else {
                "清晨的第一缕阳光洒在河面上。"
            };
            self.translation.update(i, Ok(value.into()));
        }
        self.render(true);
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
        self.ranges = Default::default();
        self.anchors = Default::default();
        self.pending = None;
        self.copy.setEnabled(false);
        self.message("");
    }

    pub fn action(&mut self, tag: isize) {
        match tag {
            CLEAR => self.clear(),
            COPY | CARD_COPY if self.copy.isEnabled() && self.input.get() == self.previous => {
                system::copy(&self.translation.output(false));
            }
            CARD_CLOSE => self.window.close(),
            PIN => {
                self.pinned = !self.pinned;
                let button = self
                    .window
                    .contentView()
                    .unwrap()
                    .viewWithTag(PIN)
                    .unwrap()
                    .downcast::<NSButton>()
                    .unwrap();
                button.setTitle(&s(if self.pinned {
                    "取消固定"
                } else {
                    "固定"
                }));
            }
            SWAP => {
                let Some(source) = &self.source else {
                    return;
                };
                let index = source.indexOfSelectedItem();
                if index == 0 {
                    self.message("请先选定原文语言");
                    return;
                }
                source.selectItemAtIndex(self.target.indexOfSelectedItem() + 1);
                self.target.selectItemAtIndex(index - 1);
                if self.copy.isEnabled() {
                    self.input.set(&self.translation.output(false));
                }
                self.schedule(Duration::ZERO);
            }
            SOURCE | TARGET | CARD_TARGET | RETRY => self.schedule(Duration::ZERO),
            _ => {}
        }
    }

    pub fn schedule(&mut self, delay: Duration) {
        self.job.cancel();
        self.copy.setEnabled(false);
        self.output.set("");
        self.previous = self.input.get();
        self.ranges = Default::default();
        self.input.highlight(&[], &[], NSRange::new(0, 0));
        self.anchors = Default::default();
        self.pending = (!self.previous.trim().is_empty()).then(|| Instant::now() + delay);
        self.message(if self.pending.is_some() {
            "准备翻译…"
        } else {
            ""
        });
    }

    fn begin(&mut self, rt: &Runtime, host: Option<&Host>) {
        let (source, target) = self.languages();
        let segments = match self.translation.begin(&self.previous, source, target) {
            Ok(value) => value,
            Err(e) => {
                self.message(&e);
                return;
            }
        };
        if segments.is_empty() {
            self.render(true);
            return;
        }
        let Some(host) = host else {
            self.message("本机服务未连接");
            return;
        };
        let client = host.client.clone();
        self.job.start(rt, |tx| async move {
            client.translate(segments, source, target, tx).await?;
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
        self.copy.setEnabled(finished && done > 0);
        if finished {
            self.message(&if done == total {
                format!("已完成 · {total} 段")
            } else {
                format!("{} 段失败，可重试", total - done)
            });
        } else {
            self.message(&format!("翻译中 · {done} / {total}"));
        }
        self.anchors = Default::default();
        self.ranges = Default::default();
        self.selection = None;
    }

    fn sync(&mut self) {
        let size = self.window.contentView().unwrap().bounds().size;
        if size != self.size {
            self.size = size;
            let width = (size.width - 56.) / 2.;
            self.input
                .scroll
                .setFrame(rect(20., 56., width, size.height - 122.));
            self.output
                .scroll
                .setFrame(rect(36. + width, 56., width, size.height - 122.));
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

    pub fn tick(&mut self, rt: &Runtime, host: Option<&Host>) {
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
                    self.message(&e);
                    self.output.set(&e);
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

pub const FILE_ACTION: isize = 30;
const TRANSLATE: isize = 30;
const CANCEL: isize = 31;
const SAVE: isize = 32;
const BILINGUAL: isize = 33;
pub const FILE_LAST: isize = 33;

pub struct FilePane {
    window: Retained<NSWindow>,
    title: Retained<NSTextField>,
    progress: Retained<NSTextField>,
    bilingual: Retained<NSButton>,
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
        let window = window(c.mtm(), "翻译文件", 486., 202., false);
        let view = window.contentView().unwrap();
        let title = label(&view, "", rect(20., 148., 446., 34.), 18.);
        let bilingual = button(
            &view,
            c,
            "保留原文（双语）",
            BILINGUAL,
            rect(20., 112., 250., 26.),
        );
        bilingual.setButtonType(NSButtonType::Switch);
        if defaults.is_some_and(|d| d.boolForKey(&s("bilingual"))) {
            bilingual.setState(NSControlStateValueOn);
        }
        let progress = label(&view, "", rect(20., 73., 446., 28.), 13.);
        let translate = button(&view, c, "开始翻译", TRANSLATE, rect(20., 18., 108., 34.));
        let cancel = button(&view, c, "取消", CANCEL, rect(132., 18., 86., 34.));
        let save = button(&view, c, "保存译文…", SAVE, rect(347., 18., 118., 34.));
        save.setEnabled(false);
        cancel.setEnabled(false);
        Self {
            window,
            title,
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
        self.progress.setStringValue(&s("正在翻译 · 12 / 30 段"));
        self.translate.setEnabled(false);
        self.cancel.setEnabled(true);
        &self.window
    }
    fn reset(&mut self) {
        self.job.cancel();
        self.result = None;
        self.translate.setEnabled(true);
        self.bilingual.setEnabled(true);
        self.cancel.setEnabled(false);
        self.save.setEnabled(false);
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
        self.languages = languages;
        self.title
            .setStringValue(&s(&path.file_name().unwrap_or_default().to_string_lossy()));
        self.doc = match data::Document::read(&path) {
            Ok(doc) => Some(doc),
            Err(e) => {
                self.translate.setEnabled(false);
                self.progress.setStringValue(&s(&e));
                None
            }
        };
        if self.doc.is_some() {
            self.progress.setStringValue(&s(&format!(
                "目标语言 · {}",
                data::LANGUAGES[data::language_index(languages.1) as usize].1
            )));
        }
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
        host: Option<&Host>,
        defaults: Option<&NSUserDefaults>,
    ) {
        let bilingual = self.bilingual.state() == NSControlStateValueOn;
        match tag {
            BILINGUAL => {
                if let Some(d) = defaults {
                    d.setBool_forKey(bilingual, &s("bilingual"));
                }
                self.reset();
                self.progress.setStringValue(&s("请开始翻译"));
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
                self.translate.setEnabled(false);
                self.bilingual.setEnabled(false);
                self.cancel.setEnabled(true);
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
                panel
                    .setNameFieldStringValue(&s(&suggested.file_name().unwrap().to_string_lossy()));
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
                        "已完成".to_string()
                    } else {
                        format!(
                            "{} 处失败，保留原文。首处在第 {} 行",
                            failed.len(),
                            failed[0]
                        )
                    };
                    self.progress.setStringValue(&s(&message));
                }
                Event::Finished => {
                    self.save.setEnabled(self.result.is_some());
                    self.translate.setEnabled(true);
                    self.cancel.setEnabled(false);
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
