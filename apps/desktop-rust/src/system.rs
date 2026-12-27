use objc2::{MainThreadMarker, rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{
    NSEvent, NSEventModifierFlags, NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSScreen,
};
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement};
use objc2_avf_audio::{
    AVSpeechBoundary, AVSpeechSynthesisVoice, AVSpeechSynthesizer, AVSpeechUtterance,
};
use objc2_core_foundation::{CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
};
use objc2_foundation::{NSArray, NSData, NSPoint, NSRect, NSSize, NSString, NSUserDefaults};
use objc2_natural_language::NLLanguageRecognizer;
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

// SMAppService 只允许装在 /Applications 或 ~/Applications 的正式 App 修改登录项。
fn login_service() -> Option<Retained<objc2_foundation::NSObject>> {
    let path = objc2_foundation::NSBundle::mainBundle()
        .bundlePath()
        .to_string();
    let user_app = std::env::home_dir()?.join("Applications/AI Translate.app");
    let sys_app = std::path::Path::new("/Applications/AI Translate.app");
    let current = std::path::Path::new(&path);
    if current != user_app && current != sys_app {
        return None;
    }
    let class = objc2::runtime::AnyClass::get(c"SMAppService")?;
    unsafe { objc2::msg_send![class, mainAppService] }
}

pub fn is_translocated() -> bool {
    objc2_foundation::NSBundle::mainBundle()
        .bundlePath()
        .to_string()
        .contains("/AppTranslocation/")
}

pub fn login_status() -> Option<isize> {
    let service = login_service()?;
    Some(unsafe { objc2::msg_send![&*service, status] })
}

pub fn set_login(enabled: bool) -> Result<(), String> {
    let service = login_service().ok_or("请先安装桌面应用")?;
    let error = std::ptr::null_mut::<*mut objc2_foundation::NSObject>();
    let result: bool = unsafe {
        if enabled {
            objc2::msg_send![&*service,registerAndReturnError:error]
        } else {
            objc2::msg_send![&*service,unregisterAndReturnError:error]
        }
    };
    result
        .then_some(())
        .ok_or_else(|| "登录项设置失败，请检查系统设置".into())
}

pub fn copy(text: &str) {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

fn snapshot(board: &NSPasteboard) -> Option<Vec<Retained<NSPasteboardItem>>> {
    let mut copied = Vec::new();
    if let Some(items) = board.pasteboardItems() {
        for item in items.iter() {
            let new = NSPasteboardItem::new();
            let mut wrote = false;
            for ty in item.types().iter() {
                // 延迟/占位类型（如 Finder 承诺文件、密码管理器标记）可能返回 nil，跳过即可
                let Some(data) = item.dataForType(&ty) else {
                    continue;
                };
                if new.setData_forType(&data, &ty) {
                    wrote = true;
                }
            }
            if wrote {
                copied.push(new);
            }
        }
    }
    Some(copied)
}

fn restore(board: &NSPasteboard, items: Vec<Retained<NSPasteboardItem>>) {
    board.clearContents();
    if !items.is_empty() {
        let objects = items
            .into_iter()
            .map(ProtocolObject::from_retained)
            .collect::<Vec<_>>();
        board.writeObjects(&NSArray::from_retained_slice(&objects));
    }
}

fn attribute(element: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let mut value = ptr::null();
    let result = unsafe {
        element.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value))
    };
    if result != AXError::Success {
        return None;
    }
    let pointer = NonNull::new(value.cast_mut())?;
    Some(unsafe { CFRetained::from_raw(pointer) })
}

fn selected_text() -> Option<String> {
    let system = unsafe { AXUIElement::new_system_wide() };
    let focus = attribute(&system, "AXFocusedUIElement")?
        .downcast::<AXUIElement>()
        .ok()?;
    let value = attribute(&focus, "AXSelectedText")?
        .downcast::<CFString>()
        .ok()?;
    let text = value.to_string();
    (!text.trim().is_empty()).then_some(text)
}

pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

