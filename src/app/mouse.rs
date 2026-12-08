// 마우스 드래그 선택과 에디터·결과 그리드 클립보드 복사를 담당하는 모듈

use super::*;

impl App {
    pub fn copy_editor_selection(&mut self) {
        if let Some(text) = self.editor().selected_text() {
            if !text.is_empty() {
                copy_to_clipboard(&text);
                self.last_copied = Some(text);
                self.status_message = tr(
                    self.settings.language,
                    "선택한 SQL을 클립보드에 복사했습니다.",
                    "Copied selected SQL to clipboard.",
                )
                .to_string();
            }
        }
    }

    pub fn copy_selected_result_rows(&mut self) {
        let Some(res) = &self.query_result else {
            return;
        };
        if res.rows.is_empty() {
            return;
        }
        let max_idx = res.rows.len() - 1;
        let cur = self.result_row.min(max_idx);
        let anchor = self.result_sel_anchor.unwrap_or(cur).min(max_idx);
        let (start, end) = if anchor <= cur {
            (anchor, cur)
        } else {
            (cur, anchor)
        };

        let mut lines = Vec::with_capacity(end - start + 1);
        for row in &res.rows[start..=end] {
            lines.push(row.join("\t"));
        }
        let text = lines.join("\n");
        let count = end - start + 1;
        copy_to_clipboard(&text);
        self.last_copied = Some(text);
        self.status_message = if matches!(self.settings.language, crate::config::Language::En) {
            format!("Copied {} result row(s) to clipboard.", count)
        } else {
            format!("선택한 결과 {}행을 클립보드에 복사했습니다.", count)
        };
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        if self.screen != Screen::Workspace || !matches!(self.modal, ModalState::None) {
            return;
        }
        let col = mouse.column;
        let row = mouse.row;

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.mouse_dragging = false;
                if rect_contains(self.layout_rects.explorer, col, row) {
                    self.focus = FocusPane::Explorer;
                    let inner_y = self.layout_rects.explorer.y + 1;
                    if row >= inner_y {
                        let idx = (row - inner_y) as usize;
                        if idx < self.explorer_items.len() {
                            self.explorer_selected = idx;
                        }
                    }
                } else if rect_contains(self.layout_rects.main_panel, col, row) {
                    self.focus = FocusPane::MainPanel;
                    if self.main_tab == MainTab::Editor
                        && rect_contains(self.layout_rects.editor_text, col, row)
                    {
                        let (ed_row, ed_col) = self.map_mouse_to_editor(col, row);
                        self.editor_mut().start_mouse_selection(ed_row, ed_col);
                        self.mouse_dragging = true;
                    }
                } else if rect_contains(self.layout_rects.results, col, row) {
                    self.focus = FocusPane::Results;
                    if let Some(res) = &self.query_result {
                        if !res.rows.is_empty()
                            && rect_contains(self.layout_rects.results_rows, col, row)
                        {
                            let idx = (self.result_scroll_offset
                                + (row - self.layout_rects.results_rows.y) as usize)
                                .min(res.rows.len() - 1);
                            self.result_row = idx;
                            self.result_sel_anchor = Some(idx);
                            self.mouse_dragging = true;
                        }
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if !self.mouse_dragging {
                    return;
                }
                if self.focus == FocusPane::MainPanel && self.main_tab == MainTab::Editor {
                    let (ed_row, ed_col) = self.map_mouse_to_editor(col, row);
                    self.editor_mut().update_mouse_selection(ed_row, ed_col);
                } else if self.focus == FocusPane::Results {
                    if let Some(res) = &self.query_result {
                        if !res.rows.is_empty() {
                            let rows_rect = self.layout_rects.results_rows;
                            let rel = row.saturating_sub(rows_rect.y) as usize;
                            let idx = (self.result_scroll_offset + rel).min(res.rows.len() - 1);
                            self.result_row = idx;
                        }
                    }
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if !self.mouse_dragging {
                    return;
                }
                self.mouse_dragging = false;
                if self.focus == FocusPane::MainPanel && self.main_tab == MainTab::Editor {
                    let dragged = self
                        .editor()
                        .selection_bounds()
                        .map(|(s, e, _)| s != e)
                        .unwrap_or(false);
                    if dragged {
                        self.copy_editor_selection();
                    } else {
                        self.editor_mut().clear_mouse_selection();
                    }
                } else if self.focus == FocusPane::Results {
                    if let Some(anchor) = self.result_sel_anchor {
                        if anchor != self.result_row {
                            self.copy_selected_result_rows();
                        }
                    }
                }
            }
            MouseEventKind::ScrollUp => {
                if rect_contains(self.layout_rects.results, col, row) {
                    self.result_sel_anchor = None;
                    self.result_row = self.result_row.saturating_sub(3);
                } else if rect_contains(self.layout_rects.main_panel, col, row)
                    && self.main_tab == MainTab::Editor
                {
                    let ed = self.editor_mut();
                    ed.follow_cursor = false;
                    ed.scroll_row = ed.scroll_row.saturating_sub(3);
                } else if rect_contains(self.layout_rects.explorer, col, row) {
                    self.explorer_selected = self.explorer_selected.saturating_sub(3);
                }
            }
            MouseEventKind::ScrollDown => {
                if rect_contains(self.layout_rects.results, col, row) {
                    if let Some(res) = &self.query_result {
                        if !res.rows.is_empty() {
                            self.result_sel_anchor = None;
                            self.result_row = (self.result_row + 3).min(res.rows.len() - 1);
                        }
                    }
                } else if rect_contains(self.layout_rects.main_panel, col, row)
                    && self.main_tab == MainTab::Editor
                {
                    let vis_h = self.layout_rects.editor_text.height as usize;
                    let ed = self.editor_mut();
                    ed.follow_cursor = false;
                    let max_scroll = if vis_h > 0 {
                        ed.lines.len().saturating_sub(vis_h)
                    } else {
                        ed.lines.len().saturating_sub(1)
                    };
                    ed.scroll_row = (ed.scroll_row + 3).min(max_scroll);
                } else if rect_contains(self.layout_rects.explorer, col, row)
                    && !self.explorer_items.is_empty()
                {
                    self.explorer_selected =
                        (self.explorer_selected + 3).min(self.explorer_items.len() - 1);
                }
            }
            _ => {}
        }
    }

    pub(super) fn map_mouse_to_editor(&self, col: u16, row: u16) -> (usize, usize) {
        let ed_area = self.layout_rects.editor_text;
        let ed = self.editor();
        let rel_row = row.saturating_sub(ed_area.y) as usize;
        let target_row = (ed.scroll_row + rel_row).min(ed.lines.len().saturating_sub(1));
        let rel_x = col.saturating_sub(ed_area.x + 6) as usize;

        // 화면 열(rel_x)을 문자 인덱스(char index)로 변환 (한글 등 전각 문자 폭 2 고려)
        let line = ed.lines.get(target_row).map(|s| s.as_str()).unwrap_or("");
        let mut width_acc = 0usize;
        let mut char_idx = 0usize;
        for ch in line.chars() {
            let w = if ch.is_ascii() { 1 } else { 2 };
            if width_acc + w > rel_x {
                break;
            }
            width_acc += w;
            char_idx += 1;
        }
        (target_row, char_idx)
    }

}
