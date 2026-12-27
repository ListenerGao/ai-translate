use super::*;
use objc2::AnyThread;
use objc2_app_kit::NSAutoresizingMaskOptions as Mask;
use objc2_foundation::{NSArray, NSAttributedString};
use std::ptr::NonNull;

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

// MARK: 品牌色与语义色（对齐旧版 Theme.swift，浅深色自动适配）

pub fn rgb(hex: u32, alpha: f64) -> Retained<NSColor> {
    let r = ((hex >> 16) & 0xFF) as f64 / 255.0;
    let g = ((hex >> 8) & 0xFF) as f64 / 255.0;
    let b = (hex & 0xFF) as f64 / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, alpha)
}

pub fn brand_color() -> Retained<NSColor> {
    rgb(0x2852C8, 1.0)
}

pub fn brand_text_color() -> Retained<NSColor> {
    dynamic_color(0x2852C8, 0x7AA2FF)
}

pub fn paragraph_highlight_color() -> Retained<NSColor> {
    dynamic_alpha(0x2852C8, 0.14, 0x5B86FF, 0.24)
}

pub fn dynamic_color(light_hex: u32, dark_hex: u32) -> Retained<NSColor> {
    dynamic_alpha(light_hex, 1.0, dark_hex, 1.0)
}

pub fn dynamic_alpha(
    light_hex: u32,
    light_a: f64,
    dark_hex: u32,
    dark_a: f64,
) -> Retained<NSColor> {
    type ColorKey = (u32, u16, u32, u16);
    type ColorMap = std::collections::HashMap<ColorKey, Retained<NSColor>>;
    thread_local! {
        static CACHE: std::cell::RefCell<ColorMap> = std::cell::RefCell::new(ColorMap::new());
    }
    let key = (
        light_hex,
        (light_a * 1000.0).round() as u16,
        dark_hex,
        (dark_a * 1000.0).round() as u16,
    );
    CACHE.with(|cache| {
        if let Some(color) = cache.borrow().get(&key) {
            return color.clone();
        }
        let light = rgb(light_hex, light_a);
        let dark = rgb(dark_hex, dark_a);
        let dark_name = unsafe { NSAppearanceNameDarkAqua };
        let aqua_name = unsafe { NSAppearanceNameAqua };
        let names = NSArray::from_slice(&[dark_name, aqua_name]);
        let block = block2::RcBlock::new(
            move |appearance: NonNull<NSAppearance>| -> NonNull<NSColor> {
                let app = unsafe { appearance.as_ref() };
                let dark_name = unsafe { NSAppearanceNameDarkAqua };
                let is_dark = app
                    .bestMatchFromAppearancesWithNames(&names)
                    .is_some_and(|matched| &*matched == dark_name);
                if is_dark {
                    NonNull::from(&*dark)
                } else {
                    NonNull::from(&*light)
                }
            },
        );
        let color = unsafe {
            let cls = objc2::runtime::AnyClass::get(c"NSColor").unwrap();
            let raw: Option<Retained<NSColor>> =
                msg_send![cls, colorWithName: Option::<&NSString>::None, dynamicProvider: &*block];
            raw.unwrap()
        };
        cache.borrow_mut().insert(key, color.clone());
        color
    })
}

pub fn settings_sidebar_color() -> Retained<NSColor> {
    dynamic_color(0xECEEF2, 0x20232A)
}

pub fn settings_content_color() -> Retained<NSColor> {
    dynamic_color(0xF5F6F8, 0x181A1F)
}

pub fn card_bg_color() -> Retained<NSColor> {
    dynamic_color(0xFFFFFF, 0x22252C)
}

pub fn result_card_bg_color() -> Retained<NSColor> {
    // 浅色叠加 3.5% 品牌蓝（#2852C8），深色同理
    dynamic_color(0xF8F9FD, 0x1F242D)
}

pub fn card_line_color() -> Retained<NSColor> {
    dynamic_color(0xE6E8EE, 0x31353F)
}

