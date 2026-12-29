//! Pure-Rust custom non-activating `NSPanel` candidate bar and mode toast for macOS.
//!
//! Renders crisp rounded cards in macOS Fluent Light/Dark (Auto) or Classic KeyKey Purple,
//! supporting both Vertical and Horizontal candidate layouts, `1-9, 0` key badges,
//! page indicators, reverse-lookup tooltips, multi-display screen clamping, and mouse clicks.

use std::cell::{OnceCell, RefCell};

use keykey_engine::engine::{AppearanceSettings, StepSnapshot};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSApplication, NSBackingStoreType, NSBezierPath, NSColor, NSEvent, NSFont,
    NSFontAttributeName, NSForegroundColorAttributeName, NSPanel, NSScreen, NSStringDrawing,
    NSView, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

/// Callback invoked on main thread when user clicks a candidate row/pill at page index `0..N`.
pub type CandidateClickCallback = Box<dyn Fn(usize) + 'static>;

#[derive(Debug, Clone, Default)]
pub struct CandidateDisplayModel {
    pub candidates: Vec<String>,
    pub selection_keys: Vec<char>,
    pub highlighted_index: usize,
    pub current_page: usize,
    pub page_count: usize,
    pub tooltip: String,
    pub theme_mode: String,
    pub font_size: f64,
    /// Hit-test rectangles in view coordinates (one per displayed candidate).
    pub item_rects: Vec<NSRect>,
}

#[derive(Clone, Copy)]
struct ThemePalette {
    bg: (f64, f64, f64, f64),
    border: (f64, f64, f64, f64),
    text: (f64, f64, f64, f64),
    key_label: (f64, f64, f64, f64),
    highlight_bg: (f64, f64, f64, f64),
    highlight_text: (f64, f64, f64, f64),
    highlight_key: (f64, f64, f64, f64),
    footer_text: (f64, f64, f64, f64),
}

fn system_is_dark(mtm: MainThreadMarker) -> bool {
    let app = NSApplication::sharedApplication(mtm);
    let appearance: Retained<NSAppearance> = app.effectiveAppearance();
    let name = appearance.name().to_string();
    name.contains("Dark")
}

fn resolve_palette(theme_mode: &str, mtm: MainThreadMarker) -> ThemePalette {
    let effective = match theme_mode {
        "Classic" => "Classic",
        "Dark" => "Dark",
        "Light" => "Light",
        _ => {
            if system_is_dark(mtm) {
                "Dark"
            } else {
                "Light"
            }
        }
    };

    match effective {
        // Classic KeyKey Purple theme
        "Classic" => ThemePalette {
            bg: (0.29, 0.16, 0.42, 0.96),
            border: (0.58, 0.41, 0.78, 0.95),
            text: (0.98, 0.97, 1.0, 1.0),
            key_label: (0.86, 0.76, 0.99, 1.0),
            highlight_bg: (0.96, 0.80, 0.25, 1.0),
            highlight_text: (0.14, 0.08, 0.22, 1.0),
            highlight_key: (0.25, 0.14, 0.36, 1.0),
            footer_text: (0.84, 0.78, 0.94, 0.95),
        },
        // macOS Dark Fluent
        "Dark" => ThemePalette {
            bg: (0.14, 0.14, 0.16, 0.95),
            border: (0.30, 0.31, 0.35, 0.90),
            text: (0.95, 0.95, 0.97, 1.0),
            key_label: (0.64, 0.68, 0.76, 1.0),
            highlight_bg: (0.15, 0.45, 0.92, 0.95),
            highlight_text: (1.0, 1.0, 1.0, 1.0),
            highlight_key: (0.85, 0.92, 1.0, 1.0),
            footer_text: (0.68, 0.71, 0.77, 1.0),
        },
        // macOS Light Fluent
        _ => ThemePalette {
            bg: (0.98, 0.98, 0.99, 0.97),
            border: (0.80, 0.82, 0.86, 0.95),
            text: (0.11, 0.12, 0.14, 1.0),
            key_label: (0.43, 0.46, 0.52, 1.0),
            highlight_bg: (0.11, 0.44, 0.94, 0.95),
            highlight_text: (1.0, 1.0, 1.0, 1.0),
            highlight_key: (0.86, 0.93, 1.0, 1.0),
            footer_text: (0.42, 0.45, 0.51, 1.0),
        },
    }
}

