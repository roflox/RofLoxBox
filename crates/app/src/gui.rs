//! egui, taking only [`Text`]s. The app uses this module under egui's name
//! (`use crate::gui as egui`): the same things, but for those that show a
//! text. Those here refuse a plain string, so a text that nobody can
//! translate doesn't compile; see [`Text`] for how to make one.
//!
//! What a closure draws with is this [`Ui`] too, so containers are shown
//! with `…_in` ([`Show`]); egui's own `show` would hand out its own `Ui`.
//! The build (`build/texts.rs`) stops when the app goes around this module.

use std::hash::Hash;
use std::ops::{Deref, DerefMut};

pub use eframe::egui::*;

use crate::lang::Text;
use eframe::egui as raw;

/// What a label or button can show: a [`Text`], or one with a size or color.
#[diagnostic::on_unimplemented(
    message = "a label can't be a `{Self}`",
    label = "a plain string would show in English in every language",
    note = "use tr(\"…\"), fill(tr(\"… {{}}\"), …), keep!(\"CUE\") or data(…): see docs/texts.md"
)]
pub trait Shown {
    fn widget_text(self) -> WidgetText;
    fn rich(self) -> raw::RichText;
}

impl Shown for Text {
    fn widget_text(self) -> WidgetText {
        String::from(self).into()
    }
    fn rich(self) -> raw::RichText {
        raw::RichText::new(String::from(self))
    }
}

impl Shown for &Text {
    fn widget_text(self) -> WidgetText {
        (**self).into()
    }
    fn rich(self) -> raw::RichText {
        raw::RichText::new(&**self)
    }
}

impl Shown for raw::RichText {
    fn widget_text(self) -> WidgetText {
        self.into()
    }
    fn rich(self) -> raw::RichText {
        self
    }
}

/// A text with a size, color…; it can only start from a [`Text`].
pub type Rich = raw::RichText;

/// Makes egui's widgets, from texts.
macro_rules! widgets {
    ($($name:ident $(<$l:lifetime>)? ;)*) => {$(
        pub struct $name;
        impl $name {
            #[allow(clippy::new_ret_no_self)]
            pub fn new$(<$l>)?(text: impl Shown) -> raw::$name$(<$l>)? {
                raw::$name::new(text.widget_text())
            }
        }
    )*};
}
widgets! { Label; Button<'a>; Window<'a>; CollapsingHeader; }

impl Button {
    pub fn selectable<'a>(selected: bool, text: impl Shown) -> raw::Button<'a> {
        raw::Button::selectable(selected, text.widget_text())
    }
}

pub struct RichText;

impl RichText {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(text: impl Shown) -> Rich {
        text.rich()
    }
}

pub struct Checkbox;

impl Checkbox {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(checked: &mut bool, text: impl Shown) -> raw::Checkbox<'_> {
        raw::Checkbox::new(checked, text.widget_text())
    }

    pub fn without_text(checked: &mut bool) -> raw::Checkbox<'_> {
        raw::Checkbox::without_text(checked)
    }
}

pub struct ComboBox;

impl ComboBox {
    pub fn from_id_salt(id: impl Hash) -> raw::ComboBox {
        raw::ComboBox::from_id_salt(id)
    }

    pub fn from_label(text: impl Shown) -> raw::ComboBox {
        raw::ComboBox::from_label(text.widget_text())
    }
}

/// The texts of widgets made in steps, for egui's `text`, `suffix`, ….
pub trait Worded: Sized {
    /// Its words: beside a slider, on a progress bar, in an empty field, or
    /// what is selected.
    fn worded(self, text: impl Shown) -> Self;
}

impl Worded for raw::Slider<'_> {
    fn worded(self, text: impl Shown) -> Self {
        self.text(text.widget_text())
    }
}

impl Worded for raw::ProgressBar {
    fn worded(self, text: impl Shown) -> Self {
        self.text(text.widget_text())
    }
}

impl Worded for raw::TextEdit<'_> {
    fn worded(self, text: impl Shown) -> Self {
        self.hint_text(text.widget_text())
    }
}

impl Worded for raw::ComboBox {
    fn worded(self, text: impl Shown) -> Self {
        self.selected_text(text.widget_text())
    }
}

/// The unit after a number (egui's `suffix`).
pub trait Unit: Sized {
    fn unit(self, unit: Text) -> Self;
}

impl Unit for raw::Slider<'_> {
    fn unit(self, unit: Text) -> Self {
        self.suffix(unit)
    }
}

impl Unit for raw::DragValue<'_> {
    fn unit(self, unit: Text) -> Self {
        self.suffix(unit)
    }
}