pub fn card_border_color() -> Retained<NSColor> {
    dynamic_alpha(0x000000, 0.08, 0xFFFFFF, 0.09)
}

pub fn brand_soft_color() -> Retained<NSColor> {
    dynamic_alpha(0x2852C8, 0.09, 0x5B86FF, 0.16)
}

pub fn keycap_bg_color() -> Retained<NSColor> {
    dynamic_color(0xF3F4F6, 0x2B2F38)
}

pub fn keycap_border_color() -> Retained<NSColor> {
    dynamic_color(0xD8DCE5, 0x3D424E)
}

pub fn pill_bg_color() -> Retained<NSColor> {
    dynamic_alpha(0x000000, 0.06, 0xFFFFFF, 0.09)
}

pub fn soft_btn_bg_color() -> Retained<NSColor> {
    dynamic_color(0xE8EBF0, 0x303540)
}

pub fn disabled_btn_bg_color() -> Retained<NSColor> {
    dynamic_color(0xF0F2F5, 0x262A32)
}

pub fn disabled_btn_border_color() -> Retained<NSColor> {
    dynamic_color(0xE2E5EC, 0x353A45)
}

pub fn disabled_btn_text_color() -> Retained<NSColor> {
    dynamic_color(0x9097A5, 0x6F7685)
}

pub fn group_fill_color() -> Retained<NSColor> {
    dynamic_alpha(0x000000, 0.045, 0xFFFFFF, 0.06)
}

// MARK: 窗口工厂（透明一体标题栏 / 无边框浮动卡片）

pub fn window_unified(
    mtm: MainThreadMarker,
    title: &str,
    width: f64,
    height: f64,
    resize: bool,
    hide_min_zoom: bool,
) -> Retained<NSWindow> {
    let mut style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::FullSizeContentView;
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
    window.setTitlebarAppearsTransparent(true);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setMovableByWindowBackground(true);
    if hide_min_zoom {
        if let Some(btn) = window.standardWindowButton(NSWindowButton::MiniaturizeButton) {
            btn.setHidden(true);
        }
        if let Some(btn) = window.standardWindowButton(NSWindowButton::ZoomButton) {
            btn.setHidden(true);
        }
    }
    prepare(window, title, width, height, true)
}

pub fn card_window(mtm: MainThreadMarker, width: f64, height: f64) -> Retained<NSWindow> {
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        mtm.alloc(),
        rect(0., 0., width, height),
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setFloatingPanel(true);
    panel.setHidesOnDeactivate(false);
    let win: Retained<NSWindow> = panel.into_super();
    win.setOpaque(false);
    win.setBackgroundColor(Some(&NSColor::clearColor()));
    win.setHasShadow(true);
    win.setMovableByWindowBackground(true);
    prepare(win, "AI Translate", width, height, false)
}

fn prepare(
    window: Retained<NSWindow>,
    title: &str,
    width: f64,
    height: f64,
    fill_window_bg: bool,
) -> Retained<NSWindow> {
    unsafe {
        window.setReleasedWhenClosed(false);
    }
    window.setTitle(&s(title));
    window.setContentMinSize(NSSize::new(width, height));
    window.center();
    if fill_window_bg {
        let view = window.contentView().unwrap();
        let bg = box_view(
            &view,
            view.bounds(),
            0.,
            &NSColor::windowBackgroundColor(),
            None,
            0.,
        );
        bg.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);
    }
    window
}

// MARK: 图形与图标（SF Symbols、Remix Icon 菜单栏图标、品牌 App 图标）

pub fn sf_icon(name: &str, size: f64, weight: NSFontWeight) -> Option<Retained<NSImage>> {
    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&s(name), None)?;
    let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(size, weight);
    img.imageWithSymbolConfiguration(&cfg).or(Some(img))
}