fn color_rgba(c: (f64, f64, f64, f64)) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(c.0, c.1, c.2, c.3)
}

fn text_attrs(font: &NSFont, color: &NSColor) -> Retained<NSDictionary<NSString, AnyObject>> {
    unsafe {
        let keys: [&NSString; 2] = [NSFontAttributeName, NSForegroundColorAttributeName];
        let font_obj: &AnyObject = &*(font as *const NSFont as *const AnyObject);
        let color_obj: &AnyObject = &*(color as *const NSColor as *const AnyObject);
        let vals: [&AnyObject; 2] = [font_obj, color_obj];
        NSDictionary::from_slices(&keys, &vals)
    }
}

fn measure_text(s: &str, attrs: &NSDictionary<NSString, AnyObject>) -> NSSize {
    let ns = NSString::from_str(s);
    unsafe { ns.sizeWithAttributes(Some(attrs)) }
}

fn format_selection_badge(selection_keys: &[char], idx: usize) -> String {
    let key_ch = selection_keys
        .get(idx)
        .copied()
        .unwrap_or_else(|| {
            if idx == 9 {
                '0'
            } else {
                char::from_digit((idx + 1) as u32, 10).unwrap_or(' ')
            }
        });
    match key_ch {
        '!' => "⇧1".to_string(),
        '@' => "⇧2".to_string(),
        '#' => "⇧3".to_string(),
        '$' => "⇧4".to_string(),
        '%' => "⇧5".to_string(),
        '^' => "⇧6".to_string(),
        '&' => "⇧7".to_string(),
        '*' => "⇧8".to_string(),
        '(' => "⇧9".to_string(),
        other => format!("{other}."),
    }
}

fn is_associated_mode(selection_keys: &[char]) -> bool {
    matches!(selection_keys.first(), Some('!'))
}

fn draw_text(s: &str, point: NSPoint, attrs: &NSDictionary<NSString, AnyObject>) {
    let ns = NSString::from_str(s);
    unsafe {
        ns.drawAtPoint_withAttributes(point, Some(attrs));
    }
}

