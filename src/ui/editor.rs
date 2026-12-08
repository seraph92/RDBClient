// 우측 상단 패널의 SQL 쿼리 에디터(VIM/TEXT 모드)와 테이블 구조 뷰어 탭을 렌더링하는 모듈

use crate::app::{App, FocusPane, MainTab};
use crate::i18n::tr;
use crate::ui::{draw_right_scrollbar, panel_block, COLOR_ACCENT, COLOR_FOCUS, COLOR_MUTED};
use ratatui::layout::{Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table};
use ratatui::Frame;

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == FocusPane::MainPanel;
    let lang = app.settings.language;
    let mode_badge = app.editor().mode_badge();

    let kb = &app.settings.keybindings;
    let title = match app.main_tab {
        MainTab::Editor => format!(
            " {} | {}  {} ",
            tr(lang, "[SQL 에디터]  테이블 구조 (2)", "[SQL Editor]  Structure (2)"),
            mode_badge,
            match lang {
                crate::config::Language::Ko => format!(
                    "[{}:모드  {}:전체  {}:현재줄]",
                    kb.toggle_editor_mode.display(),
                    kb.run_all.display(),
                    kb.run_line.display()
                ),
                crate::config::Language::En => format!(
                    "[{}:Mode  {}:RunAll  {}:RunLine]",
                    kb.toggle_editor_mode.display(),
                    kb.run_all.display(),
                    kb.run_line.display()
                ),
            }
        ),
        MainTab::Structure => match lang {
            crate::config::Language::Ko => format!(
                " SQL 에디터  [테이블 구조] (2) | [x/d:DDL 내보내기  {}:에디터로] ",
                kb.toggle_main_tab.display()
            ),
            crate::config::Language::En => format!(
                " SQL Editor  [Structure] (2) | [x/d:Export DDL  {}:Editor] ",
                kb.toggle_main_tab.display()
            ),
        },
    };

    let block = panel_block(&title, focused);
    let inner = block.inner(area);
    f.render_widget(block, area);

    match app.main_tab {
        MainTab::Editor => draw_editor(f, app, inner, area, focused),
        MainTab::Structure => draw_structure(f, app, inner, area, focused),
    }
}