pub fn icon_view(
    parent: &NSView,
    symbol: &str,
    size: f64,
    weight: NSFontWeight,
    tint: &NSColor,
    frame: NSRect,
) -> Retained<NSImageView> {
    let mtm = parent.mtm();
    let img_view = NSImageView::initWithFrame(mtm.alloc(), frame);
    if let Some(img) = sf_icon(symbol, size, weight) {
        img_view.setImage(Some(&img));
    }
    img_view.setContentTintColor(Some(tint));
    img_view.setImageScaling(NSImageScaling::ScaleProportionallyDown);
    parent.addSubview(&img_view);
    img_view
}

/// 菜单栏与划词卡片使用的「中→A」模板图标（Remix Icon 4.9.1 translate，对齐 StatusIcon.swift）
pub fn translate_status_icon() -> Retained<NSImage> {
    let size = NSSize::new(20., 18.);
    let image = NSImage::initWithSize(NSImage::alloc(), size);
    #[allow(deprecated)]
    image.lockFocus();
    let path = build_translate_path(1.5, 0.5, 17.0 / 24.0);
    NSColor::blackColor().setFill();
    path.fill();
    #[allow(deprecated)]
    image.unlockFocus();
    image.setTemplate(true);
    image.setAccessibilityDescription(Some(&s("AI Translate")));
    image
}

/// 品牌蓝圆角方底 + 白色「中→A」图标（若 App Bundle 已有图标则直接复用，离屏预览也清晰）
pub fn app_icon_image(mtm: MainThreadMarker) -> Retained<NSImage> {
    let app = NSApplication::sharedApplication(mtm);
    if let Some(img) = app.applicationIconImage()
        && img.size().width >= 32.
        && std::env::current_exe()
            .ok()
            .is_some_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS"))
    {
        return img;
    }
    let size = NSSize::new(128., 128.);
    let image = NSImage::initWithSize(NSImage::alloc(), size);
    #[allow(deprecated)]
    image.lockFocus();
    let bg =
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(4., 4., 120., 120.), 26., 26.);
    brand_color().setFill();
    bg.fill();
    let glyph = 78.0;
    let offset = (128.0 - glyph) / 2.0;
    let path = build_translate_path(offset, offset, glyph / 24.0);
    NSColor::whiteColor().setFill();
    path.fill();
    #[allow(deprecated)]
    image.unlockFocus();
    image
}

fn build_translate_path(ox: f64, oy: f64, scale: f64) -> Retained<NSBezierPath> {
    const D: &str = "M 5 15 V 17 C 5 18.0544 5.81588 18.9182 6.85074 18.9945 L 7 19 H 10 V 21 H 7 C 4.79086 21 3 19.2091 3 17 V 15 H 5 Z \
        M 18 10 L 22.4 21 H 20.245 L 19.044 18 H 14.954 L 13.755 21 H 11.601 L 16 10 H 18 Z \
        M 17 12.8852 L 15.753 16 H 18.245 L 17 12.8852 Z \
        M 8 2 V 4 H 12 V 11 H 8 V 14 H 6 V 11 H 2 V 4 H 6 V 2 H 8 Z \
        M 17 3 C 19.2091 3 21 4.79086 21 7 V 9 H 19 V 7 C 19 5.89543 18.1046 5 17 5 H 14 V 3 H 17 Z \
        M 6 6 H 4 V 9 H 6 V 6 Z \
        M 10 6 H 8 V 9 H 10 V 6 Z";
    let pt = |x: f64, y: f64| NSPoint::new(ox + x * scale, oy + (24.0 - y) * scale);
    let path = NSBezierPath::bezierPath();
    let tokens: Vec<&str> = D.split_whitespace().collect();
    let mut i = 0;
    let mut cx = 0.0;
    let mut cy = 0.0;
    while i < tokens.len() {
        match tokens[i] {
            "M" => {
                cx = tokens[i + 1].parse().unwrap();
                cy = tokens[i + 2].parse().unwrap();
                path.moveToPoint(pt(cx, cy));
                i += 3;
            }
            "L" => {
                cx = tokens[i + 1].parse().unwrap();
                cy = tokens[i + 2].parse().unwrap();
                path.lineToPoint(pt(cx, cy));
                i += 3;
            }
            "H" => {
                cx = tokens[i + 1].parse().unwrap();
                path.lineToPoint(pt(cx, cy));
                i += 2;
            }
            "V" => {
                cy = tokens[i + 1].parse().unwrap();
                path.lineToPoint(pt(cx, cy));
                i += 2;
            }
            "C" => {
                let x1: f64 = tokens[i + 1].parse().unwrap();
                let y1: f64 = tokens[i + 2].parse().unwrap();
                let x2: f64 = tokens[i + 3].parse().unwrap();
                let y2: f64 = tokens[i + 4].parse().unwrap();
                cx = tokens[i + 5].parse().unwrap();
                cy = tokens[i + 6].parse().unwrap();
                path.curveToPoint_controlPoint1_controlPoint2(pt(cx, cy), pt(x1, y1), pt(x2, y2));
                i += 7;
            }
            "Z" => {
                path.closePath();
                i += 1;
            }
            _ => i += 1,
        }
    }
    path
}

