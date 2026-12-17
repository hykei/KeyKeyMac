//! Pure-Rust non-activating `NSPanel` 18-category Symbol & Snippet Picker (`Ctrl + Option + .`).
//!
//! Powered directly by `EngineRuntime::symbol_categories()` (built-in categories +
//! user `UserCannedMessages.plist`). Clicking a symbol inserts it into the active client.

use std::cell::{OnceCell, RefCell};

use keykey_engine::engine::{AppearanceSettings, SymbolCategory};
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

pub type SymbolInsertCallback = Box<dyn Fn(String) + 'static>;

#[derive(Clone, Default)]
struct SymbolPanelModel {
    categories: Vec<SymbolCategory>,
    selected_cat: usize,
    theme_mode: String,
    cat_rects: Vec<NSRect>,
    item_rects: Vec<(NSRect, String)>,
    close_rect: NSRect,
}

#[derive(Clone, Copy)]
struct SymbolPalette {
    bg: (f64, f64, f64, f64),
    sidebar_bg: (f64, f64, f64, f64),
    border: (f64, f64, f64, f64),
    cell_bg: (f64, f64, f64, f64),
    text: (f64, f64, f64, f64),
    muted: (f64, f64, f64, f64),
    accent_bg: (f64, f64, f64, f64),
    accent_text: (f64, f64, f64, f64),
}

