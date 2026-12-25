use super::*;
use objc2_app_kit::NSAutoresizingMaskOptions as Mask;

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn window(
    mtm: MainThreadMarker,
    title: &str,
    width: f64,
    height: f64,
    resize: bool,
) -> Retained<NSWindow> {
    let mut style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
    if resize {
        style |= NSWindowStyleMask::Resizable | NSWindowStyleMask::Miniaturizable;
    }
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            rect(0., 0., width, height),
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    prepare(window, title, width, height)
}

pub fn card_window(mtm: MainThreadMarker, width: f64, height: f64) -> Retained<NSWindow> {
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        mtm.alloc(),
        rect(0., 0., width, height),
        NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setFloatingPanel(true);
    panel.setHidesOnDeactivate(false);
    prepare(panel.into_super(), "AI Translate", width, height)
}

fn prepare(window: Retained<NSWindow>, title: &str, width: f64, height: f64) -> Retained<NSWindow> {
    unsafe {
        window.setReleasedWhenClosed(false);
    }
    window.setTitle(&s(title));
    window.setContentMinSize(NSSize::new(width, height));
    window.center();
    let view = window.contentView().unwrap();
    let bg = label(&view, "", view.bounds(), 13.);
    bg.setDrawsBackground(true);
    bg.setBackgroundColor(Some(&NSColor::windowBackgroundColor()));
    bg.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);
    window
}

pub fn label(view: &NSView, title: &str, frame: NSRect, size: f64) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&s(title), view.mtm());
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize(size)));
    view.addSubview(&field);
    field
}

pub fn button(
    view: &NSView,
    controller: &Controller,
    title: &str,
    tag: isize,
    frame: NSRect,
) -> Retained<NSButton> {
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(
            &s(title),
            Some(controller),
            Some(sel!(action:)),
            view.mtm(),
        )
    };
    button.setTag(tag);
    button.setFrame(frame);
    view.addSubview(&button);
    button
}

pub fn popup(
    view: &NSView,
    controller: &Controller,
    tag: isize,
    frame: NSRect,
) -> Retained<NSPopUpButton> {
    let popup = NSPopUpButton::initWithFrame_pullsDown(view.mtm().alloc(), frame, false);
    unsafe {
        popup.setTarget(Some(controller));
        popup.setAction(Some(sel!(action:)));
    }
    popup.setTag(tag);
    view.addSubview(&popup);
    popup
}

pub fn language_popup(
    view: &NSView,
    controller: &Controller,
    tag: isize,
    frame: NSRect,
    source: bool,
) -> Retained<NSPopUpButton> {
    let popup = popup(view, controller, tag, frame);
    for (_, title) in data::LANGUAGES.iter().skip(usize::from(!source)) {
        popup.addItemWithTitle(&s(title));
    }
    popup
}

pub fn menu_item(menu: &NSMenu, controller: &Controller, title: &str, tag: isize, key: &str) {
    let item = unsafe {
        menu.addItemWithTitle_action_keyEquivalent(&s(title), Some(sel!(action:)), &s(key))
    };
    unsafe {
        item.setTarget(Some(controller));
    }
    item.setTag(tag);
}

define_class!(
    #[unsafe(super=NSTextView)]
    #[thread_kind=MainThreadOnly]
    #[ivars=objc2::rc::Weak<Controller>]
    struct FileDropView;
    unsafe impl NSObjectProtocol for FileDropView {}
    impl FileDropView {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self,info:&ProtocolObject<dyn NSDraggingInfo>)->NSDragOperation{
            if dropped_file(&info.draggingPasteboard()).is_some(){NSDragOperation::Copy}
            else{unsafe{msg_send![super(self),draggingEntered:info]}}
        }
        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self,info:&ProtocolObject<dyn NSDraggingInfo>)->bool{
            let Some(path)=dropped_file(&info.draggingPasteboard()) else{
                return unsafe{msg_send![super(self),performDragOperation:info]};
            };
            let mut loaded=false;
            if let Some(c)=self.ivars().load(){
                c.with_ui(|ui|loaded=ui.file.load(path,ui.main.languages()));
            }
            loaded
        }
    }
);

pub fn dropped_file(board: &NSPasteboard) -> Option<PathBuf> {
    let value = board.stringForType(unsafe { NSPasteboardTypeFileURL })?;
    let url = NSURL::URLWithString(&value)?;
    url.isFileURL()
        .then(|| url.path())
        .flatten()
        .map(|s| PathBuf::from(s.to_string()))
}

pub struct Editor {
    pub scroll: Retained<NSScrollView>,
    pub text: Retained<NSTextView>,
}

impl Editor {
    pub fn new(view: &NSView, frame: NSRect, editable: bool, size: f64) -> Self {
        Self::build(view, frame, editable, size, None)
    }

    pub fn file_drop(view: &NSView, frame: NSRect, editable: bool, c: &Controller) -> Self {
        Self::build(view, frame, editable, 16., Some(c))
    }