// MARK: 卡片、分割线、圆点、标签与按钮

pub fn box_view(
    parent: &NSView,
    frame: NSRect,
    radius: f64,
    fill: &NSColor,
    border: Option<&NSColor>,
    border_width: f64,
) -> Retained<NSBox> {
    let b = NSBox::initWithFrame(parent.mtm().alloc(), frame);
    b.setBoxType(NSBoxType::Custom);
    b.setTitlePosition(NSTitlePosition::NoTitle);
    b.setContentViewMargins(NSSize::new(0., 0.));
    b.setCornerRadius(radius);
    b.setFillColor(fill);
    if let Some(color) = border {
        b.setBorderColor(color);
        b.setBorderWidth(border_width);
    } else {
        b.setBorderWidth(0.);
    }
    parent.addSubview(&b);
    b
}

pub fn divider(parent: &NSView, frame: NSRect) -> Retained<NSBox> {
    box_view(parent, frame, 0., &card_line_color(), None, 0.)
}

pub fn status_dot(parent: &NSView, x: f64, y: f64, size: f64, color: &NSColor) -> Retained<NSBox> {
    box_view(parent, rect(x, y, size, size), size / 2., color, None, 0.)
}

pub fn label_styled(
    view: &NSView,
    title: &str,
    frame: NSRect,
    size: f64,
    weight: NSFontWeight,
    color: &NSColor,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&s(title), view.mtm());
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    field.setTextColor(Some(color));
    view.addSubview(&field);
    field
}

pub fn wrapping_label(
    view: &NSView,
    title: &str,
    frame: NSRect,
    size: f64,
    color: &NSColor,
) -> Retained<NSTextField> {
    let field = NSTextField::wrappingLabelWithString(&s(title), view.mtm());
    field.setFrame(frame);
    field.setFont(Some(&NSFont::systemFontOfSize(size)));
    field.setTextColor(Some(color));
    view.addSubview(&field);
    field
}

pub fn attributed(
    text: &str,
    size: f64,
    weight: NSFontWeight,
    color: &NSColor,
    align: NSTextAlignment,
) -> Retained<NSAttributedString> {
    let style = NSMutableParagraphStyle::new();
    style.setAlignment(align);
    let font = NSFont::systemFontOfSize_weight(size, weight);
    let keys = [
        unsafe { NSFontAttributeName },
        unsafe { NSForegroundColorAttributeName },
        unsafe { NSParagraphStyleAttributeName },
    ];
    let vals: [&AnyObject; 3] = [&font, color, &style];
    let attrs = NSDictionary::from_slices(&keys, &vals);
    unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &s(text),
            Some(&attrs),
        )
    }
}

