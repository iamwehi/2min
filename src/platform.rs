//! AppKit: the floating glass panel, file icons and the Spotlight shortcut check.
use std::cell::RefCell;
use std::process::Command;

use iced::Size;
use iced::window::Window;
use iced::window::raw_window_handle::RawWindowHandle;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

use crate::lua::{Glass, GlassStyle};

thread_local! {
    static MATERIAL: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
}

fn ns_window(window: &dyn Window) -> Option<(Retained<NSView>, Retained<NSWindow>)> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
    // SAFETY: winit hands out a pointer to its live NSView, and iced runs this on the main thread.
    let view = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }?;
    let window = view.window()?;
    Some((view, window))
}

pub fn setup(window: &dyn Window) {
    let (Some(mtm), Some((_, window))) = (MainThreadMarker::new(), ns_window(window)) else { return };
    NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Transient
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(true);
    window.setLevel(NSPopUpMenuWindowLevel);
}

/// Puts the native material behind the view iced draws into.
pub fn glass(window: &dyn Window, glass: Glass, height: f32) {
    let (Some(mtm), Some((view, window))) = (MainThreadMarker::new(), ns_window(window)) else { return };
    MATERIAL.with_borrow_mut(|slot| {
        if let Some(old) = slot.take() {
            old.removeFromSuperview();
        }
        // SAFETY: the superview is used at once, while the window is alive.
        let Some(parent) = (unsafe { view.superview() }) else { return };
        if glass.style == GlassStyle::None {
            window.invalidateShadow();
            return;
        }
        let tint = glass.tint.map(|hex| ns_color(hex.0));
        let frame = strip(&view, height);
        let radius = f64::from(glass.radius);
        let material: Retained<NSView> = if AnyClass::get(c"NSGlassEffectView").is_some() {
            let material = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), frame);
            material.setCornerRadius(radius);
            material.setTintColor(tint.as_deref());
            material.setStyle(match glass.style {
                GlassStyle::Clear => NSGlassEffectViewStyle::Clear,
                _ => NSGlassEffectViewStyle::Regular,
            });
            Retained::into_super(material)
        } else {
            let material = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
            material.setMaterial(NSVisualEffectMaterial::Popover);
            material.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            material.setState(NSVisualEffectState::Active);
            material.setWantsLayer(true);
            if let Some(layer) = material.layer() {
                layer.setCornerRadius(radius);
                layer.setMasksToBounds(true);
            }
            Retained::into_super(material)
        };
        parent.addSubview_positioned_relativeTo(&material, NSWindowOrderingMode::Below, Some(&view));
        *slot = Some(material);
        window.invalidateShadow();
    });
}

/// The top part of the view, in its superview's coordinates.
fn strip(view: &NSView, height: f32) -> NSRect {
    let frame = view.frame();
    let height = f64::from(height).min(frame.size.height);
    let y = frame.origin.y + frame.size.height - height;
    NSRect::new(NSPoint::new(frame.origin.x, y), NSSize::new(frame.size.width, height))
}

/// Matches the glass to the content. The window itself keeps its size: resizing it would rebuild the
/// drawing surface and stretch the last frame, which shows as flicker while typing.
pub fn fit(window: &dyn Window, height: f32) {
    let Some((view, window)) = ns_window(window) else { return };
    MATERIAL.with_borrow(|material| {
        if let Some(material) = material {
            // The spring sets every frame; AppKit must not add an animation of its own.
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(0.0);
            material.setFrame(strip(&view, height));
            NSAnimationContext::endGrouping();
        }
    });
    window.invalidateShadow();
}

/// Recolors the glass. The material before macOS 26 has no tint.
pub fn tint(color: Option<iced::Color>) {
    if AnyClass::get(c"NSGlassEffectView").is_none() {
        return;
    }
    MATERIAL.with_borrow(|material| {
        if let Some(glass) = material.as_ref().and_then(|material| material.downcast_ref::<NSGlassEffectView>()) {
            glass.setTintColor(color.map(ns_color).as_deref());
        }
    });
}

fn ns_color(c: iced::Color) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(c.r.into(), c.g.into(), c.b.into(), c.a.into())
}

/// Whether the user turned on Reduce Motion.
pub fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Resizes around the top center.
pub fn resize(window: &dyn Window, size: Size) {
    let Some((_, window)) = ns_window(window) else { return };
    let old = window.frame();
    let (width, height) = (f64::from(size.width), f64::from(size.height));
    let origin = NSPoint::new(
        (old.origin.x + (old.size.width - width) / 2.0).round(),
        old.origin.y + old.size.height - height,
    );
    window.setFrame_display(NSRect::new(origin, NSSize::new(width, height)), true);
    window.invalidateShadow();
}