/// Texts drawn by hand.
pub trait Write {
    /// egui's `text`.
    fn write(&self, at: Pos2, anchor: Align2, text: impl Into<Text>, font: FontId, color: Color32) -> Rect;
    /// egui's `layout_no_wrap`.
    fn one_line(&self, text: impl Into<Text>, font: FontId, color: Color32) -> std::sync::Arc<Galley>;
}

impl Write for Painter {
    fn write(&self, at: Pos2, anchor: Align2, text: impl Into<Text>, font: FontId, color: Color32) -> Rect {
        self.text(at, anchor, text.into(), font, color)
    }

    fn one_line(&self, text: impl Into<Text>, font: FontId, color: Color32) -> std::sync::Arc<Galley> {
        self.layout_no_wrap(text.into().into(), font, color)
    }
}

/// egui's `Ui`, whose widgets take [`Text`]s.
pub struct Ui<'a>(&'a mut raw::Ui);

impl Deref for Ui<'_> {
    type Target = raw::Ui;
    fn deref(&self) -> &raw::Ui {
        self.0
    }
}

impl DerefMut for Ui<'_> {
    fn deref_mut(&mut self) -> &mut raw::Ui {
        self.0
    }
}

/// Settings that callers work out from the `Ui` itself, which they couldn't
/// through [`DerefMut`].
impl Ui<'_> {
    pub fn add_space(&mut self, amount: f32) {
        self.0.add_space(amount);
    }

    pub fn set_width(&mut self, width: f32) {
        self.0.set_width(width);
    }
}

impl<'a> From<&'a mut raw::Ui> for Ui<'a> {
    fn from(ui: &'a mut raw::Ui) -> Self {
        Self(ui)
    }
}

/// egui's `Response`, whose hover texts are [`Text`]s.
#[derive(Clone, Debug)]
pub struct Response(raw::Response);

impl Deref for Response {
    type Target = raw::Response;
    fn deref(&self) -> &raw::Response {
        &self.0
    }
}

impl DerefMut for Response {
    fn deref_mut(&mut self) -> &mut raw::Response {
        &mut self.0
    }
}

impl From<raw::Response> for Response {
    fn from(response: raw::Response) -> Self {
        Self(response)
    }
}

impl std::ops::BitOr for Response {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for Response {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// egui's `InnerResponse`.
pub struct InnerResponse<R> {
    pub inner: R,
    pub response: Response,
}

impl<R> From<raw::InnerResponse<R>> for InnerResponse<R> {
    fn from(from: raw::InnerResponse<R>) -> Self {
        Self { inner: from.inner, response: from.response.into() }
    }
}

impl Response {
    pub fn on_hover_text(self, text: impl Shown) -> Self {
        Self(self.0.on_hover_text(text.widget_text()))
    }

    pub fn on_hover_text_at_pointer(self, text: impl Shown) -> Self {
        Self(self.0.on_hover_text_at_pointer(text.widget_text()))
    }

    pub fn on_disabled_hover_text(self, text: impl Shown) -> Self {
        Self(self.0.on_disabled_hover_text(text.widget_text()))
    }

    pub fn on_hover_ui(self, contents: impl FnOnce(&mut Ui)) -> Self {
        Self(self.0.on_hover_ui(|ui| contents(&mut Ui(ui))))
    }

    pub fn on_hover_cursor(self, cursor: CursorIcon) -> Self {
        Self(self.0.on_hover_cursor(cursor))
    }

    #[allow(dead_code)]
    pub fn on_hover_and_drag_cursor(self, cursor: CursorIcon) -> Self {
        Self(self.0.on_hover_and_drag_cursor(cursor))
    }

    pub fn context_menu(&self, contents: impl FnOnce(&mut Ui)) -> Option<InnerResponse<()>> {
        self.0.context_menu(|ui| contents(&mut Ui(ui))).map(Into::into)
    }

    pub fn interact(&self, sense: Sense) -> Self {
        Self(self.0.interact(sense))
    }

    pub fn union(&self, other: Self) -> Self {
        Self(self.0.union(other.0))
    }
}

/// Widgets that show a text.
macro_rules! texts {
    ($($name:ident: $as:ident;)*) => {$(
        pub fn $name(&mut self, text: impl Shown) -> Response {
            self.0.$name(text.$as()).into()
        }
    )*};
}

/// Containers: their contents are drawn with this [`Ui`].
macro_rules! containers {
    ($($name:ident($($arg:ident: $t:ty),*);)*) => {$(
        pub fn $name<R>(&mut self, $($arg: $t,)* contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
            self.0.$name($($arg,)* |ui| contents(&mut Ui(ui))).into()
        }
    )*};
}

/// Also ones not used yet: missing here, egui's own would be found instead,
/// which take any string.
#[allow(dead_code)]
impl Ui<'_> {
    texts! {
        label: widget_text;
        button: widget_text;
        small_button: widget_text;
        heading: rich;
        monospace: rich;
        small: rich;
        strong: rich;
        weak: rich;
    }