fn resolve_symbol_palette(theme_mode: &str, mtm: MainThreadMarker) -> SymbolPalette {
    let app = NSApplication::sharedApplication(mtm);
    let appearance: Retained<NSAppearance> = app.effectiveAppearance();
    let sys_dark = appearance.name().to_string().contains("Dark");

    let mode = match theme_mode {
        "Classic" => "Classic",
        "Dark" => "Dark",
        "Light" => "Light",
        _ => {
            if sys_dark {
                "Dark"
            } else {
                "Light"
            }
        }
    };

    match mode {
        "Classic" => SymbolPalette {
            bg: (0.26, 0.14, 0.39, 0.97),
            sidebar_bg: (0.20, 0.10, 0.31, 0.98),
            border: (0.58, 0.41, 0.78, 0.95),
            cell_bg: (0.34, 0.21, 0.49, 0.85),
            text: (0.98, 0.97, 1.0, 1.0),
            muted: (0.82, 0.75, 0.94, 0.9),
            accent_bg: (0.96, 0.80, 0.25, 1.0),
            accent_text: (0.14, 0.08, 0.22, 1.0),
        },
        "Dark" => SymbolPalette {
            bg: (0.14, 0.14, 0.16, 0.96),
            sidebar_bg: (0.11, 0.11, 0.13, 0.98),
            border: (0.30, 0.31, 0.35, 0.92),
            cell_bg: (0.21, 0.22, 0.25, 0.90),
            text: (0.95, 0.95, 0.97, 1.0),
            muted: (0.67, 0.70, 0.76, 1.0),
            accent_bg: (0.15, 0.45, 0.92, 0.95),
            accent_text: (1.0, 1.0, 1.0, 1.0),
        },
        _ => SymbolPalette {
            bg: (0.98, 0.98, 0.99, 0.97),
            sidebar_bg: (0.93, 0.94, 0.96, 0.98),
            border: (0.80, 0.82, 0.86, 0.95),
            cell_bg: (0.93, 0.94, 0.96, 0.95),
            text: (0.11, 0.12, 0.14, 1.0),
            muted: (0.43, 0.46, 0.52, 1.0),
            accent_bg: (0.11, 0.44, 0.94, 0.95),
            accent_text: (1.0, 1.0, 1.0, 1.0),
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

fn draw_text(s: &str, point: NSPoint, attrs: &NSDictionary<NSString, AnyObject>) {
    let ns = NSString::from_str(s);
    unsafe {
        ns.drawAtPoint_withAttributes(point, Some(attrs));
    }
}

const PANEL_W: CGFloat = 540.0;
const PANEL_H: CGFloat = 340.0;
const SIDEBAR_W: CGFloat = 148.0;
const HEADER_H: CGFloat = 30.0;

fn compute_layout(model: &mut SymbolPanelModel) {
    model.cat_rects.clear();
    model.item_rects.clear();
    model.close_rect = NSRect::new(NSPoint::new(PANEL_W - 28.0, 5.0), NSSize::new(22.0, 20.0));

    let cat_count = model.categories.len();
    let max_visible_cats = cat_count.min(18);
    let avail_h = PANEL_H - HEADER_H - 12.0;
    let cat_h = (avail_h / (max_visible_cats.max(1) as CGFloat)).clamp(15.0, 24.0);
    for i in 0..max_visible_cats {
        let y = HEADER_H + 6.0 + (i as CGFloat) * cat_h;
        model.cat_rects.push(NSRect::new(
            NSPoint::new(6.0, y),
            NSSize::new(SIDEBAR_W - 12.0, (cat_h - 2.0).max(12.0)),
        ));
    }

    let Some(cat) = model.categories.get(model.selected_cat) else {
        return;
    };

    let grid_x = SIDEBAR_W + 10.0;
    let grid_y = HEADER_H + 10.0;
    let grid_w = PANEL_W - SIDEBAR_W - 20.0;
    let grid_h = PANEL_H - HEADER_H - 20.0;

    let is_wide = !cat.is_button_list
        || cat
            .items
            .iter()
            .take(12)
            .any(|s| s.chars().count() > 2);

    let cols: usize = if is_wide { 3 } else { 8 };
    let gap: CGFloat = 5.0;
    let cell_w = (grid_w - gap * ((cols - 1) as CGFloat)) / (cols as CGFloat);
    let cell_h: CGFloat = if is_wide { 28.0 } else { 32.0 };
    let max_rows = ((grid_h + gap) / (cell_h + gap)).floor().max(1.0) as usize;
    let max_items = cols * max_rows;

    for (idx, item) in cat.items.iter().take(max_items).enumerate() {
        let row = idx / cols;
        let col = idx % cols;
        let x = grid_x + (col as CGFloat) * (cell_w + gap);
        let y = grid_y + (row as CGFloat) * (cell_h + gap);
        model.item_rects.push((
            NSRect::new(NSPoint::new(x, y), NSSize::new(cell_w, cell_h)),
            item.clone(),
        ));
    }
}

pub struct SymbolViewIvars {
    model: RefCell<SymbolPanelModel>,
    on_insert: RefCell<Option<SymbolInsertCallback>>,
    on_close: RefCell<Option<Box<dyn Fn() + 'static>>>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "KeyKeySymbolView"]
    #[ivars = SymbolViewIvars]
    pub struct KeyKeySymbolView;

    impl KeyKeySymbolView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let mtm = MainThreadMarker::from(self);
            let bounds = self.bounds();
            let model = self.ivars().model.borrow().clone();
            let pal = resolve_symbol_palette(&model.theme_mode, mtm);

            // Outer rounded background
            let card = CGRect::new(
                CGPoint::new(0.5, 0.5),
                CGSize::new(bounds.size.width - 1.0, bounds.size.height - 1.0),
            );
            let bg_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(card, 10.0, 10.0);
            color_rgba(pal.bg).setFill();
            bg_path.fill();

            // Sidebar background
            let sidebar = CGRect::new(
                CGPoint::new(1.0, HEADER_H),
                CGSize::new(SIDEBAR_W - 1.0, bounds.size.height - HEADER_H - 1.0),
            );
            let sb_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(sidebar, 6.0, 6.0);
            color_rgba(pal.sidebar_bg).setFill();
            sb_path.fill();

            // Outer border
            color_rgba(pal.border).setStroke();
            bg_path.setLineWidth(1.0);
            bg_path.stroke();

            let title_font = NSFont::boldSystemFontOfSize(12.5);
            let cat_font = NSFont::systemFontOfSize(11.5);
            let sym_font = NSFont::systemFontOfSize(15.0);
            let wide_font = NSFont::systemFontOfSize(12.0);

            let text_col = color_rgba(pal.text);
            let muted_col = color_rgba(pal.muted);
            let accent_text_col = color_rgba(pal.accent_text);
            let accent_bg_col = color_rgba(pal.accent_bg);
            let cell_bg_col = color_rgba(pal.cell_bg);

            let title_attrs = text_attrs(&title_font, &text_col);
            let cat_attrs = text_attrs(&cat_font, &text_col);
            let cat_hi_attrs = text_attrs(&cat_font, &accent_text_col);
            let muted_attrs = text_attrs(&cat_font, &muted_col);
            let sym_attrs = text_attrs(&sym_font, &text_col);
            let wide_attrs = text_attrs(&wide_font, &text_col);

            // Header title + close button
            draw_text("符號與常用片語 (點擊插入 · Esc 關閉)", NSPoint::new(12.0, 7.0), &title_attrs);
            draw_text("✕", NSPoint::new(model.close_rect.origin.x + 5.0, 7.0), &muted_attrs);

            // Category sidebar
            for (idx, rect) in model.cat_rects.iter().enumerate() {
                let Some(cat) = model.categories.get(idx) else {
                    continue;
                };
                let is_sel = idx == model.selected_cat;
                if is_sel {
                    let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(*rect, 5.0, 5.0);
                    accent_bg_col.setFill();
                    pill.fill();
                }
                let attrs = if is_sel { &cat_hi_attrs } else { &cat_attrs };
                let sz = measure_text(&cat.name, attrs);
                let ty = rect.origin.y + (rect.size.height - sz.height) * 0.5;
                draw_text(&cat.name, NSPoint::new(rect.origin.x + 8.0, ty), attrs);
            }

            // Symbol grid cells
            for (rect, sym) in &model.item_rects {
                let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(*rect, 5.0, 5.0);
                cell_bg_col.setFill();
                pill.fill();

                let attrs = if sym.chars().count() > 2 {
                    &wide_attrs
                } else {
                    &sym_attrs
                };
                let display: String = if sym.chars().count() > 10 {
                    let mut s: String = sym.chars().take(9).collect();
                    s.push('…');
                    s
                } else {
                    sym.clone()
                };
                let sz = measure_text(&display, attrs);
                let tx = rect.origin.x + (rect.size.width - sz.width) * 0.5;
                let ty = rect.origin.y + (rect.size.height - sz.height) * 0.5;
                draw_text(&display, NSPoint::new(tx.max(rect.origin.x + 4.0), ty), attrs);
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            let hit = |r: &NSRect| {
                pt.x >= r.origin.x
                    && pt.x <= r.origin.x + r.size.width
                    && pt.y >= r.origin.y
                    && pt.y <= r.origin.y + r.size.height
            };

            let mut switched_cat = None;
            let mut picked_sym = None;
            let mut close_clicked = false;

            {
                let model = self.ivars().model.borrow();
                if hit(&model.close_rect) {
                    close_clicked = true;
                } else if let Some(idx) = model.cat_rects.iter().position(hit) {
                    switched_cat = Some(idx);
                } else if let Some((_, sym)) = model.item_rects.iter().find(|(r, _)| hit(r)) {
                    picked_sym = Some(sym.clone());
                }
            }

            if close_clicked {
                if let Some(cb) = self.ivars().on_close.borrow().as_ref() {
                    cb();
                }
                return;
            }
            if let Some(idx) = switched_cat {
                {
                    let mut model = self.ivars().model.borrow_mut();
                    model.selected_cat = idx;
                    compute_layout(&mut model);
                }
                self.setNeedsDisplay(true);
                return;
            }
            if let Some(sym) = picked_sym {
                if let Some(cb) = self.ivars().on_insert.borrow().as_ref() {
                    cb(sym);
                }
            }
        }
    }
);

impl KeyKeySymbolView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>();
        let this = this.set_ivars(SymbolViewIvars {
            model: RefCell::new(SymbolPanelModel::default()),
            on_insert: RefCell::new(None),
            on_close: RefCell::new(None),
        });
        unsafe {
            msg_send![
                super(this),
                initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(PANEL_W, PANEL_H))
            ]
        }
    }
}