pub struct CandidateViewIvars {
    model: RefCell<CandidateDisplayModel>,
    on_click: RefCell<Option<CandidateClickCallback>>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "KeyKeyCandidateView"]
    #[ivars = CandidateViewIvars]
    pub struct KeyKeyCandidateView;

    impl KeyKeyCandidateView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let mtm = MainThreadMarker::from(self);
            let bounds = self.bounds();
            let model = self.ivars().model.borrow().clone();
            let palette = resolve_palette(&model.theme_mode, mtm);

            // Outer rounded card background + 1pt border
            let card_rect = CGRect::new(
                CGPoint::new(bounds.origin.x + 0.5, bounds.origin.y + 0.5),
                CGSize::new(
                    (bounds.size.width - 1.0).max(1.0),
                    (bounds.size.height - 1.0).max(1.0),
                ),
            );
            let bg_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(card_rect, 9.0, 9.0);
            color_rgba(palette.bg).setFill();
            bg_path.fill();
            color_rgba(palette.border).setStroke();
            bg_path.setLineWidth(1.0);
            bg_path.stroke();

            let font_sz = model.font_size.clamp(12.0, 28.0);
            let main_font = NSFont::systemFontOfSize(font_sz);
            let key_font = NSFont::systemFontOfSize((font_sz - 2.5).max(10.0));
            let footer_font = NSFont::systemFontOfSize((font_sz - 3.0).max(10.0));

            let normal_text_color = color_rgba(palette.text);
            let normal_key_color = color_rgba(palette.key_label);
            let hi_text_color = color_rgba(palette.highlight_text);
            let hi_key_color = color_rgba(palette.highlight_key);
            let hi_bg_color = color_rgba(palette.highlight_bg);
            let footer_color = color_rgba(palette.footer_text);

            let normal_attrs = text_attrs(&main_font, &normal_text_color);
            let key_attrs = text_attrs(&key_font, &normal_key_color);
            let hi_attrs = text_attrs(&main_font, &hi_text_color);
            let hi_key_attrs = text_attrs(&key_font, &hi_key_color);
            let footer_attrs = text_attrs(&footer_font, &footer_color);

            for (idx, cand) in model.candidates.iter().enumerate() {
                let Some(&rect) = model.item_rects.get(idx) else {
                    continue;
                };
                let is_hi = idx == model.highlighted_index;
                if is_hi {
                    let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, 6.0, 6.0);
                    hi_bg_color.setFill();
                    pill.fill();
                }

                let key_str = format_selection_badge(&model.selection_keys, idx);
                let k_attrs = if is_hi { &hi_key_attrs } else { &key_attrs };
                let c_attrs = if is_hi { &hi_attrs } else { &normal_attrs };

                let k_sz = measure_text(&key_str, k_attrs);
                let c_sz = measure_text(cand, c_attrs);

                let key_x = rect.origin.x + 8.0;
                let key_y = rect.origin.y + (rect.size.height - k_sz.height) * 0.5;
                draw_text(&key_str, NSPoint::new(key_x, key_y), k_attrs);

                let cand_x = key_x + k_sz.width + 6.0;
                let cand_y = rect.origin.y + (rect.size.height - c_sz.height) * 0.5;
                draw_text(cand, NSPoint::new(cand_x, cand_y), c_attrs);
            }

            // Optional footer: associated-phrase hint, tooltip, and/or page indicator
            let mut footer_parts = Vec::new();
            if is_associated_mode(&model.selection_keys) {
                footer_parts.push("聯想字 (⇧1–9)".to_string());
            }
            if !model.tooltip.is_empty() {
                footer_parts.push(model.tooltip.clone());
            }
            if model.page_count > 1 {
                footer_parts.push(format!("{}/{}", model.current_page + 1, model.page_count));
            }
            if !footer_parts.is_empty() {
                let footer = footer_parts.join("  ·  ");
                let f_sz = measure_text(&footer, &footer_attrs);
                let fx = 10.0;
                let fy = bounds.size.height - f_sz.height - 6.0;
                draw_text(&footer, NSPoint::new(fx, fy), &footer_attrs);
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let win_pt = event.locationInWindow();
            let view_pt = self.convertPoint_fromView(win_pt, None);
            let clicked_idx = {
                let model = self.ivars().model.borrow();
                model.item_rects.iter().position(|r| {
                    view_pt.x >= r.origin.x
                        && view_pt.x <= r.origin.x + r.size.width
                        && view_pt.y >= r.origin.y
                        && view_pt.y <= r.origin.y + r.size.height
                })
            };
            if let Some(idx) = clicked_idx {
                if let Some(cb) = self.ivars().on_click.borrow().as_ref() {
                    cb(idx);
                }
            }
        }
    }
);

impl KeyKeyCandidateView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>();
        let this = this.set_ivars(CandidateViewIvars {
            model: RefCell::new(CandidateDisplayModel::default()),
            on_click: RefCell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 40.0))] }
    }
}

pub struct CandidatePanel {
    panel: Retained<NSPanel>,
    view: Retained<KeyKeyCandidateView>,
}