/// 柔和圆角按钮（对齐旧版 SoftButtonStyle：7pt 圆角，浅灰底或品牌蓝底白字；禁用态清晰可读不糊）
pub fn soft_button(
    parent: &NSView,
    controller: &Controller,
    title: &str,
    tag: isize,
    frame: NSRect,
    prominent: bool,
) -> (Retained<NSBox>, Retained<NSButton>) {
    let bg = if prominent {
        brand_color()
    } else {
        soft_btn_bg_color()
    };
    let fg = if prominent {
        NSColor::whiteColor()
    } else {
        NSColor::labelColor()
    };
    let container = box_view(parent, frame, 7., &bg, None, 0.);
    let inner = container.contentView().unwrap();
    let title_lbl = label_styled(
        &inner,
        title,
        rect(
            4.,
            (frame.size.height - 17.) / 2.,
            frame.size.width - 8.,
            17.,
        ),
        13.,
        unsafe { NSFontWeightMedium },
        &fg,
    );
    title_lbl.setAlignment(NSTextAlignment::Center);
    title_lbl.setTag(if prominent { 9011 } else { 9010 });
    title_lbl
        .setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewMinYMargin | Mask::ViewMaxYMargin);
    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &s(""),
            Some(controller),
            Some(sel!(action:)),
            parent.mtm(),
        )
    };
    btn.setBordered(false);
    btn.setTag(tag);
    btn.setFrame(rect(0., 0., frame.size.width, frame.size.height));
    btn.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);
    inner.addSubview(&btn);
    (container, btn)
}

fn find_soft_label(inner: &NSView) -> Option<(Retained<NSTextField>, isize)> {
    for tag in [9011, 9010, 9012] {
        if let Some(lbl) = inner
            .viewWithTag(tag)
            .and_then(|v| v.downcast::<NSTextField>().ok())
        {
            return Some((lbl, tag));
        }
    }
    None
}

pub fn set_soft_button_title(btn: &NSButton, title: &str, prominent: bool) {
    let fg = if prominent {
        NSColor::whiteColor()
    } else {
        NSColor::labelColor()
    };
    if let Some(inner) = unsafe { btn.superview() }
        && let Some((lbl, _)) = find_soft_label(&inner)
    {
        lbl.setStringValue(&s(title));
        lbl.setTextColor(Some(&fg));
        return;
    }
    btn.setAttributedTitle(&attributed(
        title,
        13.,
        unsafe { NSFontWeightMedium },
        &fg,
        NSTextAlignment::Center,
    ));
}

pub fn set_soft_button_enabled(btn: &NSButton, enabled: bool) {
    btn.setEnabled(enabled);
    if let Some(inner) = unsafe { btn.superview() }
        && let Some(container) =
            unsafe { inner.superview() }.and_then(|v| v.downcast::<NSBox>().ok())
        && let Some((lbl, style_tag)) = find_soft_label(&inner)
    {
        let prominent = style_tag == 9011;
        let is_keycap = style_tag == 9012;
        if enabled {
            if is_keycap {
                container.setFillColor(&keycap_bg_color());
                container.setBorderColor(&keycap_border_color());
                container.setBorderWidth(1.);
            } else {
                let bg = if prominent {
                    brand_color()
                } else {
                    soft_btn_bg_color()
                };
                container.setFillColor(&bg);
                container.setBorderWidth(0.);
            }
            let fg = if prominent {
                NSColor::whiteColor()
            } else {
                NSColor::labelColor()
            };
            lbl.setTextColor(Some(&fg));
        } else {
            container.setFillColor(&disabled_btn_bg_color());
            container.setBorderColor(&disabled_btn_border_color());
            container.setBorderWidth(1.);
            lbl.setTextColor(Some(&disabled_btn_text_color()));
        }
    }
}

/// 纯文字无边框按钮（如「翻译 ⌘↩」、蓝色链接按钮）
#[allow(clippy::too_many_arguments)]
pub fn plain_button(
    parent: &NSView,
    controller: &Controller,
    title: &str,
    tag: isize,
    frame: NSRect,
    size: f64,
    weight: NSFontWeight,
    color: &NSColor,
    align: NSTextAlignment,
) -> Retained<NSButton> {
    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &s(title),
            Some(controller),
            Some(sel!(action:)),
            parent.mtm(),
        )
    };
    btn.setBordered(false);
    btn.setTag(tag);
    btn.setFrame(frame);
    btn.setAttributedTitle(&attributed(title, size, weight, color, align));
    parent.addSubview(&btn);
    btn
}

