//! A single GPUI input context for the keyboard owner in this window.
//! Key bindings handle commands and navigation. The platform supplies text,
//! including composing text, exactly once through EntityInputHandler.

use crate::components::editor_find::FindField;
use crate::components::palette::PaletteKind;
use crate::components::text_field::{DetailInput, InputTarget};
use crate::root::{DbUi, FilterFocus, Focus};
use crate::tabs::WorkspaceTab;
use crate::text_input::{self, TextInput};
use crate::theme::metrics;
use gpui::{
    canvas, point, prelude::*, px, size, AnyElement, Bounds, Context, ElementInputHandler,
    EntityInputHandler, Keystroke, Pixels, Point, UTF16Selection, Window,
};
use std::{cell::Cell, ops::Range, rc::Rc};
use unicode_width::UnicodeWidthStr;

pub(crate) struct Composition {
    // Each input owns one unique bounds slot for its whole lifetime. Keep
    // the slot, not the text, so a tab change can never move its marked range.
    owner: Rc<Cell<Option<Bounds<Pixels>>>>,
    range: Range<usize>,
}

impl DbUi {
    fn ime_input(&mut self) -> Option<&mut TextInput> {
        if let Some(sheet) = &self.settings {
            let field = sheet.focused_input()?;
            return self.input_mut(InputTarget::SettingsField(field));
        }
        if self.palette.is_some() {
            return self.input_mut(InputTarget::PaletteQuery);
        }
        if let Some(prompt) = &self.confirm {
            if prompt.running {
                return None;
            }
            return self.input_mut(InputTarget::ConfirmName);
        }
        if let Some(sheet) = &self.schema_sheet {
            if sheet.running {
                return None;
            }
            return self.input_mut(InputTarget::SheetField(sheet.focused));
        }
        if self.production_guard.is_some()
            || self.close_guard.is_some()
            || self.activity.is_some()
            || self.er_diagram.is_some()
            || self.context_menu.is_some()
            || self.connection_picker_open
            || self.settings_menu_open
            || self.detail_menu_open
            || self.page_size_menu_open
        {
            return None;
        }
        if let Some(sheet) = &self.migration {
            sheet.scan.as_ref()?;
            return self.input_mut(InputTarget::ImportField(sheet.focused));
        }
        if let Some(sheet) = &self.param_sheet {
            return self.input_mut(InputTarget::ParamField(sheet.focused));
        }
        if self.modal.is_some() {
            return self.modal.as_mut()?.focused_input();
        }
        if self.redis_active() {
            let field = self.redis_focused()?;
            return self.input_mut(InputTarget::Redis(field));
        }
        if self.editing_cell.is_some() {
            return Some(&mut self.cell_editor);
        }
        let target = match self.focus {
            Focus::SidebarSearch => InputTarget::SidebarFilter,
            Focus::Assistant => InputTarget::AssistantPrompt,
            Focus::Editor => {
                return match self.tabs.active_mut()? {
                    WorkspaceTab::Sql { editor, .. } => Some(editor),
                    _ => None,
                }
            }
            Focus::Filter if matches!(self.filter_focus, None | Some(FilterFocus::Where)) => {
                InputTarget::WhereDraft
            }
            Focus::PageSize if self.page_size_focus => InputTarget::PageSize,
            Focus::Find => match self.editor_find.as_ref()?.field {
                FindField::Query => InputTarget::FindQuery,
                FindField::Replacement => InputTarget::FindReplacement,
            },
            Focus::Detail => match self.detail_input? {
                DetailInput::Search => InputTarget::DetailSearch,
                DetailInput::Field(index) => {
                    if matches!(
                        self.tabs.active(),
                        Some(WorkspaceTab::Table {
                            editing_insert: Some(_),
                            ..
                        })
                    ) {
                        InputTarget::InsertField(index)
                    } else {
                        InputTarget::DetailField(index)
                    }
                }
            },
            _ => return None,
        };
        self.input_mut(target)
    }

    fn ime_editor(&self) -> bool {
        !self.redis_active()
            && self.settings.is_none()
            && self.focus == Focus::Editor
            && self.palette.is_none()
            && self.modal.is_none()
            && self.confirm.is_none()
            && self.schema_sheet.is_none()
            && self.param_sheet.is_none()
            && self.migration.is_none()
            && self.editing_cell.is_none()
    }

    fn sync_input(&mut self) -> bool {
        let owner = self.ime_input().map(|i| i.hit_bounds_slot());
        if let Some(mark) = &self.composition {
            if !owner.as_ref().is_some_and(|o| Rc::ptr_eq(o, &mark.owner)) {
                self.composition = None;
            }
        }
        owner.is_some()
    }