impl CandidatePanel {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(220.0, 40.0));
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            rect,
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        panel.setFloatingPanel(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setHidesOnDeactivate(false);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        // Above normal popup menus & Spotlight overlays (NSPopUpMenuWindowLevel = 101)
        panel.setLevel(103);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );

        let view = KeyKeyCandidateView::new(mtm);
        panel.setContentView(Some(&view));

        Self { panel, view }
    }

    pub fn set_click_callback(&self, cb: CandidateClickCallback) {
        *self.view.ivars().on_click.borrow_mut() = Some(cb);
    }

    pub fn hide(&self) {
        self.panel.orderOut(None);
    }

    pub fn update_and_show(
        &self,
        snapshot: &StepSnapshot,
        appearance: &AppearanceSettings,
        cursor_rect: NSRect,
        mtm: MainThreadMarker,
    ) {
        if !snapshot.candidate_visible || snapshot.candidates.is_empty() {
            if snapshot.tool_tip_text.is_empty() {
                self.hide();
                return;
            }
        }

        let font_sz = (appearance.candidate_font_size as f64).clamp(13.0, 26.0);
        let main_font = NSFont::systemFontOfSize(font_sz);
        let key_font = NSFont::systemFontOfSize((font_sz - 2.5).max(10.0));
        let footer_font = NSFont::systemFontOfSize((font_sz - 3.0).max(10.0));
        let dummy_color = NSColor::blackColor();
        let main_attrs = text_attrs(&main_font, &dummy_color);
        let key_attrs = text_attrs(&key_font, &dummy_color);
        let footer_attrs = text_attrs(&footer_font, &dummy_color);

        let pad_x: CGFloat = 8.0;
        let pad_y: CGFloat = 8.0;
        let row_h: CGFloat = (font_sz + 12.0).max(26.0);
        let gap: CGFloat = 3.0;

        let is_assoc = is_associated_mode(&snapshot.selection_keys);
        let has_footer = is_assoc || !snapshot.tool_tip_text.is_empty() || snapshot.page_count > 1;
        let footer_str = {
            let mut parts = Vec::new();
            if is_assoc {
                parts.push("聯想字 (⇧1–9)".to_string());
            }
            if !snapshot.tool_tip_text.is_empty() {
                parts.push(snapshot.tool_tip_text.clone());
            }
            if snapshot.page_count > 1 {
                parts.push(format!("{}/{}", snapshot.current_page + 1, snapshot.page_count));
            }
            parts.join("  ·  ")
        };
        let footer_sz = if has_footer {
            measure_text(&footer_str, &footer_attrs)
        } else {
            NSSize::new(0.0, 0.0)
        };
        let footer_h = if has_footer { footer_sz.height + 10.0 } else { 0.0 };

        let mut item_rects = Vec::with_capacity(snapshot.candidates.len());
        let (panel_w, panel_h): (CGFloat, CGFloat);

        if snapshot.candidate_horizontal {
            let mut x = pad_x;
            for (idx, cand) in snapshot.candidates.iter().enumerate() {
                let k_sz = measure_text(&format_selection_badge(&snapshot.selection_keys, idx), &key_attrs);
                let c_sz = measure_text(cand, &main_attrs);
                let w = (8.0 + k_sz.width + 6.0 + c_sz.width + 10.0).max(46.0);
                item_rects.push(NSRect::new(NSPoint::new(x, pad_y), NSSize::new(w, row_h)));
                x += w + gap;
            }
            let content_w = (x - gap + pad_x).max(footer_sz.width + 24.0).max(120.0);
            panel_w = content_w;
            panel_h = pad_y * 2.0 + if snapshot.candidates.is_empty() { 0.0 } else { row_h } + footer_h;
        } else {
            let mut max_w: CGFloat = 150.0;
            for (idx, cand) in snapshot.candidates.iter().enumerate() {
                let k_sz = measure_text(&format_selection_badge(&snapshot.selection_keys, idx), &key_attrs);
                let c_sz = measure_text(cand, &main_attrs);
                let w = 8.0 + k_sz.width + 6.0 + c_sz.width + 16.0;
                if w > max_w {
                    max_w = w;
                }
            }
            max_w = max_w.max(footer_sz.width + 20.0).min(460.0);
            let mut y = pad_y;
            for _ in &snapshot.candidates {
                item_rects.push(NSRect::new(NSPoint::new(pad_x, y), NSSize::new(max_w, row_h)));
                y += row_h + gap;
            }
            panel_w = max_w + pad_x * 2.0;
            panel_h = if snapshot.candidates.is_empty() {
                pad_y * 2.0 + footer_h
            } else {
                y - gap + pad_y + footer_h
            };
        }

        let model = CandidateDisplayModel {
            candidates: snapshot.candidates.clone(),
            selection_keys: snapshot.selection_keys.clone(),
            highlighted_index: snapshot.highlighted_candidate_index,
            current_page: snapshot.current_page,
            page_count: snapshot.page_count,
            tooltip: snapshot.tool_tip_text.clone(),
            theme_mode: appearance.theme_mode.clone(),
            font_size: font_sz,
            item_rects,
        };
        *self.view.ivars().model.borrow_mut() = model;

        let origin = compute_panel_origin(cursor_rect, NSSize::new(panel_w, panel_h), mtm);
        let frame = NSRect::new(origin, NSSize::new(panel_w, panel_h));
        self.panel.setFrame_display(frame, true);
        self.view.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(panel_w, panel_h),
        ));
        self.view.setNeedsDisplay(true);
        self.panel.orderFront(None);
    }
}