    containers! {
        horizontal();
        horizontal_top();
        horizontal_wrapped();
        vertical();
        vertical_centered();
        centered_and_justified();
        scope();
        group();
        scope_builder(builder: UiBuilder);
        with_layout(layout: Layout);
        allocate_ui_with_layout(size: Vec2, layout: Layout);
        add_enabled_ui(enabled: bool);
        indent(id: impl Hash);
        push_id(id: impl Hash);
    }

    pub fn colored_label(&mut self, color: impl Into<Color32>, text: impl Shown) -> Response {
        self.0.colored_label(color, text.rich()).into()
    }

    pub fn checkbox(&mut self, checked: &mut bool, text: impl Shown) -> Response {
        self.0.checkbox(checked, text.widget_text()).into()
    }

    pub fn toggle_value(&mut self, on: &mut bool, text: impl Shown) -> Response {
        self.0.toggle_value(on, text.widget_text()).into()
    }

    pub fn radio(&mut self, on: bool, text: impl Shown) -> Response {
        self.0.radio(on, text.widget_text()).into()
    }

    pub fn radio_value<V: PartialEq>(&mut self, now: &mut V, value: V, text: impl Shown) -> Response {
        self.0.radio_value(now, value, text.widget_text()).into()
    }

    pub fn selectable_label(&mut self, on: bool, text: impl Shown) -> Response {
        self.0.selectable_label(on, text.widget_text()).into()
    }

    pub fn selectable_value<V: PartialEq>(&mut self, now: &mut V, value: V, text: impl Shown) -> Response {
        self.0.selectable_value(now, value, text.widget_text()).into()
    }