fn draw_editor(f: &mut Frame, app: &mut App, area: Rect, outer_area: Rect, focused: bool) {
    let lang = app.settings.language;
    if area.height < 2 || area.width < 6 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(area);

    // SQL 에디터 탭 바
    let mut tab_spans = Vec::new();
    for (idx, tab) in app.editors.iter().enumerate() {
        let is_active = idx == app.active_editor_tab;
        if is_active {
            tab_spans.push(Span::styled(
                format!(" [{}] ", tab.title),
                Style::default()
                    .fg(Color::Black)
                    .bg(COLOR_ACCENT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            tab_spans.push(Span::styled(
                format!("  {}  ", tab.title),
                Style::default().fg(COLOR_MUTED),
            ));
        }
    }
    let kb = &app.settings.keybindings;
    tab_spans.push(Span::styled(
        match lang {
            crate::config::Language::Ko => format!(
                "  ({}:새탭  {}/{}:이전·다음탭  {}:닫기)",
                kb.new_tab.display(),
                kb.prev_tab.display(),
                kb.next_tab.display(),
                kb.close_tab.display()
            ),
            crate::config::Language::En => format!(
                "  ({}:NewTab  {}/{}:Prev/Next  {}:Close)",
                kb.new_tab.display(),
                kb.prev_tab.display(),
                kb.next_tab.display(),
                kb.close_tab.display()
            ),
        },
        Style::default().fg(COLOR_MUTED),
    ));
    f.render_widget(Paragraph::new(Line::from(tab_spans)), chunks[0]);

    let ed_area = chunks[1];
    app.layout_rects.editor_text = ed_area;
    let visible_height = ed_area.height as usize;
    app.editor_mut().ensure_visible(visible_height);

    let ed = app.editor();
    let start = ed.scroll_row;
    let end = (start + visible_height).min(ed.lines.len());
    let selection = ed.selection_bounds();
    let sel_style = Style::default().fg(Color::White).bg(Color::Rgb(56, 92, 150));
    let hl_style = Style::default()
        .fg(Color::Black)
        .bg(COLOR_FOCUS)
        .add_modifier(Modifier::BOLD);
    let hl_query: Option<&str> = if app.settings.vim_hlsearch && !app.vim_search_hidden {
        match &app.vim_cmdline {
            Some(('/', buf)) if !buf.is_empty() => Some(buf.as_str()),
            _ if !app.vim_last_search.is_empty() => Some(app.vim_last_search.as_str()),
            _ => None,
        }
    } else {
        None
    };
    let ignore_case = app.settings.vim_ignore_case;

    let mut rendered_lines = Vec::with_capacity(end - start);
    for (idx, line_text) in ed.lines[start..end].iter().enumerate() {
        let abs_row = start + idx;
        let line_no = abs_row + 1;
        let mut spans = vec![Span::styled(
            format!("{:>3} │ ", line_no),
            Style::default().fg(COLOR_MUTED),
        )];

        if let Some(((s_row, s_col), (e_row, e_col), is_line)) = selection {
            if abs_row >= s_row && abs_row <= e_row {
                if is_line {
                    let display = if line_text.is_empty() {
                        " "
                    } else {
                        line_text.as_str()
                    };
                    spans.push(Span::styled(display.to_string(), sel_style));
                } else {
                    let chars: Vec<char> = line_text.chars().collect();
                    let col_start = if abs_row == s_row { s_col } else { 0 };
                    let col_end = if abs_row == e_row {
                        (e_col + 1).min(chars.len())
                    } else {
                        chars.len()
                    };
                    let col_start = col_start.min(chars.len());
                    if col_start > 0 {
                        spans.push(Span::raw(chars[..col_start].iter().collect::<String>()));
                    }
                    if col_start < col_end {
                        spans.push(Span::styled(
                            chars[col_start..col_end].iter().collect::<String>(),
                            sel_style,
                        ));
                    } else if chars.is_empty() {
                        spans.push(Span::styled(" ", sel_style));
                    }
                    if col_end < chars.len() {
                        spans.push(Span::raw(chars[col_end..].iter().collect::<String>()));
                    }
                }
            } else {
                push_highlighted_spans(&mut spans, line_text, hl_query, ignore_case, hl_style);
            }
        } else {
            push_highlighted_spans(&mut spans, line_text, hl_query, ignore_case, hl_style);
        }

        rendered_lines.push(Line::from(spans));
    }

    let ed_total_lines = ed.lines.len();
    let ed_scroll_row = ed.scroll_row;
    let paragraph = Paragraph::new(rendered_lines);
    f.render_widget(paragraph, ed_area);
    draw_right_scrollbar(
        f,
        outer_area,
        ed_total_lines,
        visible_height,
        ed_scroll_row,
        focused,
    );

    if focused {
        let rel_row = ed.cursor_row.saturating_sub(ed.scroll_row);
        if rel_row < visible_height {
            let line = ed
                .lines
                .get(ed.cursor_row)
                .map(|s| s.as_str())
                .unwrap_or("");
            let col_offset: usize = line
                .chars()
                .take(ed.cursor_col)
                .map(|c| if c.is_ascii() { 1 } else { 2 })
                .sum();
            let cx = ed_area.x + 6 + (col_offset as u16).min(ed_area.width.saturating_sub(7));
            let cy = ed_area.y + rel_row as u16;
            f.set_cursor_position(Position::new(cx, cy));

            if let Some(ac) = &app.autocomplete {
                draw_autocomplete_popup(f, ac, cx, cy, ed_area, app.settings.autocomplete_enter);
            }
        }
    }
}

fn draw_autocomplete_popup(
    f: &mut Frame,
    ac: &crate::app::AutocompleteState,
    cursor_x: u16,
    cursor_y: u16,
    ed_area: Rect,
    accept_enter: bool,
) {
    if ac.items.is_empty() || ed_area.width < 20 || ed_area.height < 4 {
        return;
    }
    let popup_w = 46u16.min(ed_area.width.saturating_sub(2));
    let popup_h = (ac.items.len() as u16 + 2).min(10).min(ed_area.height);

    let x = cursor_x.min(ed_area.x + ed_area.width.saturating_sub(popup_w));
    let y = if cursor_y + 1 + popup_h <= ed_area.y + ed_area.height {
        cursor_y + 1
    } else {
        cursor_y.saturating_sub(popup_h).max(ed_area.y)
    };
    let popup = Rect::new(x, y, popup_w, popup_h);
    f.render_widget(Clear, popup);

    let items: Vec<ListItem> = ac
        .items
        .iter()
        .map(|item| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("[{}] ", item.kind.tag()),
                    Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(&item.label, Style::default().add_modifier(Modifier::BOLD)),
                Span::styled(
                    format!("  {}", item.detail),
                    Style::default().fg(COLOR_MUTED),
                ),
            ]))
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(ac.selected.min(ac.items.len() - 1)));
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(COLOR_ACCENT))
                .title(if accept_enter {
                    " Autocomplete ([Tab/Enter]) "
                } else {
                    " Autocomplete ([Tab]) "
                }),
        )
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_FOCUS)
                .add_modifier(Modifier::BOLD),
        );
    f.render_stateful_widget(list, popup, &mut state);
    draw_right_scrollbar(
        f,
        popup,
        ac.items.len(),
        popup.height.saturating_sub(2) as usize,
        state.offset(),
        true,
    );
}