/// 无边框 SF Symbol 图标按钮
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    parent: &NSView,
    controller: &Controller,
    symbol: &str,
    tag: isize,
    frame: NSRect,
    size: f64,
    weight: NSFontWeight,
    tint: &NSColor,
) -> Retained<NSButton> {
    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &s(""),
            Some(controller),
            Some(sel!(action:)),
            parent.mtm(),
        )
    };
    btn.setBordered(false);
    btn.setImagePosition(NSCellImagePosition::ImageOnly);
    if let Some(img) = sf_icon(symbol, size, weight) {
        btn.setImage(Some(&img));
    }
    btn.setContentTintColor(Some(tint));
    btn.setTag(tag);
    btn.setFrame(frame);
    parent.addSubview(&btn);
    btn
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct FlippedView;
    unsafe impl NSObjectProtocol for FlippedView {}
    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

pub fn flipped_view(mtm: MainThreadMarker, frame: NSRect) -> Retained<FlippedView> {
    let alloc = FlippedView::alloc(mtm).set_ivars(());
    unsafe { msg_send![super(alloc), initWithFrame: frame] }
}

/// 现代圆角文本输入框（无原生尖角硬边框，对齐设置页卡片风格）
pub fn styled_input(parent: &NSView, value: &str, frame: NSRect) -> Retained<NSTextField> {
    let container = box_view(
        parent,
        frame,
        7.,
        &card_bg_color(),
        Some(&keycap_border_color()),
        1.,
    );
    let inner = container.contentView().unwrap();
    let field = NSTextField::initWithFrame(
        parent.mtm().alloc(),
        rect(8., 4., frame.size.width - 16., frame.size.height - 8.),
    );
    field.setBordered(false);
    field.setDrawsBackground(false);
    field.setFocusRingType(NSFocusRingType::None);
    field.setStringValue(&s(value));
    field.setFont(Some(&NSFont::systemFontOfSize(13.)));
    field.setTextColor(Some(&NSColor::labelColor()));
    inner.addSubview(&field);
    field
}

/// 键盘键帽风格按钮（快捷键录制用：浅灰圆角底 + 细描边，录键时可切换品牌蓝底）
pub fn keycap_button(
    parent: &NSView,
    controller: &Controller,
    title: &str,
    tag: isize,
    frame: NSRect,
) -> (Retained<NSBox>, Retained<NSButton>) {
    let container = box_view(
        parent,
        frame,
        7.,
        &keycap_bg_color(),
        Some(&keycap_border_color()),
        1.,
    );
    let inner = container.contentView().unwrap();
    let title_lbl = label_styled(
        &inner,
        title,
        rect(
            4.,
            (frame.size.height - 17.) / 2.,
            frame.size.width - 8.,
            17.,
        ),
        13.,
        unsafe { NSFontWeightMedium },
        &NSColor::labelColor(),
    );
    title_lbl.setAlignment(NSTextAlignment::Center);
    title_lbl.setTag(9012);
    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &s(""),
            Some(controller),
            Some(sel!(action:)),
            parent.mtm(),
        )
    };
    btn.setBordered(false);
    btn.setTag(tag);
    btn.setFrame(rect(0., 0., frame.size.width, frame.size.height));
    btn.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);
    inner.addSubview(&btn);
    (container, btn)
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.0} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.0} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} B")
    }
}

pub fn free_disk_bytes(path: &Path) -> Option<u64> {
    let cstr = std::ffi::CString::new(path.to_string_lossy().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cstr.as_ptr(), &mut stat) } == 0 {
        Some(stat.f_bavail as u64 * stat.f_frsize as u64)
    } else {
        None
    }
}

