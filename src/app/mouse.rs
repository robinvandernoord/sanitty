//! The mouse: in the editor a click places the caret, a drag selects (and is
//! copied when the button is let go) and the wheel scrolls. Elsewhere the
//! wheel moves through lists as the arrow keys do. The terminal's own
//! selection is still there with Shift held.

use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use crossterm::event::MouseButton;
use crossterm::event::MouseEvent;
use crossterm::event::MouseEventKind;

use super::App;
use super::Overlay;

/// Rows the editor scrolls per wheel step.
const WHEEL_ROWS: i32 = 3;

impl App {
    pub(super) fn on_mouse(&mut self, mouse: MouseEvent) {
        let in_editor = self.screen == super::Screen::Code
            && self.cur().is_some()
            && matches!(self.overlay, Overlay::None | Overlay::Find(_));
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let down = matches!(mouse.kind, MouseEventKind::ScrollDown);
                if in_editor {
                    let rows = if down { WHEEL_ROWS } else { -WHEEL_ROWS };
                    if let Some(doc) = self.doc() {
                        doc.scroll_rows(rows);
                    }
                } else {
                    let code = if down { KeyCode::Down } else { KeyCode::Up };
                    self.on_key(KeyEvent::new(code, KeyModifiers::NONE));
                }
            }
            MouseEventKind::Down(MouseButton::Left) if in_editor && self.inside(mouse) => {
                let area = self.editor_area;
                let Some(doc) = self.doc() else {
                    return;
                };
                let pos = doc.pos_at(area, mouse.column, mouse.row);
                doc.select_from_pointer(pos, pos);
                self.drag = Some(pos);
                self.completion = None;
            }
            MouseEventKind::Drag(MouseButton::Left) if in_editor => {
                let Some(anchor) = self.drag else {
                    return;
                };
                let area = self.editor_area;
                let Some(doc) = self.doc() else {
                    return;
                };
                // Past the top or bottom edge, the view follows.
                if mouse.row < area.y {
                    doc.scroll_rows(-1);
                } else if mouse.row >= area.bottom() {
                    doc.scroll_rows(1);
                }
                let row = mouse.row.clamp(area.y, area.bottom().saturating_sub(1));
                let head = doc.pos_at(area, mouse.column, row);
                doc.select_from_pointer(anchor, head);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.drag.take().is_none() {
                    return;
                }
                let Some(text) = self.cur().and_then(crate::doc::Doc::selected_text) else {
                    return;
                };
                let lines = text.lines().count().max(1);
                let via = self.set_clipboard(text);
                let lines = format!("{lines} {}", super::plural(lines, "line"));
                self.status = match via {
                    crate::clipboard::Via::Program(_) => format!("Copied {lines}"),
                    crate::clipboard::Via::Terminal => {
                        format!("Copied {lines} (through the terminal)")
                    }
                };
            }
            _ => {}
        }
    }

    fn inside(&self, mouse: MouseEvent) -> bool {
        let area = self.editor_area;
        mouse.column >= area.x
            && mouse.column < area.right()
            && mouse.row >= area.y
            && mouse.row < area.bottom()
    }
}