pub fn capture() -> Result<String, String> {
    if !trusted() {
        return Err("请在系统设置 → 隐私与安全性 → 辅助功能中允许 AI Translate 取词".into());
    }
    if let Some(text) = selected_text() {
        return Ok(text);
    }
    let modifiers = NSEventModifierFlags::Command
        | NSEventModifierFlags::Option
        | NSEventModifierFlags::Shift
        | NSEventModifierFlags::Control;
    for _ in 0..50 {
        if !NSEvent::modifierFlags_class().intersects(modifiers) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
    let down = CGEvent::new_keyboard_event(source.as_deref(), 8, true).ok_or("无法发送复制命令")?;
    let up = CGEvent::new_keyboard_event(source.as_deref(), 8, false).ok_or("无法发送复制命令")?;
    let board = NSPasteboard::generalPasteboard();
    let items = snapshot(&board).ok_or("无法完整保存剪贴板")?;
    let before = board.changeCount();
    for event in [&down, &up] {
        CGEvent::set_flags(Some(event), CGEventFlags::MaskCommand);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
    }
    let start = Instant::now();
    while board.changeCount() == before && start.elapsed() < Duration::from_millis(300) {
        std::thread::sleep(Duration::from_millis(10));
    }
    if board.changeCount() == before {
        return Err("没有读到选中文字".into());
    }
    std::thread::sleep(Duration::from_millis(20));
    let text = board
        .stringForType(unsafe { NSPasteboardTypeString })
        .map(|s| s.to_string())
        .unwrap_or_default();
    restore(&board, items);
    if text.trim().is_empty() {
        return Err("没有读到选中文字".into());
    }
    Ok(text)
}

pub fn card_frame(mtm: MainThreadMarker, width: f64, height: f64) -> NSRect {
    let mouse = NSEvent::mouseLocation();
    let screen = NSScreen::screens(mtm)
        .iter()
        .find(|s| {
            let f = s.frame();
            mouse.x >= f.origin.x
                && mouse.x < f.origin.x + f.size.width
                && mouse.y >= f.origin.y
                && mouse.y < f.origin.y + f.size.height
        })
        .or_else(|| NSScreen::mainScreen(mtm))
        .or_else(|| NSScreen::screens(mtm).firstObject())
        .map(|s| s.visibleFrame())
        .unwrap_or_else(|| NSRect::new(NSPoint::new(0., 0.), NSSize::new(1440., 900.)));
    let left = screen.origin.x + 8.;
    let bottom = screen.origin.y + 8.;
    let x = (mouse.x - 20.).clamp(
        left,
        (screen.origin.x + screen.size.width - width - 8.).max(left),
    );
    let top = screen.origin.y + screen.size.height - height - 8.;
    let below = mouse.y - 14. - bottom;
    let above = screen.origin.y + screen.size.height - 8. - mouse.y - 14.;
    let y = if below >= height || below >= above {
        mouse.y - height - 14.
    } else {
        mouse.y + 14.
    };
    NSRect::new(
        NSPoint::new(x, y.clamp(bottom, top.max(bottom))),
        NSSize::new(width, height),
    )
}

#[derive(Debug, Clone)]
struct VoiceCandidate {
    index: usize,
    name: String,
    language: String,
    quality: isize,
    novelty: bool,
}

fn pick_best_voice(voices: &[VoiceCandidate], code: &str) -> Option<usize> {
    const NOVELTY: &[&str] = &[
        "Albert",
        "Bad News",
        "Bahh",
        "Bells",
        "Boing",
        "Bubbles",
        "Cellos",
        "Good News",
        "Jester",
        "Organ",
        "Superstar",
        "Trinoids",
        "Whisper",
        "Wobble",
        "Zarvox",
        "Deranged",
        "Hysterical",
        "Pipe Organ",
    ];
    const CHARACTER: &[&str] = &[
        "Eddy", "Flo", "Grandma", "Grandpa", "Reed", "Rocko", "Sandy", "Shelley", "Fred", "Junior",
        "Kathy", "Ralph",
    ];
    let want = code
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let preferred_region = match want.as_str() {
        "zh" => Some("CN"),
        "en" => Some("US"),
        "es" => Some("ES"),
        "fr" => Some("FR"),
        "de" => Some("DE"),
        "ja" => Some("JP"),
        "ko" => Some("KR"),
        _ => None,
    };
    let preferred_names: &[&str] = match want.as_str() {
        "en" => &[
            "Ava", "Samantha", "Allison", "Susan", "Zoe", "Tom", "Alex", "Daniel", "Karen",
            "Moira", "Serena", "Tessa",
        ],
        "zh" => &[
            "Tingting", "婷婷", "Yu-shu", "语舒", "Lilian", "Lili", "Meijia", "美嘉", "Sinji",
            "善怡",
        ],
        "ja" => &["Kyoko", "Otoya"],
        "ko" => &["Yuna"],
        "fr" => &["Amélie", "Thomas", "Audrey"],
        "de" => &["Anna", "Petra", "Markus"],
        "es" => &["Mónica", "Paulina", "Jorge"],
        _ => &[],
    };
    let mut best: Option<(f64, usize)> = None;
    for voice in voices {
        let mut parts = voice.language.split(['-', '_']);
        let lang = parts.next().unwrap_or_default().to_ascii_lowercase();
        if lang != want {
            continue;
        }
        let base = voice.name.split(" (").next().unwrap_or(&voice.name);
        if voice.novelty || NOVELTY.contains(&base) {
            continue;
        }
        let mut score = (voice.quality as f64) * 10.0;
        if let Some(reg) = preferred_region
            && parts.next().is_some_and(|p| p.eq_ignore_ascii_case(reg))
        {
            score += 40.0;
        }
        if let Some(rank) = preferred_names.iter().position(|n| *n == base) {
            score += 10.0 - (rank as f64) * 0.1;
        }
        if CHARACTER.contains(&base) {
            score -= 5.0;
        }
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, voice.index));
        }
    }
    best.map(|(_, idx)| idx)
}