fn draw_structure(f: &mut Frame, app: &App, area: Rect, outer_area: Rect, focused: bool) {
    let lang = app.settings.language;
    let Some(detail) = &app.current_table_detail else {
        let empty = Paragraph::new(tr(
            lang,
            "\n좌측 탐색기에서 테이블을 선택하고 [Enter]를 누르면\n컬럼, 타입, 기본키(PK), 인덱스 정보가 여기에 표시됩니다.",
            "\nSelect a table in Explorer and press [Enter]\nto view columns, types, primary keys, and indexes.",
        ))
        .style(Style::default().fg(COLOR_MUTED));
        f.render_widget(empty, area);
        return;
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Percentage(65),
            Constraint::Min(4),
        ])
        .split(area);

    let counts_text = if matches!(lang, crate::config::Language::En) {
        format!(
            "  ({} columns, {} indexes)",
            detail.columns.len(),
            detail.indexes.len()
        )
    } else {
        format!(
            "  (컬럼 {}개, 인덱스 {}개)",
            detail.columns.len(),
            detail.indexes.len()
        )
    };

    let header_line = Paragraph::new(Line::from(vec![
        Span::styled(
            tr(lang, "테이블: ", "Table: "),
            Style::default().fg(COLOR_MUTED),
        ),
        Span::styled(
            format!("{}.{}", detail.schema, detail.table),
            Style::default()
                .fg(COLOR_ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(counts_text),
    ]));
    f.render_widget(header_line, chunks[0]);

    let col_header = Row::new(vec![
        "PK",
        tr(lang, "컬럼명", "Column"),
        tr(lang, "데이터 타입", "Data Type"),
        "NULL",
        tr(lang, "기본값", "Default"),
    ])
    .style(
        Style::default()
            .fg(COLOR_FOCUS)
            .add_modifier(Modifier::BOLD),
    );

    let skip = app
        .structure_scroll
        .min(detail.columns.len().saturating_sub(1));
    let col_rows: Vec<Row> = detail
        .columns
        .iter()
        .skip(skip)
        .map(|c| {
            Row::new(vec![
                Cell::from(if c.is_pk { "PK" } else { "" })
                    .style(Style::default().fg(Color::Yellow)),
                Cell::from(c.name.as_str()),
                Cell::from(c.data_type.as_str()).style(Style::default().fg(COLOR_ACCENT)),
                Cell::from(if c.nullable { "YES" } else { "NOT NULL" }),
                Cell::from(c.default_value.as_deref().unwrap_or("-")),
            ])
        })
        .collect();

    let col_table = Table::new(
        col_rows,
        [
            Constraint::Length(4),
            Constraint::Percentage(28),
            Constraint::Percentage(28),
            Constraint::Length(10),
            Constraint::Percentage(26),
        ],
    )
    .header(col_header)
    .column_spacing(1);
    f.render_widget(col_table, chunks[1]);
    draw_right_scrollbar(
        f,
        outer_area,
        detail.columns.len(),
        chunks[1].height.saturating_sub(1) as usize,
        skip,
        focused,
    );

    let idx_header = Row::new(vec![
        tr(lang, "인덱스명", "Index Name"),
        tr(lang, "속성", "Type"),
        tr(lang, "대상 컬럼", "Columns"),
    ])
    .style(
        Style::default()
            .fg(Color::LightGreen)
            .add_modifier(Modifier::BOLD),
    );
    let idx_rows: Vec<Row> = detail
        .indexes
        .iter()
        .map(|idx| {
            let kind = if idx.is_primary {
                "PRIMARY"
            } else if idx.is_unique {
                "UNIQUE"
            } else {
                "INDEX"
            };
            Row::new(vec![
                Cell::from(idx.name.as_str()),
                Cell::from(kind),
                Cell::from(idx.columns.join(", ")),
            ])
        })
        .collect();

    let idx_table = Table::new(
        idx_rows,
        [
            Constraint::Percentage(35),
            Constraint::Length(10),
            Constraint::Percentage(55),
        ],
    )
    .header(idx_header)
    .column_spacing(1);
    f.render_widget(idx_table, chunks[2]);
}

fn push_highlighted_spans<'a>(
    spans: &mut Vec<Span<'a>>,
    line_text: &'a str,
    hl_query: Option<&str>,
    ignore_case: bool,
    hl_style: Style,
) {
    let Some(q) = hl_query else {
        spans.push(Span::raw(line_text));
        return;
    };
    if q.is_empty() {
        spans.push(Span::raw(line_text));
        return;
    }
    let (haystack, needle) = if ignore_case {
        (line_text.to_ascii_lowercase(), q.to_ascii_lowercase())
    } else {
        (line_text.to_string(), q.to_string())
    };
    if needle.is_empty() {
        spans.push(Span::raw(line_text));
        return;
    }
    let mut pos = 0usize;
    while let Some(rel) = haystack[pos..].find(&needle) {
        let m_start = pos + rel;
        let m_end = m_start + needle.len();
        if m_start > pos {
            spans.push(Span::raw(line_text[pos..m_start].to_string()));
        }
        spans.push(Span::styled(line_text[m_start..m_end].to_string(), hl_style));
        pos = m_end;
    }
    if pos < line_text.len() {
        spans.push(Span::raw(line_text[pos..].to_string()));
    }
}