    pub fn menu_button<R>(
        &mut self,
        text: impl Shown,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>> {
        self.0.menu_button(text.widget_text(), |ui| contents(&mut Ui(ui))).into()
    }

    pub fn collapsing<R>(&mut self, text: impl Shown, contents: impl FnOnce(&mut Ui) -> R) -> CollapsingResponse<R> {
        self.0.collapsing(text.widget_text(), |ui| contents(&mut Ui(ui)))
    }

    pub fn columns<R>(&mut self, count: usize, contents: impl FnOnce(&mut [Ui]) -> R) -> R {
        self.0.columns(count, |uis| contents(&mut uis.iter_mut().map(Ui).collect::<Vec<_>>()))
    }

    pub fn dnd_drag_source<P: std::any::Any + Send + Sync, R>(
        &mut self,
        id: Id,
        payload: P,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<R> {
        self.0.dnd_drag_source(id, payload, |ui| contents(&mut Ui(ui))).into()
    }

    pub fn add(&mut self, widget: impl Widget) -> Response {
        self.0.add(widget).into()
    }

    pub fn add_enabled(&mut self, enabled: bool, widget: impl Widget) -> Response {
        self.0.add_enabled(enabled, widget).into()
    }

    pub fn add_sized(&mut self, size: impl Into<Vec2>, widget: impl Widget) -> Response {
        self.0.add_sized(size, widget).into()
    }

    pub fn put(&mut self, rect: Rect, widget: impl Widget) -> Response {
        self.0.put(rect, widget).into()
    }

    pub fn separator(&mut self) -> Response {
        self.0.separator().into()
    }

    pub fn spinner(&mut self) -> Response {
        self.0.spinner().into()
    }

    pub fn color_edit_button_srgb(&mut self, rgb: &mut [u8; 3]) -> Response {
        self.0.color_edit_button_srgb(rgb).into()
    }

    pub fn response(&self) -> Response {
        self.0.response().into()
    }

    pub fn interact(&self, rect: Rect, id: Id, sense: Sense) -> Response {
        self.0.interact(rect, id, sense).into()
    }

    pub fn allocate_response(&mut self, size: Vec2, sense: Sense) -> Response {
        self.0.allocate_response(size, sense).into()
    }

    pub fn allocate_rect(&mut self, rect: Rect, sense: Sense) -> Response {
        self.0.allocate_rect(rect, sense).into()
    }

    pub fn allocate_exact_size(&mut self, size: Vec2, sense: Sense) -> (Rect, Response) {
        let (rect, response) = self.0.allocate_exact_size(size, sense);
        (rect, response.into())
    }

    pub fn allocate_at_least(&mut self, size: Vec2, sense: Sense) -> (Rect, Response) {
        let (rect, response) = self.0.allocate_at_least(size, sense);
        (rect, response.into())
    }
}

/// Shows windows, panels and areas, with contents drawn with this [`Ui`].
pub trait ShowOn: Sized {
    type Shown<R>;
    fn show_in<R>(self, ctx: &Context, contents: impl FnOnce(&mut Ui) -> R) -> Self::Shown<R>;
}

impl ShowOn for raw::Window<'_> {
    type Shown<R> = Option<InnerResponse<Option<R>>>;
    fn show_in<R>(self, ctx: &Context, contents: impl FnOnce(&mut Ui) -> R) -> Self::Shown<R> {
        self.show(ctx, |ui| contents(&mut Ui(ui))).map(Into::into)
    }
}

macro_rules! show_on {
    ($($t:ty)*) => {$(
        impl ShowOn for $t {
            type Shown<R> = InnerResponse<R>;
            fn show_in<R>(self, ctx: &Context, contents: impl FnOnce(&mut Ui) -> R) -> Self::Shown<R> {
                self.show(ctx, |ui| contents(&mut Ui(ui))).into()
            }
        }
    )*};
}
show_on! { raw::Area raw::CentralPanel raw::SidePanel raw::TopBottomPanel }

impl ShowOn for raw::Modal {
    type Shown<R> = raw::ModalResponse<R>;
    fn show_in<R>(self, ctx: &Context, contents: impl FnOnce(&mut Ui) -> R) -> Self::Shown<R> {
        self.show(ctx, |ui| contents(&mut Ui(ui)))
    }
}

/// Shows what goes inside something else, likewise.
pub trait Show: Sized {
    type Shown<R>;
    fn show_in<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> Self::Shown<R>;
}

macro_rules! show {
    ($($t:ty: $shown:ident;)*) => {$(
        impl Show for $t {
            type Shown<R> = $shown<R>;
            fn show_in<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> Self::Shown<R> {
                self.show(ui, |ui| contents(&mut Ui(ui))).into()
            }
        }
    )*};
}
use raw::scroll_area::ScrollAreaOutput;
show! {
    raw::Frame: InnerResponse;
    raw::Grid: InnerResponse;
    raw::ScrollArea: ScrollAreaOutput;
    raw::CollapsingHeader: CollapsingResponse;
}

/// The other ways things open.
pub trait Rows {
    /// `show_rows`: only the lines in sight.
    fn rows_in<R>(
        self,
        ui: &mut Ui,
        height: f32,
        count: usize,
        contents: impl FnOnce(&mut Ui, std::ops::Range<usize>) -> R,
    ) -> ScrollAreaOutput<R>;
}

impl Rows for raw::ScrollArea {
    fn rows_in<R>(
        self,
        ui: &mut Ui,
        height: f32,
        count: usize,
        contents: impl FnOnce(&mut Ui, std::ops::Range<usize>) -> R,
    ) -> ScrollAreaOutput<R> {
        self.show_rows(ui, height, count, |ui, rows| contents(&mut Ui(ui), rows))
    }
}

pub trait Choices {
    /// A combo box's `show_ui`.
    fn choices<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<Option<R>>;
}

impl Choices for raw::ComboBox {
    fn choices<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<Option<R>> {
        self.show_ui(ui, |ui| contents(&mut Ui(ui))).into()
    }
}

pub trait Pop {
    /// A popup's `show`.
    fn pop<R>(self, contents: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<R>>;
}

impl Pop for raw::Popup<'_> {
    fn pop<R>(self, contents: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<R>> {
        self.show(|ui| contents(&mut Ui(ui))).map(Into::into)
    }
}

pub trait Menu {
    /// A menu button's `ui`.
    fn menu<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> (Response, Option<InnerResponse<R>>);
}

impl Menu for raw::containers::menu::MenuButton<'_> {
    fn menu<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> (Response, Option<InnerResponse<R>>) {
        let (button, menu) = self.ui(ui, |ui| contents(&mut Ui(ui)));
        (button.into(), menu.map(Into::into))
    }
}

pub trait Cell {
    /// A table row's `col`.
    fn cell(&mut self, contents: impl FnOnce(&mut Ui)) -> (Rect, Response);
}

impl Cell for egui_extras::TableRow<'_, '_> {
    fn cell(&mut self, contents: impl FnOnce(&mut Ui)) -> (Rect, Response) {
        let (rect, response) = self.col(|ui| contents(&mut Ui(ui)));
        (rect, response.into())
    }
}

impl Menu for raw::containers::menu::SubMenuButton<'_> {
    fn menu<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> (Response, Option<InnerResponse<R>>) {
        let (button, menu) = self.ui(ui, |ui| contents(&mut Ui(ui)));
        (button.into(), menu.map(Into::into))
    }
}