pub struct Speaker(Retained<AVSpeechSynthesizer>);
impl Speaker {
    pub fn new() -> Self {
        Self(unsafe { AVSpeechSynthesizer::new() })
    }
    pub fn stop(&self) {
        unsafe {
            self.0.stopSpeakingAtBoundary(AVSpeechBoundary::Immediate);
        }
    }
    pub fn toggle(&self, text: &str) -> Result<(), String> {
        if unsafe { self.0.isSpeaking() } {
            self.stop();
            return Ok(());
        }
        if text.trim().is_empty() {
            return Ok(());
        }
        let text = NSString::from_str(text);
        let language = unsafe { NLLanguageRecognizer::dominantLanguageForString(&text) }
            .ok_or("无法识别原文语言")?
            .to_string();
        let code = language.split('-').next().unwrap_or_default();
        let voices = unsafe { AVSpeechSynthesisVoice::speechVoices() };
        let candidates: Vec<VoiceCandidate> = voices
            .iter()
            .enumerate()
            .map(|(index, v)| {
                let quality: isize = unsafe { objc2::msg_send![&*v, quality] };
                let traits: usize = unsafe { objc2::msg_send![&*v, voiceTraits] };
                VoiceCandidate {
                    index,
                    name: unsafe { v.name() }.to_string(),
                    language: unsafe { v.language() }.to_string(),
                    quality,
                    novelty: (traits & 1) != 0,
                }
            })
            .collect();
        let best = pick_best_voice(&candidates, code).ok_or("本机没有该语言的语音")?;
        let voice = voices.objectAtIndex(best);
        unsafe {
            let utterance = AVSpeechUtterance::speechUtteranceWithString(&text);
            utterance.setVoice(Some(&voice));
            self.0.speakUtterance(&utterance);
        }
        Ok(())
    }
}

#[repr(C)]
struct HotkeyId {
    signature: u32,
    id: u32,
}
#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}
type Ptr = *mut c_void;
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetEventDispatcherTarget() -> Ptr;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotkeyId,
        target: Ptr,
        options: u32,
        reference: *mut Ptr,
    ) -> i32;
    fn UnregisterEventHotKey(reference: Ptr) -> i32;
    fn InstallEventHandler(
        target: Ptr,
        callback: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> i32,
        count: u32,
        types: *const EventType,
        context: Ptr,
        reference: *mut Ptr,
    ) -> i32;
    fn RemoveEventHandler(reference: Ptr) -> i32;
    fn GetEventParameter(
        event: Ptr,
        name: u32,
        kind: u32,
        actual_type: Ptr,
        size: u32,
        actual_size: Ptr,
        data: Ptr,
    ) -> i32;
}

