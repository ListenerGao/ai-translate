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

// SMAppService 只允许正式安装的 App 修改自己的登录项。
fn login_service() -> Option<Retained<objc2_foundation::NSObject>> {
    let path = objc2_foundation::NSBundle::mainBundle()
        .bundlePath()
        .to_string();
    let installed = std::env::home_dir()?.join("Applications/AI Translate.app");
    if std::path::Path::new(&path) != installed {
        return None;
    }
    let class = objc2::runtime::AnyClass::get(c"SMAppService")?;
    unsafe { objc2::msg_send![class, mainAppService] }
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
            for ty in item.types().iter() {
                let data = item.dataForType(&ty)?;
                if !new.setData_forType(&data, &ty) {
                    return None;
                }
            }
            copied.push(new);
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
        .unwrap()
        .visibleFrame();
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
        let text = NSString::from_str(text);
        let language = unsafe { NLLanguageRecognizer::dominantLanguageForString(&text) }
            .ok_or("无法识别原文语言")?
            .to_string();
        let code = language.split('-').next().unwrap_or_default();
        let voices = unsafe { AVSpeechSynthesisVoice::speechVoices() };
        let voice = voices
            .iter()
            .find(|v| unsafe { v.language() }.to_string().split('-').next() == Some(code))
            .ok_or("本机没有该语言的语音")?;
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
        }
    }

    pub fn take() -> u32 {
        PRESS.swap(0, Ordering::AcqRel)
    }

    pub fn register(&mut self, index: usize, combo: &Combo) -> bool {
        if self.handler.is_null() || combo.modifiers & 0x1800 == 0 || combo.key.is_empty() {
            return false;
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
        true
    }

    pub fn clear(&mut self, index: usize) {
        if !self.keys[index].is_null() {
            unsafe {
                UnregisterEventHotKey(self.keys[index]);
            }
            self.keys[index] = ptr::null_mut();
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
}