/// Computes a screen-clamped Cocoa bottom-left origin for a panel anchored to `cursor_rect`.
/// Places the panel just below the cursor line, flipping above if it would clip the bottom edge.
fn compute_panel_origin(
    cursor_rect: NSRect,
    panel_size: NSSize,
    mtm: MainThreadMarker,
) -> NSPoint {
    let margin: CGFloat = 6.0;
    let screens = NSScreen::screens(mtm);

    // Find screen containing cursor_rect, falling back to mainScreen or first screen
    let mut visible_frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0));
    let mut found = false;
    let cx = cursor_rect.origin.x;
    let cy = cursor_rect.origin.y;

    for i in 0..screens.count() {
        let screen = screens.objectAtIndex(i);
        let frame = screen.frame();
        if cx >= frame.origin.x
            && cx <= frame.origin.x + frame.size.width
            && cy >= frame.origin.y
            && cy <= frame.origin.y + frame.size.height
        {
            visible_frame = screen.visibleFrame();
            found = true;
            break;
        }
    }
    if !found {
        if let Some(main) = NSScreen::mainScreen(mtm) {
            visible_frame = main.visibleFrame();
        }
    }

    // Defensive fallback if client returned (0, 0) rect
    let anchor_x = if cursor_rect.origin.x == 0.0
        && cursor_rect.origin.y == 0.0
        && cursor_rect.size.width == 0.0
        && cursor_rect.size.height == 0.0
    {
        visible_frame.origin.x + (visible_frame.size.width - panel_size.width) * 0.5
    } else {
        cursor_rect.origin.x
    };

    let anchor_y_bottom = if cursor_rect.origin.x == 0.0
        && cursor_rect.origin.y == 0.0
        && cursor_rect.size.width == 0.0
        && cursor_rect.size.height == 0.0
    {
        visible_frame.origin.y + visible_frame.size.height * 0.35
    } else {
        cursor_rect.origin.y
    };

    let line_h = cursor_rect.size.height.max(18.0);

    // Prefer directly below the cursor line
    let mut x = anchor_x;
    let mut y = anchor_y_bottom - panel_size.height - margin;

    // Flip above cursor line if below clips past bottom of visible screen
    if y < visible_frame.origin.y + margin {
        y = anchor_y_bottom + line_h + margin;
    }

    // Clamp horizontally & vertically inside visibleFrame
    let min_x = visible_frame.origin.x + margin;
    let max_x = (visible_frame.origin.x + visible_frame.size.width - panel_size.width - margin)
        .max(min_x);
    x = x.clamp(min_x, max_x);

    let min_y = visible_frame.origin.y + margin;
    let max_y = (visible_frame.origin.y + visible_frame.size.height - panel_size.height - margin)
        .max(min_y);
    y = y.clamp(min_y, max_y);

    NSPoint::new(x, y)
}

thread_local! {
    static SHARED_PANEL: OnceCell<CandidatePanel> = const { OnceCell::new() };
}

pub fn with_shared_candidate_panel<R>(mtm: MainThreadMarker, f: impl FnOnce(&CandidatePanel) -> R) -> R {
    SHARED_PANEL.with(|cell| {
        let panel = cell.get_or_init(|| CandidatePanel::new(mtm));
        f(panel)
    })
}