/// 胶囊形语言选择器（固定宽 100、高 28、灰底圆角 14，居中字 + 右侧小箭头，对齐 LanguagePill）
pub fn pill_language_popup(
    parent: &NSView,
    controller: &Controller,
    tag: isize,
    frame: NSRect,
    source: bool,
) -> (Retained<NSBox>, Retained<NSPopUpButton>) {
    let pill = box_view(
        parent,
        frame,
        frame.size.height / 2.,
        &pill_bg_color(),
        None,
        0.,
    );
    let inner = pill.contentView().unwrap();
    let pop = NSPopUpButton::initWithFrame_pullsDown(
        parent.mtm().alloc(),
        rect(6., 0., frame.size.width - 12., frame.size.height),
        false,
    );
    pop.setBordered(false);
    pop.setFont(Some(&NSFont::systemFontOfSize_weight(13., unsafe {
        NSFontWeightMedium
    })));
    pop.setAlignment(NSTextAlignment::Center);
    unsafe {
        pop.setTarget(Some(controller));
        pop.setAction(Some(sel!(action:)));
    }
    pop.setTag(tag);
    if source {
        for (_, title) in data::LANGUAGES.iter() {
            pop.addItemWithTitle(&s(title));
        }
    } else {
        pop.addItemWithTitle(&s("自动翻译"));
        for (_, title) in data::LANGUAGES.iter().skip(1) {
            pop.addItemWithTitle(&s(title));
        }
    }
    inner.addSubview(&pop);
    (pill, pop)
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

// MARK: 拖放与无边框文本编辑器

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
        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self,info:&ProtocolObject<dyn NSDraggingInfo>)->NSDragOperation{
            if dropped_file(&info.draggingPasteboard()).is_some(){NSDragOperation::Copy}
            else{unsafe{msg_send![super(self),draggingUpdated:info]}}
        }
        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_for_drag(&self,info:&ProtocolObject<dyn NSDraggingInfo>)->bool{
            if dropped_file(&info.draggingPasteboard()).is_some(){true}
            else{unsafe{msg_send![super(self),prepareForDragOperation:info]}}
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
    line_spacing: f64,
    font_size: f64,
    text_color: Retained<NSColor>,
}

impl Editor {
    pub fn new(
        view: &NSView,
        frame: NSRect,
        editable: bool,
        size: f64,
        line_spacing: f64,
        color: Retained<NSColor>,
    ) -> Self {
        Self::build(view, frame, editable, size, line_spacing, color, None)
    }

    pub fn file_drop(view: &NSView, frame: NSRect, editable: bool, c: &Controller) -> Self {
        Self::build(
            view,
            frame,
            editable,
            15.,
            4.,
            NSColor::labelColor(),
            Some(c),
        )
    }

    fn build(
        view: &NSView,
        frame: NSRect,
        editable: bool,
        size: f64,
        line_spacing: f64,
        text_color: Retained<NSColor>,
        controller: Option<&Controller>,
    ) -> Self {
        let mtm = view.mtm();
        let scroll = NSScrollView::initWithFrame(mtm.alloc(), frame);
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setDrawsBackground(false);
        let content = scroll.contentSize();
        let inner = rect(0., 0., content.width, content.height);
        let text = if let Some(c) = controller {
            let allocated = FileDropView::alloc(mtm).set_ivars(objc2::rc::Weak::new(c));
            let text: Retained<FileDropView> =
                unsafe { msg_send![super(allocated),initWithFrame:inner] };
            text.registerForDraggedTypes(&NSArray::from_slice(&[unsafe {
                NSPasteboardTypeFileURL
            }]));
            text.into_super()
        } else {
            NSTextView::initWithFrame(mtm.alloc(), inner)
        };
        text.setRichText(false);
        text.setEditable(editable);
        text.setAllowsUndo(editable);
        text.setDrawsBackground(false);
        text.setFont(Some(&NSFont::systemFontOfSize(size)));
        text.setTextColor(Some(&text_color));
        text.setInsertionPointColor(Some(&brand_color()));
        let style = NSMutableParagraphStyle::new();
        style.setLineSpacing(line_spacing);
        text.setDefaultParagraphStyle(Some(&style));
        text.setTextContainerInset(NSSize::new(11., 4.));
        text.setMinSize(NSSize::new(0., content.height));
        text.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
        text.setVerticallyResizable(true);
        text.setHorizontallyResizable(false);
        text.setAutoresizingMask(Mask::ViewWidthSizable);
        let container = unsafe { text.textContainer() }.unwrap();
        container.setContainerSize(NSSize::new(content.width, f64::MAX));
        container.setWidthTracksTextView(true);
        scroll.setDocumentView(Some(&text));
        view.addSubview(&scroll);
        Self {
            scroll,
            text,
            line_spacing,
            font_size: size,
            text_color,
        }
    }