    fn build(
        view: &NSView,
        frame: NSRect,
        editable: bool,
        size: f64,
        controller: Option<&Controller>,
    ) -> Self {
        let mtm = view.mtm();
        let scroll = NSScrollView::initWithFrame(mtm.alloc(), frame);
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(NSBorderType::BezelBorder);
        let content = scroll.contentSize();
        let frame = rect(0., 0., content.width, content.height);
        let text = if let Some(c) = controller {
            let allocated = FileDropView::alloc(mtm).set_ivars(objc2::rc::Weak::new(c));
            let text: Retained<FileDropView> =
                unsafe { msg_send![super(allocated),initWithFrame:frame] };
            text.registerForDraggedTypes(&objc2_foundation::NSArray::from_slice(&[unsafe {
                NSPasteboardTypeFileURL
            }]));
            text.into_super()
        } else {
            NSTextView::initWithFrame(mtm.alloc(), frame)
        };
        text.setRichText(false);
        text.setEditable(editable);
        text.setAllowsUndo(editable);
        text.setFont(Some(&NSFont::systemFontOfSize(size)));
        text.setTextContainerInset(NSSize::new(10., 10.));
        text.setMinSize(NSSize::new(0., content.height));
        text.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
        text.setVerticallyResizable(true);
        text.setHorizontallyResizable(false);
        text.setAutoresizingMask(Mask::ViewWidthSizable);
        // AppKit owns the text system for this view. Access it only on the main thread.
        let container = unsafe { text.textContainer() }.unwrap();
        container.setContainerSize(NSSize::new(content.width, f64::MAX));
        container.setWidthTracksTextView(true);
        scroll.setDocumentView(Some(&text));
        view.addSubview(&scroll);
        Self { scroll, text }
    }

    pub fn get(&self) -> String {
        self.text.string().to_string()
    }
    pub fn set(&self, value: &str) {
        self.text.setString(&s(value));
    }
    pub fn offset(&self) -> f64 {
        self.scroll.contentView().bounds().origin.y
    }
    pub fn extent(&self) -> f64 {
        (self.text.frame().size.height - self.scroll.contentSize().height).max(0.)
    }
    pub fn scroll_to(&self, y: f64) {
        let clip = self.scroll.contentView();
        clip.scrollToPoint(NSPoint::new(0., y));
        self.scroll.reflectScrolledClipView(&clip);
    }
    pub fn ranges(&self, parts: &[String]) -> Vec<NSRange> {
        let text = self.get();
        let mut cursor = 0;
        let mut offset = 0;
        let mut ranges = Vec::new();
        for part in parts {
            let Some(start) = text[cursor..].find(part) else {
                break;
            };
            offset += text[cursor..cursor + start].encode_utf16().count();
            let length = part.encode_utf16().count();
            ranges.push(NSRange::new(offset, length));
            offset += length;
            cursor += start + part.len();
        }
        ranges
    }

    pub fn highlight(&self, ranges: &[NSRange], other: &[NSRange], selected: NSRange) {
        let layout = unsafe { self.text.layoutManager() }.unwrap();
        let key = unsafe { NSBackgroundColorAttributeName };
        layout.removeTemporaryAttribute_forCharacterRange(
            key,
            NSRange::new(0, self.text.string().length()),
        );
        if selected.length == 0 {
            return;
        }
        let color = NSColor::controlAccentColor().colorWithAlphaComponent(0.16);
        for (here, there) in ranges.iter().zip(other) {
            if there.location < selected.location + selected.length
                && selected.location < there.location + there.length
            {
                unsafe {
                    layout.addTemporaryAttribute_value_forCharacterRange(key, &color, *here);
                }
            }
        }
    }

    pub fn anchors(&self, ranges: &[NSRange]) -> Vec<f64> {
        let layout = unsafe { self.text.layoutManager() }.unwrap();
        let container = unsafe { self.text.textContainer() }.unwrap();
        layout.ensureLayoutForTextContainer(&container);
        let mut positions = Vec::new();
        for range in ranges {
            let glyph = layout.glyphIndexForCharacterAtIndex(range.location);
            let bounds = layout
                .boundingRectForGlyphRange_inTextContainer(NSRange::new(glyph, 1), &container);
            positions.push(bounds.origin.y);
        }
        positions
    }
}

pub fn snapshot(window: &NSWindow, path: &std::path::Path) -> Result<(), String> {
    let view = window.contentView().unwrap();
    let bounds = view.bounds();
    view.layoutSubtreeIfNeeded();
    window.display();
    let bitmap = view
        .bitmapImageRepForCachingDisplayInRect(bounds)
        .ok_or("无法创建截图")?;
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or("无法编码截图")?;
    let mut file = std::fs::File::create_new(path).map_err(|_| "截图路径已存在或无法写入")?;
    std::io::Write::write_all(&mut file, &png.to_vec()).map_err(|_| "无法写入截图".into())
}