    pub(crate) fn native_input_layer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.sync_input() {
            return None;
        }
        let focus = self.focus_handle.clone();
        let entity = cx.entity();
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// Return true to bypass the raw key path. Printable input must propagate
    /// to the OS. Commands consumed by the application must never insert a
    /// second character via GPUI's default input handler.
    pub(crate) fn route_native_input(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.sync_input() {
            return false;
        }
        let printable = !key.modifiers.secondary()
            && !key.modifiers.control
            && key
                .key_char
                .as_ref()
                .is_some_and(|s| !s.is_empty() && !s.chars().any(char::is_control));
        if printable {
            return true;
        }
        cx.stop_propagation();
        if self.composition.is_some() {
            // Confirming a candidate must not execute SQL or submit a sheet.
            // The native input method already had the first chance at this key.
            if matches!(key.key.as_str(), "enter" | "escape" | "tab") {
                self.composition = None;
                cx.notify();
            }
            return true;
        }
        false
    }

    fn accept_input(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        marking: bool,
        selected: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        if !self.sync_input() {
            return;
        }
        let editor = self.ime_editor();
        let previous = self.composition.take().map(|m| m.range);
        let Some(input) = self.ime_input() else {
            return;
        };
        let single;
        let text = if !input.is_multiline() && text.contains(['\r', '\n']) {
            single = text.replace(['\r', '\n'], " ");
            &single
        } else {
            text
        };
        let plain = !marking && range.is_none() && previous.is_none();
        let inserted = if plain {
            if text.is_empty() {
                return;
            }
            if !(editor && text.len() == 1 && input.type_paired(text)) {
                input.insert(text);
            }
            None
        } else {
            let r = input.ime_replace(range, previous, text, selected);
            (marking && !r.is_empty()).then(|| Composition {
                owner: input.hit_bounds_slot(),
                range: r,
            })
        };
        if editor {
            input.ensure_editor_caret_visible();
        } else {
            input.ensure_caret_visible();
        }
        self.composition = inserted;
        if editor {
            if marking || text.chars().any(char::is_whitespace) {
                self.completion = None;
                if plain && text == " " {
                    self.complete_after_on(cx);
                }
            } else if self.completion.is_some() {
                self.refresh_completion(cx);
            } else if plain
                && text
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
            {
                self.auto_complete(cx);
            }
        } else if let Some(sheet) = self.settings.as_mut() {
            sheet.clear_error();
        } else if let Some(palette) = self.palette.as_mut() {
            palette.query_changed();
            if palette.kind == PaletteKind::Themes {
                self.preview_selected_theme();
            }
        } else if let Some(sheet) = self.schema_sheet.as_mut() {
            sheet.error = None;
        } else if let Some(prompt) = self.confirm.as_mut() {
            prompt.error = None;
        } else if self.focus == Focus::Find
            && self
                .editor_find
                .as_ref()
                .is_some_and(|f| f.field == FindField::Query)
        {
            self.find_refresh();
        } else if self.focus == Focus::SidebarSearch
            && self
                .sidebar_cursor
                .as_ref()
                .is_some_and(|item| !self.sidebar_visible_items().contains(item))
        {
            self.sidebar_cursor = None;
        }
        cx.notify();
    }

    fn ime_metrics(&mut self) -> Option<(Pixels, Pixels, f32)> {
        if self.ime_editor() {
            Some((
                text_input::editor_gutter(),
                metrics::editor_line_height(),
                text_input::char_width(),
            ))
        } else {
            let width = if self.ime_input()?.is_multiline() {
                text_input::field_char_width()
            } else {
                text_input::char_width()
            };
            Some((px(0.), text_input::field_line_height(), width))
        }
    }
}

impl EntityInputHandler for DbUi {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        // Do not expose password text to surrounding-text queries.
        if self
            .modal
            .as_ref()
            .is_some_and(|form| form.secret_focused())
        {
            return None;
        }
        let input = self.ime_input()?;
        let bytes = input.byte_range(range);
        *actual = Some(input.utf16_range(bytes.clone()));
        Some(input.text()[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(self.ime_input()?.utf16_selection())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composition.as_ref().map(|mark| mark.range.clone())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composition = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raised;
        let mut text = text;
        if window.capslock().on && text.len() == 1 && text.as_bytes()[0].is_ascii_lowercase() {
            raised = text.to_ascii_uppercase();
            text = &raised;
        }
        self.accept_input(range, text, false, None, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_input(range, text, true, selected, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (gutter, line_height, width) = self.ime_metrics()?;
        let input = self.ime_input()?;
        let bounds = input.hit_bounds_slot().get().unwrap_or(bounds);
        let scroll = input.scroll_handle().offset();
        let bytes = input.byte_range(range);
        let before = &input.text()[..bytes.start];
        let line = before.bytes().filter(|b| *b == b'\n').count();
        let column = before.rsplit('\n').next().unwrap_or("").width();
        let span = input.text()[bytes].split('\n').next().unwrap_or("").width();
        let x = bounds.left() + scroll.x + gutter + px(width * column as f32);
        let y = bounds.top() + scroll.y + line_height * line as f32;
        Some(Bounds::new(
            point(x, y),
            size(px((width * span as f32).max(1.)), line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (gutter, height, width) = self.ime_metrics()?;
        let input = self.ime_input()?;
        let byte = input.offset_for_mouse(point, gutter, height, width);
        Some(input.utf16_range(0..byte).end)
    }
}