/// Shows the panel on the screen with the pointer. Returns whether the system is in dark mode.
pub fn show(window: &dyn Window) -> bool {
    let (Some(mtm), Some((_, window))) = (MainThreadMarker::new(), ns_window(window)) else { return true };
    let app = NSApplication::sharedApplication(mtm);
    let mouse = NSEvent::mouseLocation();
    let within = |r: NSRect| {
        (r.origin.x..=r.origin.x + r.size.width).contains(&mouse.x)
            && (r.origin.y..=r.origin.y + r.size.height).contains(&mouse.y)
    };
    let screens = NSScreen::screens(mtm);
    if let Some(screen) = screens.iter().find(|s| within(s.frame())).or_else(|| NSScreen::mainScreen(mtm)) {
        let (area, frame) = (screen.visibleFrame(), window.frame());
        window.setFrameTopLeftPoint(NSPoint::new(
            (area.origin.x + (area.size.width - frame.size.width) / 2.0).round(),
            // Near the top, but never so low that a full-height panel runs off the screen.
            (area.origin.y + (area.size.height * 0.8).max(frame.size.height.min(area.size.height))).round(),
        ));
    }
    window.setAlphaValue(1.0);
    app.unhideWithoutActivation();
    // Scripted runs must not take the keyboard from whoever is using the computer.
    if cfg!(debug_assertions) && std::env::var_os("TWOMIN_DRIVE").is_some() {
        window.orderFrontRegardless();
        return dark(&app);
    }
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    window.makeKeyAndOrderFront(None);
    dark(&app)
}

fn dark(app: &NSApplication) -> bool {
    app.effectiveAppearance().name().to_string().contains("Dark")
}

/// Makes the panel disappear at once, while its last frame is still on the way to the screen.
pub fn conceal(window: &dyn Window) {
    if let Some((_, window)) = ns_window(window) {
        window.setAlphaValue(0.0);
    }
}

/// Hiding the app, not only its window, gives focus back to the app that had it.
pub fn hide(window: &dyn Window) {
    let (Some(mtm), Some((_, window))) = (MainThreadMarker::new(), ns_window(window)) else { return };
    window.orderOut(None);
    NSApplication::sharedApplication(mtm).hide(None);
}

pub const ICON: usize = 64;

/// The Finder icon of a file, as ICON x ICON RGBA pixels.
pub fn icon(path: &str) -> Option<Vec<u8>> {
    if !std::path::Path::new(path).exists() {
        return None;
    }
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
    draw(|frame| icon.drawInRect(frame))
}

/// An emoji as macOS draws it. The text engine of iced takes many of them apart.
pub fn emoji(text: &str) -> Option<Vec<u8>> {
    let text = NSString::from_str(text);
    let font = NSFont::systemFontOfSize(ICON as f64 * 0.75);
    // SAFETY: the name is a constant of AppKit, and the value is the font it asks for.
    let style = unsafe { NSDictionary::from_slices(&[NSFontAttributeName], &[font.as_ref() as &AnyObject]) };
    draw(|frame| {
        // SAFETY: the attributes have the right types, see above.
        unsafe {
            let size = text.sizeWithAttributes(Some(&style));
            let at = NSPoint::new((frame.size.width - size.width) / 2.0, (frame.size.height - size.height) / 2.0);
            text.drawAtPoint_withAttributes(at, Some(&style));
        }
    })
}

/// Pixels of whatever `paint` draws into a square of ICON points.
fn draw(paint: impl FnOnce(NSRect)) -> Option<Vec<u8>> {
    let side = ICON as isize;
    // SAFETY: a null plane pointer asks AppKit to allocate the pixels itself.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), side, side, 8, 4, true, false, NSDeviceRGBColorSpace, side * 4, 32,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(ICON as f64, ICON as f64));
    paint(frame);
    context.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();
    let data = bitmap.bitmapData();
    if data.is_null() {
        return None;
    }
    // SAFETY: the bitmap was created with exactly this many bytes and is alive.
    let mut pixels = unsafe { std::slice::from_raw_parts(data, ICON * ICON * 4) }.to_vec();
    // AppKit premultiplies; iced expects straight alpha.
    for [r, g, b, a] in pixels.as_chunks_mut::<4>().0 {
        if *a > 0 {
            for c in [r, g, b] {
                *c = u8::try_from(u32::from(*c) * 255 / u32::from(*a)).unwrap_or(255);
            }
        }
    }
    Some(pixels)
}

/// Whether Spotlight still answers to Command-Space. The setting is absent until someone changes it.
pub fn spotlight_owns_command_space() -> bool {
    let read = |field: &str| {
        let script = format!(
            "/usr/bin/defaults export com.apple.symbolichotkeys - | /usr/bin/plutil -extract AppleSymbolicHotKeys.64.{field} raw -o - -"
        );
        let output = Command::new("/bin/sh").args(["-c", &script]).output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    if matches!(read("enabled").as_deref(), Some("false" | "0")) {
        return false;
    }
    // Parameters are character, key code and modifiers: 49 is Space, 1048576 is Command alone.
    match (read("value.parameters.1"), read("value.parameters.2")) {
        (Some(key), Some(modifiers)) => key == "49" && modifiers == "1048576",
        _ => true,
    }
}