    pub fn get(&self) -> String {
        self.text.string().to_string()
    }

    pub fn set(&self, value: &str) {
        self.text.setString(&s(value));
        let len = self.text.string().length();
        if len > 0
            && let Some(storage) = unsafe { self.text.textStorage() }
        {
            let style = NSMutableParagraphStyle::new();
            style.setLineSpacing(self.line_spacing);
            let font = NSFont::systemFontOfSize(self.font_size);
            let keys = [
                unsafe { NSFontAttributeName },
                unsafe { NSForegroundColorAttributeName },
                unsafe { NSParagraphStyleAttributeName },
            ];
            let vals: [&AnyObject; 3] = [&font, &self.text_color, &style];
            let attrs = NSDictionary::from_slices(&keys, &vals);
            unsafe {
                storage.addAttributes_range(&attrs, NSRange::new(0, len));
            }
        }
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
        let raw = self.get();
        // 把 \r\n / \r 映射回原文 UTF-16 偏移，避免 CRLF 输入破坏段落高亮与同步滚动
        let mut normalized = String::with_capacity(raw.len());
        let mut utf16_map: Vec<usize> = Vec::with_capacity(raw.len() + 1);
        let mut utf16_pos = 0usize;
        let mut chars = raw.chars().peekable();
        while let Some(ch) = chars.next() {
            let start_u16 = utf16_pos;
            utf16_pos += ch.len_utf16();
            if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                    utf16_pos += 1;
                }
                utf16_map.push(start_u16);
                normalized.push('\n');
            } else {
                for _ in 0..ch.len_utf8() {
                    utf16_map.push(start_u16);
                }
                normalized.push(ch);
            }
        }
        utf16_map.push(utf16_pos);

        let mut cursor = 0;
        let mut ranges = Vec::new();
        for part in parts {
            let Some(rel) = normalized[cursor..].find(part) else {
                break;
            };
            let start_byte = cursor + rel;
            let end_byte = start_byte + part.len();
            let start_u16 = utf16_map[start_byte];
            let end_u16 = utf16_map[end_byte];
            ranges.push(NSRange::new(start_u16, end_u16.saturating_sub(start_u16)));
            cursor = end_byte;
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
        let color = paragraph_highlight_color();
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
        let text_len = self.text.string().length();
        let total_glyphs = layout.numberOfGlyphs();
        let mut positions = Vec::new();
        for range in ranges {
            if text_len == 0 || total_glyphs == 0 || range.location >= text_len {
                positions.push(positions.last().copied().unwrap_or(0.));
                continue;
            }
            let glyph = layout.glyphIndexForCharacterAtIndex(range.location);
            if glyph >= total_glyphs {
                positions.push(positions.last().copied().unwrap_or(0.));
                continue;
            }
            let bounds = layout
                .boundingRectForGlyphRange_inTextContainer(NSRange::new(glyph, 1), &container);
            positions.push(bounds.origin.y);
        }
        positions
    }
}

pub fn snapshot(window: &NSWindow, path: &std::path::Path) -> Result<(), String> {
    let view = window
        .contentView()
        .and_then(|v| {
            if window.styleMask().contains(NSWindowStyleMask::Titled) {
                unsafe { v.superview() }.or(Some(v))
            } else {
                Some(v)
            }
        })
        .unwrap();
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