pub struct SymbolPanel {
    panel: Retained<NSPanel>,
    view: Retained<KeyKeySymbolView>,
}

impl SymbolPanel {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(PANEL_W, PANEL_H));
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
        panel.setLevel(103);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );

        let view = KeyKeySymbolView::new(mtm);
        panel.setContentView(Some(&view));
        Self { panel, view }
    }

    pub fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }

    pub fn hide(&self) {
        self.panel.orderOut(None);
    }

    pub fn set_callbacks(
        &self,
        on_insert: SymbolInsertCallback,
        on_close: Box<dyn Fn() + 'static>,
    ) {
        *self.view.ivars().on_insert.borrow_mut() = Some(on_insert);
        *self.view.ivars().on_close.borrow_mut() = Some(on_close);
    }

    pub fn show(
        &self,
        categories: Vec<SymbolCategory>,
        appearance: &AppearanceSettings,
        cursor_rect: NSRect,
        mtm: MainThreadMarker,
    ) {
        {
            let mut model = self.view.ivars().model.borrow_mut();
            model.categories = categories;
            if model.selected_cat >= model.categories.len() {
                model.selected_cat = 0;
            }
            model.theme_mode = appearance.theme_mode.clone();
            compute_layout(&mut model);
        }

        let visible = NSScreen::mainScreen(mtm)
            .map(|s| s.visibleFrame())
            .unwrap_or_else(|| NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0)));

        let mut x = if cursor_rect.origin.x == 0.0 && cursor_rect.origin.y == 0.0 {
            visible.origin.x + (visible.size.width - PANEL_W) * 0.5
        } else {
            cursor_rect.origin.x
        };
        let mut y = if cursor_rect.origin.x == 0.0 && cursor_rect.origin.y == 0.0 {
            visible.origin.y + (visible.size.height - PANEL_H) * 0.45
        } else {
            cursor_rect.origin.y - PANEL_H - 8.0
        };
        if y < visible.origin.y + 8.0 {
            y = cursor_rect.origin.y + cursor_rect.size.height.max(18.0) + 8.0;
        }
        x = x.clamp(
            visible.origin.x + 8.0,
            (visible.origin.x + visible.size.width - PANEL_W - 8.0).max(visible.origin.x + 8.0),
        );
        y = y.clamp(
            visible.origin.y + 8.0,
            (visible.origin.y + visible.size.height - PANEL_H - 8.0).max(visible.origin.y + 8.0),
        );

        self.panel.setFrame_display(
            NSRect::new(NSPoint::new(x, y), NSSize::new(PANEL_W, PANEL_H)),
            true,
        );
        self.view
            .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(PANEL_W, PANEL_H)));
        self.view.setNeedsDisplay(true);
        self.panel.orderFront(None);
    }
}

thread_local! {
    static SHARED_SYMBOL_PANEL: OnceCell<SymbolPanel> = const { OnceCell::new() };
}

pub fn with_shared_symbol_panel<R>(
    mtm: MainThreadMarker,
    f: impl FnOnce(&SymbolPanel) -> R,
) -> R {
    SHARED_SYMBOL_PANEL.with(|cell| {
        let panel = cell.get_or_init(|| SymbolPanel::new(mtm));
        f(panel)
    })
}