static PRESS: AtomicU32 = AtomicU32::new(0);
unsafe extern "C" fn pressed(_: Ptr, event: Ptr, _: Ptr) -> i32 {
    let mut key = HotkeyId {
        signature: 0,
        id: 0,
    };
    let status = unsafe {
        GetEventParameter(
            event,
            0x2d2d2d2d,
            0x686b6964,
            ptr::null_mut(),
            8,
            ptr::null_mut(),
            (&mut key as *mut HotkeyId).cast(),
        )
    };
    if status == 0 && key.signature == 0x41495454 {
        PRESS.store(key.id, Ordering::Release);
    }
    status
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Combo {
    pub key_code: u32,
    pub modifiers: u32,
    pub key: String,
}

pub struct Hotkeys {
    handler: Ptr,
    keys: [Ptr; 2],
    active: [Option<(u32, u32)>; 2],
}
impl Hotkeys {
    pub fn new() -> Self {
        let mut handler = ptr::null_mut();
        let event = EventType {
            class: 0x6b657962,
            kind: 5,
        };
        unsafe {
            InstallEventHandler(
                GetEventDispatcherTarget(),
                pressed,
                1,
                &event,
                ptr::null_mut(),
                &mut handler,
            );
        }
        Self {
            handler,
            keys: [ptr::null_mut(); 2],
            active: [None; 2],
        }
    }

    pub fn take() -> u32 {
        PRESS.swap(0, Ordering::AcqRel)
    }

    pub fn is_registered(&self, index: usize) -> bool {
        !self.keys[index].is_null()
    }

    pub fn register(&mut self, index: usize, combo: &Combo) -> bool {
        if self.handler.is_null() || combo.modifiers & 0x1800 == 0 || combo.key.is_empty() {
            return false;
        }
        if !self.keys[index].is_null()
            && self.active[index] == Some((combo.key_code, combo.modifiers))
        {
            return true;
        }
        let mut key = ptr::null_mut();
        let id = HotkeyId {
            signature: 0x41495454,
            id: if index == 0 { 1 } else { 3 },
        };
        let status = unsafe {
            RegisterEventHotKey(
                combo.key_code,
                combo.modifiers,
                id,
                GetEventDispatcherTarget(),
                1,
                &mut key,
            )
        };
        if status != 0 {
            return false;
        }
        self.clear(index);
        self.keys[index] = key;
        self.active[index] = Some((combo.key_code, combo.modifiers));
        true
    }

    pub fn clear(&mut self, index: usize) {
        if !self.keys[index].is_null() {
            unsafe {
                UnregisterEventHotKey(self.keys[index]);
            }
            self.keys[index] = ptr::null_mut();
            self.active[index] = None;
        }
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.clear(0);
        self.clear(1);
        if !self.handler.is_null() {
            unsafe {
                RemoveEventHandler(self.handler);
            }
        }
    }
}

pub fn stored_combo(defaults: &NSUserDefaults, index: usize) -> Option<Combo> {
    let key = if index == 0 {
        "hotkey.translateSelection"
    } else {
        "hotkey.openWindow"
    };
    if let Some(data) = defaults.dataForKey(&NSString::from_str(key)) {
        if data.is_empty() {
            return None;
        }
        if let Ok(combo) = serde_json::from_slice(&data.to_vec()) {
            return Some(combo);
        }
    }
    Some(Combo {
        key_code: if index == 0 { 2 } else { 0 },
        modifiers: 1 << 11,
        key: if index == 0 { "D" } else { "A" }.into(),
    })
}

pub fn store_combo(defaults: &NSUserDefaults, index: usize, combo: Option<&Combo>) {
    let key = if index == 0 {
        "hotkey.translateSelection"
    } else {
        "hotkey.openWindow"
    };
    let bytes = combo
        .map(|v| serde_json::to_vec(v).unwrap())
        .unwrap_or_default();
    unsafe {
        defaults.setObject_forKey(Some(&NSData::with_bytes(&bytes)), &NSString::from_str(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swift_hotkey_preferences() {
        let data = br#"{"keyCode":2,"modifiers":2048,"key":"D"}"#;
        let combo: Combo = serde_json::from_slice(data).unwrap();
        assert_eq!(combo.key_code, 2);
        assert_eq!(combo.modifiers, 1 << 11);
        assert_eq!(
            serde_json::to_value(&combo).unwrap(),
            serde_json::from_slice::<serde_json::Value>(data).unwrap()
        );
    }
    #[test]
    fn named_board_roundtrip() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let first = NSPasteboardItem::new();
        let second = NSPasteboardItem::new();
        let ty = NSString::from_str("com.listenergao.ai-translate.test");
        let text = unsafe { NSPasteboardTypeString };
        first.setString_forType(&NSString::from_str("one"), text);
        first.setData_forType(&NSData::with_bytes(&[0, 1, 2, 3]), &ty);
        second.setString_forType(&NSString::from_str("two"), text);
        restore(&board, vec![first, second]);
        let items = snapshot(&board).unwrap();
        board.clearContents();
        restore(&board, items);
        let result = board.pasteboardItems().unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(
            result.objectAtIndex(0).dataForType(&ty).unwrap().to_vec(),
            [0, 1, 2, 3]
        );
        assert_eq!(
            result
                .objectAtIndex(1)
                .stringForType(text)
                .unwrap()
                .to_string(),
            "two"
        );
    }

    #[test]
    fn voice_picker_filters_novelty_and_prefers_region() {
        let list = vec![
            VoiceCandidate {
                index: 0,
                name: "Boing".into(),
                language: "en-US".into(),
                quality: 2,
                novelty: true,
            },
            VoiceCandidate {
                index: 1,
                name: "Sinji".into(),
                language: "zh-HK".into(),
                quality: 1,
                novelty: false,
            },
            VoiceCandidate {
                index: 2,
                name: "Tingting".into(),
                language: "zh-CN".into(),
                quality: 1,
                novelty: false,
            },
            VoiceCandidate {
                index: 3,
                name: "Samantha".into(),
                language: "en-US".into(),
                quality: 1,
                novelty: false,
            },
        ];
        assert_eq!(pick_best_voice(&list, "zh"), Some(2));
        assert_eq!(pick_best_voice(&list, "en"), Some(3));
    }
}
