// SQL 에디터의 버퍼, 커서, VIM(Normal/Insert 및 연산자-모션 조합)과 일반 TEXT 편집 모드를 처리하는 모듈

use crate::config::EditorMode;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimSubMode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}

impl VimSubMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual => "VISUAL",
            Self::VisualLine => "V-LINE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindKind {
    FindFwd, // f
    TillFwd, // t
    FindBwd, // F
    TillBwd, // T
}

impl FindKind {
    fn reversed(self) -> Self {
        match self {
            Self::FindFwd => Self::FindBwd,
            Self::TillFwd => Self::TillBwd,
            Self::FindBwd => Self::FindFwd,
            Self::TillBwd => Self::TillFwd,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VimPending {
    None,
    Operator(char), // 'd', 'c', 'y'
    FindChar {
        op: Option<char>,
        kind: FindKind,
    },
    TextObj { op: char, inner: bool }, // 'd', 'c', 'y' + 'i'/'a'
    Indent(char),                      // '>' or '<'
    ReplaceChar,                       // 'r'
    GPrefix,                           // 'g'
}

#[derive(Debug, Clone)]
pub struct SqlEditorState {
    pub lines: Vec<String>,
    pub cursor_row: usize,
    pub cursor_col: usize, // 문자(char) 기준 인덱스
    pub scroll_row: usize,
    pub follow_cursor: bool,
    pub mode: EditorMode,
    pub vim_submode: VimSubMode,
    pub visual_anchor: Option<(usize, usize)>,
    pub mouse_anchor: Option<(usize, usize)>,
    pending: VimPending,
    count_buf: usize,
    last_find: Option<(FindKind, char)>,
    yank_buf: Option<String>,
    yank_is_line: bool,
    undo_stack: Vec<(Vec<String>, usize, usize)>,
}

impl SqlEditorState {
    pub fn new(mode: EditorMode) -> Self {
        Self {
            lines: vec![String::new()],
            cursor_row: 0,
            cursor_col: 0,
            scroll_row: 0,
            follow_cursor: true,
            mode,
            vim_submode: VimSubMode::Normal,
            visual_anchor: None,
            mouse_anchor: None,
            pending: VimPending::None,
            count_buf: 0,
            last_find: None,
            yank_buf: None,
            yank_is_line: false,
            undo_stack: Vec::new(),
        }
    }

    pub fn mode_badge(&self) -> String {
        match self.mode {
            EditorMode::Text => "[TEXT]".to_string(),
            EditorMode::Vim => format!("[VIM: {}]", self.vim_submode.label()),
        }
    }

    pub fn set_mode(&mut self, mode: EditorMode) {
        self.mode = mode;
        self.pending = VimPending::None;
        self.visual_anchor = None;
        if mode == EditorMode::Vim {
            self.vim_submode = VimSubMode::Normal;
            self.clamp_cursor_normal();
        }
    }

    pub fn selection_bounds(&self) -> Option<((usize, usize), (usize, usize), bool)> {
        if let Some(anchor) = self.mouse_anchor {
            let cursor = (self.cursor_row, self.cursor_col);
            let (start, end) = if anchor <= cursor {
                (anchor, cursor)
            } else {
                (cursor, anchor)
            };
            return Some((start, end, false));
        }
        if self.mode != EditorMode::Vim {
            return None;
        }
        let anchor = self.visual_anchor?;
        let is_line = match self.vim_submode {
            VimSubMode::Visual => false,
            VimSubMode::VisualLine => true,
            _ => return None,
        };
        let cursor = (self.cursor_row, self.cursor_col);
        let (start, end) = if anchor <= cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        };
        Some((start, end, is_line))
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end, is_line) = self.selection_bounds()?;
        Some(self.extract_range_text(start, end, is_line))
    }

    pub fn start_mouse_selection(&mut self, row: usize, col: usize) {
        self.follow_cursor = true;
        self.cursor_row = row.min(self.lines.len().saturating_sub(1));
        let max_col = self.current_line_len().saturating_sub(1);
        self.cursor_col = col.min(max_col);
        self.mouse_anchor = Some((self.cursor_row, self.cursor_col));
    }

    pub fn update_mouse_selection(&mut self, row: usize, col: usize) {
        self.cursor_row = row.min(self.lines.len().saturating_sub(1));
        let max_col = self.current_line_len().saturating_sub(1);
        self.cursor_col = col.min(max_col);
    }

    pub fn clear_mouse_selection(&mut self) {
        self.mouse_anchor = None;
    }

    pub fn format_sql_or_selection(&mut self) {
        if let Some((start, end, is_line)) = self.selection_bounds() {
            let selected = self.extract_range_text(start, end, is_line);
            let formatted = crate::sql_formatter::format_sql(&selected);
            self.push_undo();
            self.replace_range_text(start, end, is_line, &formatted);
            self.visual_anchor = None;
            self.vim_submode = VimSubMode::Normal;
            self.clamp_cursor_normal();
        } else {
            let formatted = crate::sql_formatter::format_sql(&self.text());
            if !formatted.is_empty() {
                self.set_text(&formatted);
            }
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn current_line(&self) -> &str {
        self.lines
            .get(self.cursor_row)
            .map(|s| s.as_str())
            .unwrap_or("")
    }

    pub fn word_under_cursor(&self) -> Option<String> {
        let chars: Vec<char> = self.current_line().chars().collect();
        if chars.is_empty() {
            return None;
        }
        let idx = self.cursor_col.min(chars.len() - 1);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        if !is_word(chars[idx]) {
            return None;
        }
        let mut start = idx;
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        let mut end = idx;
        while end + 1 < chars.len() && is_word(chars[end + 1]) {
            end += 1;
        }
        Some(chars[start..=end].iter().collect())
    }

    pub fn text_before_cursor(&self) -> String {
        let mut out = String::new();
        for (r, line) in self.lines.iter().enumerate() {
            if r < self.cursor_row {
                out.push_str(line);
                out.push('\n');
            } else if r == self.cursor_row {
                let byte_idx = char_to_byte_idx(line, self.cursor_col);
                out.push_str(&line[..byte_idx]);
                break;
            }
        }
        out
    }

    pub fn replace_prefix_before_cursor(&mut self, prefix_char_len: usize, replacement: &str) {
        self.push_undo();
        let line = &mut self.lines[self.cursor_row];
        let start_col = self.cursor_col.saturating_sub(prefix_char_len);
        let start_b = char_to_byte_idx(line, start_col);
        let end_b = char_to_byte_idx(line, self.cursor_col);
        line.replace_range(start_b..end_b, replacement);
        self.cursor_col = start_col + replacement.chars().count();
        if self.mode == EditorMode::Vim && self.vim_submode == VimSubMode::Normal {
            self.vim_submode = VimSubMode::Insert;
        }
    }

    /// 커서가 위치한 SQL 문장(세미콜론 `;` 기준, 문자열·주석 내부 `;` 제외)을 반환
    pub fn current_statement(&self) -> String {
        let full = self.text();
        if full.trim().is_empty() {
            return String::new();
        }

        // 커서의 (row, col) -> full 문자열 내 바이트 오프셋 계산
        let mut cursor_byte = 0usize;
        for (r, line) in self.lines.iter().enumerate() {
            if r < self.cursor_row {
                cursor_byte += line.len() + 1; // '\n'
            } else {
                cursor_byte += char_to_byte_idx(line, self.cursor_col);
                break;
            }
        }
        cursor_byte = cursor_byte.min(full.len());

        // 세미콜론(;) 기준으로 문장 범위 (start, end) 수집 (문자열/주석 내부 ';' 무시)
        let bytes = full.as_bytes();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut stmt_start = 0usize;
        let mut i = 0usize;

        while i < bytes.len() {
            let b = bytes[i];
            // 줄 주석 --
            if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            // 블록 주석 /* ... */
            if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
            // 문자열 '...'
            if b == b'\'' {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        if bytes.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            // 따옴표 식별자 "..." 또는 `...`
            if b == b'"' || b == b'`' {
                let q = b;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == q {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            if b == b';' {
                let slice = &full[stmt_start..i];
                if !slice.trim().is_empty() {
                    spans.push((stmt_start, i + 1));
                }
                stmt_start = i + 1;
            }
            i += 1;
        }
        if stmt_start < full.len() && !full[stmt_start..].trim().is_empty() {
            spans.push((stmt_start, full.len()));
        }

        if spans.is_empty() {
            return String::new();
        }

        // 커서를 포함하는 문장 또는 직전/직후 가장 가까운 문장 선택
        for &(s, e) in &spans {
            if cursor_byte >= s && cursor_byte <= e {
                return full[s..e].trim().to_string();
            }
        }
        for &(s, e) in spans.iter().rev() {
            if cursor_byte >= s {
                return full[s..e].trim().to_string();
            }
        }
        let (s, e) = spans[0];
        full[s..e].trim().to_string()
    }

    pub fn set_text(&mut self, text: &str) {
        self.push_undo();
        let mut new_lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
        if text.ends_with('\n') {
            new_lines.push(String::new());
        }
        if new_lines.is_empty() {
            new_lines.push(String::new());
        }
        self.lines = new_lines;
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.scroll_row = 0;
        self.pending = VimPending::None;
    }

    pub fn clear(&mut self) {
        self.push_undo();
        self.lines = vec![String::new()];
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.scroll_row = 0;
        self.pending = VimPending::None;
    }

    fn push_undo(&mut self) {
        self.undo_stack
            .push((self.lines.clone(), self.cursor_row, self.cursor_col));
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
    }

    pub fn undo(&mut self) {
        if let Some((lines, row, col)) = self.undo_stack.pop() {
            self.lines = lines;
            self.cursor_row = row.min(self.lines.len().saturating_sub(1));
            self.cursor_col = col.min(self.current_line_len());
        }
    }

    fn current_line_len(&self) -> usize {
        self.lines
            .get(self.cursor_row)
            .map(|l| l.chars().count())
            .unwrap_or(0)
    }

    fn clamp_cursor_insert(&mut self) {
        if self.cursor_row >= self.lines.len() {
            self.cursor_row = self.lines.len().saturating_sub(1);
        }
        let len = self.current_line_len();
        if self.cursor_col > len {
            self.cursor_col = len;
        }
    }

    fn clamp_cursor_normal(&mut self) {
        if self.cursor_row >= self.lines.len() {
            self.cursor_row = self.lines.len().saturating_sub(1);
        }
        let len = self.current_line_len();
        if len == 0 {
            self.cursor_col = 0;
        } else if self.cursor_col >= len {
            self.cursor_col = len - 1;
        }
    }

    pub fn ensure_visible(&mut self, height: usize) {
        if !self.follow_cursor || height == 0 {
            return;
        }
        if self.cursor_row < self.scroll_row {
            self.scroll_row = self.cursor_row;
        } else if self.cursor_row >= self.scroll_row + height {
            self.scroll_row = self.cursor_row + 1 - height;
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        self.follow_cursor = true;
        match self.mode {
            EditorMode::Text => self.handle_text_key(key),
            EditorMode::Vim => match self.vim_submode {
                VimSubMode::Insert => {
                    if key.code == KeyCode::Esc {
                        self.mouse_anchor = None;
                        self.vim_submode = VimSubMode::Normal;
                        self.pending = VimPending::None;
                        if self.cursor_col > 0 {
                            self.cursor_col -= 1;
                        }
                        self.clamp_cursor_normal();
                    } else {
                        self.handle_text_key(key);
                    }
                }
                VimSubMode::Normal => {
                    self.mouse_anchor = None;
                    self.handle_vim_normal_key(key);
                }
                VimSubMode::Visual | VimSubMode::VisualLine => {
                    self.mouse_anchor = None;
                    self.handle_vim_visual_key(key);
                }
            },
        }
    }

    fn set_yank(&mut self, text: String, is_line: bool) {
        crate::clipboard::copy_to_clipboard(&text);
        self.yank_buf = Some(text);
        self.yank_is_line = is_line;
    }

    fn handle_text_key(&mut self, key: KeyEvent) {
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if !self.lines.is_empty() {
                    self.mouse_anchor = Some((0, 0));
                    let last_row = self.lines.len() - 1;
                    self.cursor_row = last_row;
                    self.cursor_col = self.current_line_len();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.clear_mouse_selection();
                self.push_undo();
                self.insert_char(c);
            }
            KeyCode::Tab => {
                self.clear_mouse_selection();
                self.push_undo();
                for _ in 0..4 {
                    self.insert_char(' ');
                }
            }
            KeyCode::Enter => {
                self.clear_mouse_selection();
                self.push_undo();
                self.insert_newline();
            }
            KeyCode::Backspace => {
                self.clear_mouse_selection();
                self.push_undo();
                self.backspace();
            }
            KeyCode::Delete => {
                self.clear_mouse_selection();
                self.push_undo();
                self.delete_forward();
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End => {
                if shift {
                    if self.mouse_anchor.is_none() {
                        self.mouse_anchor = Some((self.cursor_row, self.cursor_col));
                    }
                } else {
                    self.clear_mouse_selection();
                }
                match key.code {
                    KeyCode::Left => self.move_left(),
                    KeyCode::Right => self.move_right(true),
                    KeyCode::Up => self.move_up(true),
                    KeyCode::Down => self.move_down(true),
                    KeyCode::Home => self.cursor_col = 0,
                    KeyCode::End => self.cursor_col = self.current_line_len(),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn handle_vim_normal_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Esc {
            self.pending = VimPending::None;
            self.count_buf = 0;
            return;
        }

        let pending = std::mem::replace(&mut self.pending, VimPending::None);
        match pending {
            VimPending::None => {}
            VimPending::GPrefix => {
                self.count_buf = 0;
                if key.code == KeyCode::Char('g') {
                    self.cursor_row = 0;
                    self.cursor_col = 0;
                    self.clamp_cursor_normal();
                }
                return;
            }
            VimPending::Indent(dir) => {
                let count = self.take_count();
                if key.code == KeyCode::Char(dir) {
                    self.push_undo();
                    for r in self.cursor_row..(self.cursor_row + count).min(self.lines.len()) {
                        if dir == '>' {
                            self.indent_line(r);
                        } else {
                            self.outdent_line(r);
                        }
                    }
                    self.clamp_cursor_normal();
                }
                return;
            }
            VimPending::ReplaceChar => {
                self.count_buf = 0;
                if let KeyCode::Char(c) = key.code {
                    let len = self.current_line_len();
                    if self.cursor_col < len {
                        self.push_undo();
                        self.replace_char_at_cursor(c);
                    }
                }
                return;
            }
            VimPending::FindChar { op, kind } => {
                self.count_buf = 0;
                if let KeyCode::Char(target) = key.code {
                    self.last_find = Some((kind, target));
                    if let Some(op_ch) = op {
                        if let Some((start, end)) = self.find_char_op_range(kind, target) {
                            self.apply_operator_range(op_ch, start, end);
                        }
                    } else if let Some(col) = self.find_char_col(kind, target) {
                        self.cursor_col = col;
                    }
                }
                return;
            }
            VimPending::TextObj { op, inner } => {
                self.count_buf = 0;
                if let KeyCode::Char(obj) = key.code {
                    if let Some((start, end)) = self.text_object_range(obj, inner) {
                        self.apply_operator_range(op, start, end);
                    }
                }
                return;
            }
            VimPending::Operator(op_ch) => {
                self.handle_operator_motion(op_ch, key);
                return;
            }
        }

        // 숫자 카운트 누적 (1~9 또는 count_buf > 0일 때 0)
        if let KeyCode::Char(d @ '0'..='9') = key.code {
            if d != '0' || self.count_buf > 0 {
                self.count_buf = self
                    .count_buf
                    .saturating_mul(10)
                    .saturating_add((d as u8 - b'0') as usize)
                    .min(999);
                return;
            }
        }

        match key.code {
            KeyCode::Char('i') => {
                self.count_buf = 0;
                self.vim_submode = VimSubMode::Insert;
            }
            KeyCode::Char('a') => {
                self.count_buf = 0;
                self.vim_submode = VimSubMode::Insert;
                let len = self.current_line_len();
                if self.cursor_col < len {
                    self.cursor_col += 1;
                }
            }
            KeyCode::Char('I') => {
                self.count_buf = 0;
                self.vim_submode = VimSubMode::Insert;
                self.cursor_col = self.first_non_whitespace_col();
            }
            KeyCode::Char('A') => {
                self.count_buf = 0;
                self.vim_submode = VimSubMode::Insert;
                self.cursor_col = self.current_line_len();
            }
            KeyCode::Char('o') => {
                self.count_buf = 0;
                self.push_undo();
                self.cursor_row += 1;
                self.lines.insert(self.cursor_row, String::new());
                self.cursor_col = 0;
                self.vim_submode = VimSubMode::Insert;
            }
            KeyCode::Char('O') => {
                self.count_buf = 0;
                self.push_undo();
                self.lines.insert(self.cursor_row, String::new());
                self.cursor_col = 0;
                self.vim_submode = VimSubMode::Insert;
            }
            KeyCode::Char('s') => {
                self.count_buf = 0;
                self.push_undo();
                let len = self.current_line_len();
                if self.cursor_col < len {
                    self.delete_char_range(self.cursor_col, self.cursor_col + 1);
                }
                self.vim_submode = VimSubMode::Insert;
            }
            KeyCode::Char('S') => {
                self.count_buf = 0;
                self.push_undo();
                self.lines[self.cursor_row].clear();
                self.cursor_col = 0;
                self.vim_submode = VimSubMode::Insert;
            }
            KeyCode::Char('D') => {
                self.count_buf = 0;
                let len = self.current_line_len();
                if self.cursor_col < len {
                    self.apply_operator_range('d', self.cursor_col, len);
                }
            }
            KeyCode::Char('C') => {
                self.count_buf = 0;
                let len = self.current_line_len();
                self.apply_operator_range('c', self.cursor_col, len);
            }
            KeyCode::Char('Y') => {
                self.count_buf = 0;
                if let Some(line) = self.lines.get(self.cursor_row).cloned() {
                    self.set_yank(line, true);
                }
            }
            KeyCode::Char('J') => {
                let count = self.take_count();
                self.push_undo();
                for _ in 0..count {
                    self.join_next_line();
                }
            }
            KeyCode::Char('~') => {
                let count = self.take_count();
                self.push_undo();
                for _ in 0..count {
                    self.toggle_case_at_cursor();
                }
                self.clamp_cursor_normal();
            }
            KeyCode::Char('%') => {
                self.count_buf = 0;
                self.jump_matching_bracket();
            }
            KeyCode::Char('>') => self.pending = VimPending::Indent('>'),
            KeyCode::Char('<') => self.pending = VimPending::Indent('<'),
            KeyCode::Char('h') | KeyCode::Left => {
                let count = self.take_count();
                for _ in 0..count {
                    self.move_left();
                }
            }
            KeyCode::Char('l') | KeyCode::Right => {
                let count = self.take_count();
                for _ in 0..count {
                    self.move_right(false);
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let count = self.take_count();
                for _ in 0..count {
                    self.move_up(false);
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let count = self.take_count();
                for _ in 0..count {
                    self.move_down(false);
                }
            }
            KeyCode::Char('0') | KeyCode::Home => {
                self.count_buf = 0;
                self.cursor_col = 0;
            }
            KeyCode::Char('^') => {
                self.count_buf = 0;
                self.cursor_col = self.first_non_whitespace_col();
            }
            KeyCode::Char('$') | KeyCode::End => {
                self.count_buf = 0;
                let len = self.current_line_len();
                self.cursor_col = len.saturating_sub(1);
            }
            KeyCode::Char('G') => {
                if self.count_buf > 0 {
                    let target_line = self.take_count().saturating_sub(1);
                    self.cursor_row = target_line.min(self.lines.len().saturating_sub(1));
                } else {
                    self.cursor_row = self.lines.len().saturating_sub(1);
                }
                self.clamp_cursor_normal();
            }
            KeyCode::Char('w') => {
                let count = self.take_count();
                for _ in 0..count {
                    self.move_word_forward();
                }
            }
            KeyCode::Char('e') => {
                let count = self.take_count();
                for _ in 0..count {
                    self.move_word_end();
                }
            }
            KeyCode::Char('b') => {
                let count = self.take_count();
                for _ in 0..count {
                    self.move_word_backward();
                }
            }
            KeyCode::Char('f') => {
                self.count_buf = 0;
                self.pending = VimPending::FindChar {
                    op: None,
                    kind: FindKind::FindFwd,
                };
            }
            KeyCode::Char('t') => {
                self.count_buf = 0;
                self.pending = VimPending::FindChar {
                    op: None,
                    kind: FindKind::TillFwd,
                };
            }
            KeyCode::Char('F') => {
                self.count_buf = 0;
                self.pending = VimPending::FindChar {
                    op: None,
                    kind: FindKind::FindBwd,
                };
            }
            KeyCode::Char('T') => {
                self.count_buf = 0;
                self.pending = VimPending::FindChar {
                    op: None,
                    kind: FindKind::TillBwd,
                };
            }
            KeyCode::Char(';') => {
                self.count_buf = 0;
                if let Some((kind, ch)) = self.last_find {
                    if let Some(col) = self.find_char_col(kind, ch) {
                        self.cursor_col = col;
                    }
                }
            }
            KeyCode::Char(',') => {
                self.count_buf = 0;
                if let Some((kind, ch)) = self.last_find {
                    if let Some(col) = self.find_char_col(kind.reversed(), ch) {
                        self.cursor_col = col;
                    }
                }
            }
            KeyCode::Char('x') => {
                let count = self.take_count();
                self.push_undo();
                for _ in 0..count {
                    if self.cursor_col < self.current_line_len() {
                        self.delete_forward();
                    }
                }
                self.clamp_cursor_normal();
            }
            KeyCode::Char('p') => {
                self.count_buf = 0;
                if let Some(yanked) = self.yank_buf.clone() {
                    self.push_undo();
                    if self.yank_is_line {
                        self.cursor_row += 1;
                        self.lines.insert(self.cursor_row, yanked);
                        self.cursor_col = 0;
                    } else {
                        let insert_col = (self.cursor_col + 1).min(self.current_line_len());
                        let line = &mut self.lines[self.cursor_row];
                        let byte_idx = char_to_byte_idx(line, insert_col);
                        line.insert_str(byte_idx, &yanked);
                        let added = yanked.chars().count();
                        self.cursor_col = insert_col + added.saturating_sub(1);
                    }
                }
            }
            KeyCode::Char('u') => {
                self.count_buf = 0;
                self.undo();
            }
            KeyCode::Char('r') => {
                self.count_buf = 0;
                self.pending = VimPending::ReplaceChar;
            }
            KeyCode::Char('v') => {
                self.count_buf = 0;
                self.visual_anchor = Some((self.cursor_row, self.cursor_col));
                self.vim_submode = VimSubMode::Visual;
            }
            KeyCode::Char('V') => {
                self.count_buf = 0;
                self.visual_anchor = Some((self.cursor_row, 0));
                self.vim_submode = VimSubMode::VisualLine;
            }
            KeyCode::Char('d') => self.pending = VimPending::Operator('d'),
            KeyCode::Char('c') => self.pending = VimPending::Operator('c'),
            KeyCode::Char('y') => self.pending = VimPending::Operator('y'),
            KeyCode::Char('g') => self.pending = VimPending::GPrefix,
            _ => {
                self.count_buf = 0;
            }
        }
    }

    fn take_count(&mut self) -> usize {
        let c = self.count_buf;
        self.count_buf = 0;
        if c == 0 { 1 } else { c }
    }

    fn handle_operator_motion(&mut self, op: char, key: KeyEvent) {
        let count = self.take_count();
        match key.code {
            KeyCode::Char(c) if c == op => match op {
                'd' => {
                    self.push_undo();
                    for _ in 0..count {
                        if self.lines.len() == 1 && self.lines[0].is_empty() {
                            break;
                        }
                        self.delete_current_line();
                    }
                }
                'c' => {
                    self.push_undo();
                    self.yank_buf = Some(self.lines[self.cursor_row].clone());
                    self.yank_is_line = true;
                    self.lines[self.cursor_row].clear();
                    self.cursor_col = 0;
                    self.vim_submode = VimSubMode::Insert;
                }
                'y' => {
                    let end = (self.cursor_row + count).min(self.lines.len());
                    self.set_yank(self.lines[self.cursor_row..end].join("\n"), true);
                }
                _ => {}
            },
            KeyCode::Char('t') => {
                self.pending = VimPending::FindChar {
                    op: Some(op),
                    kind: FindKind::TillFwd,
                };
            }
            KeyCode::Char('f') => {
                self.pending = VimPending::FindChar {
                    op: Some(op),
                    kind: FindKind::FindFwd,
                };
            }
            KeyCode::Char('T') => {
                self.pending = VimPending::FindChar {
                    op: Some(op),
                    kind: FindKind::TillBwd,
                };
            }
            KeyCode::Char('F') => {
                self.pending = VimPending::FindChar {
                    op: Some(op),
                    kind: FindKind::FindBwd,
                };
            }
            KeyCode::Char('i') => {
                self.pending = VimPending::TextObj { op, inner: true };
            }
            KeyCode::Char('a') => {
                self.pending = VimPending::TextObj { op, inner: false };
            }
            KeyCode::Char('w') => {
                let end = self.word_forward_col_on_line();
                self.apply_operator_range(op, self.cursor_col, end);
            }
            KeyCode::Char('e') => {
                let end = (self.word_end_col_on_line() + 1).min(self.current_line_len());
                self.apply_operator_range(op, self.cursor_col, end);
            }
            KeyCode::Char('b') => {
                let start = self.word_backward_col_on_line();
                self.apply_operator_range(op, start, self.cursor_col);
            }
            KeyCode::Char('0') => {
                self.apply_operator_range(op, 0, self.cursor_col);
            }
            KeyCode::Char('^') => {
                let target = self.first_non_whitespace_col();
                let (s, e) = if target <= self.cursor_col {
                    (target, self.cursor_col)
                } else {
                    (self.cursor_col, target)
                };
                self.apply_operator_range(op, s, e);
            }
            KeyCode::Char('$') => {
                let len = self.current_line_len();
                self.apply_operator_range(op, self.cursor_col, len);
            }
            _ => {}
        }
    }

    fn apply_operator_range(&mut self, op: char, start_col: usize, end_col: usize) {
        let len = self.current_line_len();
        let start = start_col.min(len);
        let end = end_col.min(len);
        if start > end {
            return;
        }

        let extracted = self.slice_chars(start, end);
        match op {
            'y' => {
                self.set_yank(extracted, false);
                self.cursor_col = start;
            }
            'd' => {
                self.push_undo();
                self.yank_buf = Some(extracted);
                self.yank_is_line = false;
                self.delete_char_range(start, end);
                self.cursor_col = start;
                self.clamp_cursor_normal();
            }
            'c' => {
                self.push_undo();
                self.yank_buf = Some(extracted);
                self.yank_is_line = false;
                self.delete_char_range(start, end);
                self.cursor_col = start;
                self.vim_submode = VimSubMode::Insert;
            }
            _ => {}
        }
    }

    fn slice_chars(&self, start_col: usize, end_col: usize) -> String {
        self.lines[self.cursor_row]
            .chars()
            .skip(start_col)
            .take(end_col.saturating_sub(start_col))
            .collect()
    }

    fn delete_char_range(&mut self, start_col: usize, end_col: usize) {
        let line = &mut self.lines[self.cursor_row];
        let start_b = char_to_byte_idx(line, start_col);
        let end_b = char_to_byte_idx(line, end_col);
        if start_b < end_b {
            line.replace_range(start_b..end_b, "");
        }
    }

    fn replace_char_at_cursor(&mut self, new_ch: char) {
        let line = &mut self.lines[self.cursor_row];
        let start_b = char_to_byte_idx(line, self.cursor_col);
        let end_b = char_to_byte_idx(line, self.cursor_col + 1);
        if start_b < end_b {
            let mut buf = [0u8; 4];
            let s = new_ch.encode_utf8(&mut buf);
            line.replace_range(start_b..end_b, s);
        }
    }

    fn find_char_col(&self, kind: FindKind, target: char) -> Option<usize> {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        match kind {
            FindKind::FindFwd => {
                for i in (self.cursor_col + 1)..chars.len() {
                    if chars[i] == target {
                        return Some(i);
                    }
                }
                None
            }
            FindKind::TillFwd => {
                for i in (self.cursor_col + 1)..chars.len() {
                    if chars[i] == target {
                        return Some(i.saturating_sub(1));
                    }
                }
                None
            }
            FindKind::FindBwd => {
                for i in (0..self.cursor_col).rev() {
                    if chars[i] == target {
                        return Some(i);
                    }
                }
                None
            }
            FindKind::TillBwd => {
                for i in (0..self.cursor_col).rev() {
                    if chars[i] == target {
                        return Some(i + 1);
                    }
                }
                None
            }
        }
    }

    fn find_char_op_range(&self, kind: FindKind, target: char) -> Option<(usize, usize)> {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        match kind {
            FindKind::FindFwd => {
                for i in (self.cursor_col + 1)..chars.len() {
                    if chars[i] == target {
                        return Some((self.cursor_col, i + 1));
                    }
                }
                None
            }
            FindKind::TillFwd => {
                for i in (self.cursor_col + 1)..chars.len() {
                    if chars[i] == target {
                        return Some((self.cursor_col, i));
                    }
                }
                None
            }
            FindKind::FindBwd => {
                for i in (0..self.cursor_col).rev() {
                    if chars[i] == target {
                        return Some((i, self.cursor_col));
                    }
                }
                None
            }
            FindKind::TillBwd => {
                for i in (0..self.cursor_col).rev() {
                    if chars[i] == target {
                        return Some((i + 1, self.cursor_col));
                    }
                }
                None
            }
        }
    }

    fn text_object_range(&self, obj: char, inner: bool) -> Option<(usize, usize)> {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        if chars.is_empty() {
            return None;
        }
        let col = self.cursor_col.min(chars.len() - 1);

        if obj == 'w' {
            let is_word = |c: char| c.is_alphanumeric() || c == '_';
            let target_is_word = is_word(chars[col]);
            let mut start = col;
            while start > 0 && is_word(chars[start - 1]) == target_is_word {
                start -= 1;
            }
            let mut end = col + 1;
            while end < chars.len() && is_word(chars[end]) == target_is_word {
                end += 1;
            }
            if !inner {
                while end < chars.len() && chars[end].is_whitespace() {
                    end += 1;
                }
            }
            return Some((start, end));
        }

        let (open, close) = match obj {
            '"' => ('"', '"'),
            '\'' => ('\'', '\''),
            '`' => ('`', '`'),
            '(' | ')' | 'b' => ('(', ')'),
            '[' | ']' => ('[', ']'),
            '{' | '}' | 'B' => ('{', '}'),
            _ => return None,
        };

        let (l, r) = if open == close {
            let mut left = None;
            for i in (0..=col).rev() {
                if chars[i] == open {
                    left = Some(i);
                    break;
                }
            }
            let l = left?;
            let mut right = None;
            for j in (l + 1)..chars.len() {
                if chars[j] == close {
                    right = Some(j);
                    break;
                }
            }
            (l, right?)
        } else {
            let mut left = None;
            let mut depth = 0usize;
            for i in (0..=col).rev() {
                if chars[i] == close && i != col {
                    depth += 1;
                } else if chars[i] == open {
                    if depth == 0 {
                        left = Some(i);
                        break;
                    }
                    depth -= 1;
                }
            }
            let l = left?;
            let mut right = None;
            let mut depth = 0usize;
            for j in (l + 1)..chars.len() {
                if chars[j] == open {
                    depth += 1;
                } else if chars[j] == close {
                    if depth == 0 {
                        right = Some(j);
                        break;
                    }
                    depth -= 1;
                }
            }
            (l, right?)
        };

        if inner {
            Some((l + 1, r))
        } else {
            Some((l, r + 1))
        }
    }

    fn join_next_line(&mut self) {
        if self.cursor_row + 1 >= self.lines.len() {
            return;
        }
        let next = self.lines.remove(self.cursor_row + 1);
        let trimmed_next = next.trim_start();
        let cur = &mut self.lines[self.cursor_row];
        let join_col = cur.chars().count();
        if !cur.is_empty() && !cur.ends_with(' ') && !trimmed_next.is_empty() {
            cur.push(' ');
        }
        cur.push_str(trimmed_next);
        self.cursor_col = join_col;
        self.clamp_cursor_normal();
    }

    fn toggle_case_at_cursor(&mut self) {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        if self.cursor_col >= chars.len() {
            return;
        }
        let ch = chars[self.cursor_col];
        let toggled: String = if ch.is_lowercase() {
            ch.to_uppercase().collect()
        } else {
            ch.to_lowercase().collect()
        };
        let line = &mut self.lines[self.cursor_row];
        let start_b = char_to_byte_idx(line, self.cursor_col);
        let end_b = char_to_byte_idx(line, self.cursor_col + 1);
        line.replace_range(start_b..end_b, &toggled);
        if self.cursor_col + 1 < chars.len() {
            self.cursor_col += 1;
        }
    }

    fn indent_line(&mut self, row: usize) {
        if let Some(line) = self.lines.get_mut(row) {
            line.insert_str(0, "  ");
        }
    }

    fn outdent_line(&mut self, row: usize) {
        if let Some(line) = self.lines.get_mut(row) {
            if line.starts_with("  ") {
                line.drain(..2);
            } else if line.starts_with(' ') || line.starts_with('\t') {
                line.remove(0);
            }
        }
    }

    fn jump_matching_bracket(&mut self) {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        if self.cursor_col >= chars.len() {
            return;
        }
        let ch = chars[self.cursor_col];
        let (open, close, forward) = match ch {
            '(' => ('(', ')', true),
            ')' => ('(', ')', false),
            '[' => ('[', ']', true),
            ']' => ('[', ']', false),
            '{' => ('{', '}', true),
            '}' => ('{', '}', false),
            _ => return,
        };
        if forward {
            let mut depth = 0usize;
            for r in self.cursor_row..self.lines.len() {
                let row_chars: Vec<char> = self.lines[r].chars().collect();
                let start_c = if r == self.cursor_row { self.cursor_col } else { 0 };
                for c in start_c..row_chars.len() {
                    if row_chars[c] == open {
                        depth += 1;
                    } else if row_chars[c] == close {
                        depth -= 1;
                        if depth == 0 {
                            self.cursor_row = r;
                            self.cursor_col = c;
                            return;
                        }
                    }
                }
            }
        } else {
            let mut depth = 0usize;
            for r in (0..=self.cursor_row).rev() {
                let row_chars: Vec<char> = self.lines[r].chars().collect();
                let end_c = if r == self.cursor_row {
                    self.cursor_col
                } else {
                    row_chars.len().saturating_sub(1)
                };
                if row_chars.is_empty() {
                    continue;
                }
                for c in (0..=end_c.min(row_chars.len() - 1)).rev() {
                    if row_chars[c] == close {
                        depth += 1;
                    } else if row_chars[c] == open {
                        depth -= 1;
                        if depth == 0 {
                            self.cursor_row = r;
                            self.cursor_col = c;
                            return;
                        }
                    }
                }
            }
        }
    }

    fn first_non_whitespace_col(&self) -> usize {
        self.lines[self.cursor_row]
            .chars()
            .position(|c| !c.is_whitespace())
            .unwrap_or(0)
    }

    fn word_forward_col_on_line(&self) -> usize {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        let mut i = self.cursor_col;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        i
    }

    fn word_end_col_on_line(&self) -> usize {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        if chars.is_empty() {
            return 0;
        }
        let mut i = (self.cursor_col + 1).min(chars.len() - 1);
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        while i + 1 < chars.len() && !chars[i + 1].is_whitespace() {
            i += 1;
        }
        i.min(chars.len() - 1)
    }

    fn word_backward_col_on_line(&self) -> usize {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        let mut i = self.cursor_col.saturating_sub(1);
        while i > 0 && chars[i].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }

    fn insert_char(&mut self, c: char) {
        let line = &mut self.lines[self.cursor_row];
        let byte_idx = char_to_byte_idx(line, self.cursor_col);
        line.insert(byte_idx, c);
        self.cursor_col += 1;
    }

    fn insert_newline(&mut self) {
        let line = &mut self.lines[self.cursor_row];
        let byte_idx = char_to_byte_idx(line, self.cursor_col);
        let tail = line.split_off(byte_idx);
        self.cursor_row += 1;
        self.lines.insert(self.cursor_row, tail);
        self.cursor_col = 0;
    }

    fn backspace(&mut self) {
        if self.cursor_col > 0 {
            let line = &mut self.lines[self.cursor_row];
            let start = char_to_byte_idx(line, self.cursor_col - 1);
            let end = char_to_byte_idx(line, self.cursor_col);
            line.replace_range(start..end, "");
            self.cursor_col -= 1;
        } else if self.cursor_row > 0 {
            let current = self.lines.remove(self.cursor_row);
            self.cursor_row -= 1;
            let prev_len = self.current_line_len();
            self.lines[self.cursor_row].push_str(&current);
            self.cursor_col = prev_len;
        }
    }

    fn delete_forward(&mut self) {
        let len = self.current_line_len();
        if self.cursor_col < len {
            let line = &mut self.lines[self.cursor_row];
            let start = char_to_byte_idx(line, self.cursor_col);
            let end = char_to_byte_idx(line, self.cursor_col + 1);
            line.replace_range(start..end, "");
        } else if self.cursor_row + 1 < self.lines.len() {
            let next = self.lines.remove(self.cursor_row + 1);
            self.lines[self.cursor_row].push_str(&next);
        }
    }

    fn delete_current_line(&mut self) {
        self.yank_buf = Some(self.lines[self.cursor_row].clone());
        self.yank_is_line = true;
        if self.lines.len() == 1 {
            self.lines[0].clear();
            self.cursor_col = 0;
        } else {
            self.lines.remove(self.cursor_row);
            if self.cursor_row >= self.lines.len() {
                self.cursor_row = self.lines.len() - 1;
            }
            self.clamp_cursor_normal();
        }
    }

    fn move_left(&mut self) {
        if self.cursor_col > 0 {
            self.cursor_col -= 1;
        }
    }

    fn move_right(&mut self, allow_end: bool) {
        let len = self.current_line_len();
        let max_col = if allow_end { len } else { len.saturating_sub(1) };
        if self.cursor_col < max_col {
            self.cursor_col += 1;
        }
    }

    fn move_up(&mut self, allow_end: bool) {
        if self.cursor_row > 0 {
            self.cursor_row -= 1;
            if allow_end {
                self.clamp_cursor_insert();
            } else {
                self.clamp_cursor_normal();
            }
        }
    }

    fn move_down(&mut self, allow_end: bool) {
        if self.cursor_row + 1 < self.lines.len() {
            self.cursor_row += 1;
            if allow_end {
                self.clamp_cursor_insert();
            } else {
                self.clamp_cursor_normal();
            }
        }
    }

    fn move_word_forward(&mut self) {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        let mut i = self.cursor_col;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i < chars.len() {
            self.cursor_col = i;
        } else if self.cursor_row + 1 < self.lines.len() {
            self.cursor_row += 1;
            self.cursor_col = 0;
        } else {
            self.cursor_col = chars.len().saturating_sub(1);
        }
    }

    fn move_word_end(&mut self) {
        let end = self.word_end_col_on_line();
        if end > self.cursor_col {
            self.cursor_col = end;
        } else if self.cursor_row + 1 < self.lines.len() {
            self.cursor_row += 1;
            self.cursor_col = 0;
            self.cursor_col = self.word_end_col_on_line();
        }
    }

    fn move_word_backward(&mut self) {
        if self.cursor_col == 0 {
            if self.cursor_row > 0 {
                self.cursor_row -= 1;
                self.cursor_col = self.current_line_len().saturating_sub(1);
            }
            return;
        }
        self.cursor_col = self.word_backward_col_on_line();
    }
    fn handle_vim_visual_key(&mut self, key: KeyEvent) {
        let pending = std::mem::replace(&mut self.pending, VimPending::None);
        match pending {
            VimPending::GPrefix => {
                if key.code == KeyCode::Char('g') {
                    self.cursor_row = 0;
                    self.cursor_col = 0;
                    self.clamp_cursor_normal();
                }
                return;
            }
            VimPending::FindChar { kind, .. } => {
                if let KeyCode::Char(target) = key.code {
                    self.last_find = Some((kind, target));
                    if let Some(col) = self.find_char_col(kind, target) {
                        self.cursor_col = col;
                    }
                }
                return;
            }
            _ => {}
        }

        match key.code {
            KeyCode::Esc => {
                self.visual_anchor = None;
                self.vim_submode = VimSubMode::Normal;
            }
            KeyCode::Char('v') => {
                if self.vim_submode == VimSubMode::Visual {
                    self.visual_anchor = None;
                    self.vim_submode = VimSubMode::Normal;
                } else {
                    self.vim_submode = VimSubMode::Visual;
                }
            }
            KeyCode::Char('V') => {
                if self.vim_submode == VimSubMode::VisualLine {
                    self.visual_anchor = None;
                    self.vim_submode = VimSubMode::Normal;
                } else {
                    self.vim_submode = VimSubMode::VisualLine;
                }
            }
            KeyCode::Char('h') | KeyCode::Left => self.move_left(),
            KeyCode::Char('l') | KeyCode::Right => self.move_right(false),
            KeyCode::Char('k') | KeyCode::Up => self.move_up(false),
            KeyCode::Char('j') | KeyCode::Down => self.move_down(false),
            KeyCode::Char('0') | KeyCode::Home => self.cursor_col = 0,
            KeyCode::Char('^') => self.cursor_col = self.first_non_whitespace_col(),
            KeyCode::Char('$') | KeyCode::End => {
                let len = self.current_line_len();
                self.cursor_col = len.saturating_sub(1);
            }
            KeyCode::Char('G') => {
                self.cursor_row = self.lines.len().saturating_sub(1);
                self.clamp_cursor_normal();
            }
            KeyCode::Char('g') => self.pending = VimPending::GPrefix,
            KeyCode::Char('w') => self.move_word_forward(),
            KeyCode::Char('e') => self.move_word_end(),
            KeyCode::Char('b') => self.move_word_backward(),
            KeyCode::Char('f') => {
                self.pending = VimPending::FindChar {
                    op: None,
                    kind: FindKind::FindFwd,
                };
            }
            KeyCode::Char('t') => {
                self.pending = VimPending::FindChar {
                    op: None,
                    kind: FindKind::TillFwd,
                };
            }
            KeyCode::Char('F') => {
                self.pending = VimPending::FindChar {
                    op: None,
                    kind: FindKind::FindBwd,
                };
            }
            KeyCode::Char('T') => {
                self.pending = VimPending::FindChar {
                    op: None,
                    kind: FindKind::TillBwd,
                };
            }
            KeyCode::Char(';') => {
                if let Some((kind, ch)) = self.last_find {
                    if let Some(col) = self.find_char_col(kind, ch) {
                        self.cursor_col = col;
                    }
                }
            }
            KeyCode::Char(',') => {
                if let Some((kind, ch)) = self.last_find {
                    if let Some(col) = self.find_char_col(kind.reversed(), ch) {
                        self.cursor_col = col;
                    }
                }
            }
            KeyCode::Char('y') => {
                if let Some((start, end, is_line)) = self.selection_bounds() {
                    let text = self.extract_range_text(start, end, is_line);
                    self.set_yank(text, is_line);
                    self.cursor_row = start.0;
                    self.cursor_col = if is_line { 0 } else { start.1 };
                }
                self.visual_anchor = None;
                self.vim_submode = VimSubMode::Normal;
                self.clamp_cursor_normal();
            }
            KeyCode::Char('d') | KeyCode::Char('x') => {
                if let Some((start, end, is_line)) = self.selection_bounds() {
                    self.push_undo();
                    self.yank_buf = Some(self.extract_range_text(start, end, is_line));
                    self.yank_is_line = is_line;
                    self.delete_range_text(start, end, is_line);
                }
                self.visual_anchor = None;
                self.vim_submode = VimSubMode::Normal;
                self.clamp_cursor_normal();
            }
            KeyCode::Char('c') => {
                if let Some((start, end, is_line)) = self.selection_bounds() {
                    self.push_undo();
                    self.yank_buf = Some(self.extract_range_text(start, end, is_line));
                    self.yank_is_line = is_line;
                    self.delete_range_text(start, end, is_line);
                    self.visual_anchor = None;
                    self.vim_submode = VimSubMode::Insert;
                }
            }
            KeyCode::Char('=') => {
                self.format_sql_or_selection();
            }
            KeyCode::Char('>') => {
                if let Some((start, end, _)) = self.selection_bounds() {
                    self.push_undo();
                    for r in start.0..=end.0 {
                        self.indent_line(r);
                    }
                }
                self.visual_anchor = None;
                self.vim_submode = VimSubMode::Normal;
            }
            KeyCode::Char('<') => {
                if let Some((start, end, _)) = self.selection_bounds() {
                    self.push_undo();
                    for r in start.0..=end.0 {
                        self.outdent_line(r);
                    }
                }
                self.visual_anchor = None;
                self.vim_submode = VimSubMode::Normal;
            }
            _ => {}
        }
    }

    fn extract_range_text(
        &self,
        start: (usize, usize),
        end: (usize, usize),
        is_line: bool,
    ) -> String {
        if is_line {
            let s_row = start.0.min(self.lines.len().saturating_sub(1));
            let e_row = end.0.min(self.lines.len().saturating_sub(1));
            return self.lines[s_row..=e_row].join("\n");
        }
        if start.0 == end.0 {
            let line = &self.lines[start.0];
            let s_b = char_to_byte_idx(line, start.1);
            let e_b = char_to_byte_idx(line, end.1 + 1);
            return line[s_b..e_b].to_string();
        }
        let mut out = Vec::new();
        let first = &self.lines[start.0];
        out.push(first[char_to_byte_idx(first, start.1)..].to_string());
        for r in (start.0 + 1)..end.0 {
            out.push(self.lines[r].clone());
        }
        let last = &self.lines[end.0];
        out.push(last[..char_to_byte_idx(last, end.1 + 1)].to_string());
        out.join("\n")
    }

    fn delete_range_text(&mut self, start: (usize, usize), end: (usize, usize), is_line: bool) {
        self.replace_range_text(start, end, is_line, "");
    }

    fn replace_range_text(
        &mut self,
        start: (usize, usize),
        end: (usize, usize),
        is_line: bool,
        replacement: &str,
    ) {
        if is_line {
            let s_row = start.0.min(self.lines.len().saturating_sub(1));
            let e_row = end.0.min(self.lines.len().saturating_sub(1));
            self.lines.drain(s_row..=e_row);
            if replacement.is_empty() {
                if self.lines.is_empty() {
                    self.lines.push(String::new());
                }
                self.cursor_row = s_row.min(self.lines.len() - 1);
                self.cursor_col = 0;
            } else {
                let rep_lines: Vec<String> = replacement.lines().map(|s| s.to_string()).collect();
                for (offset, l) in rep_lines.into_iter().enumerate() {
                    self.lines.insert(s_row + offset, l);
                }
                self.cursor_row = s_row;
                self.cursor_col = 0;
            }
            return;
        }

        if start.0 == end.0 {
            let line = &mut self.lines[start.0];
            let s_b = char_to_byte_idx(line, start.1);
            let e_b = char_to_byte_idx(line, end.1 + 1);
            line.replace_range(s_b..e_b, replacement);
            self.cursor_row = start.0;
            self.cursor_col = start.1;
        } else {
            let prefix = {
                let first = &self.lines[start.0];
                first[..char_to_byte_idx(first, start.1)].to_string()
            };
            let suffix = {
                let last = &self.lines[end.0];
                last[char_to_byte_idx(last, end.1 + 1)..].to_string()
            };
            let combined = format!("{}{}{}", prefix, replacement, suffix);
            let new_lines: Vec<String> = combined.split('\n').map(|s| s.to_string()).collect();
            self.lines.drain(start.0..=end.0);
            for (offset, l) in new_lines.into_iter().enumerate() {
                self.lines.insert(start.0 + offset, l);
            }
            self.cursor_row = start.0;
            self.cursor_col = start.1;
        }
    }
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(idx, _)| idx)
        .unwrap_or_else(|| s.len())
}
