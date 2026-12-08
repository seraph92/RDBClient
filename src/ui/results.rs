// 우측 하단 패널의 SQL 실행 결과 테이블 그리드(상하/좌우 스크롤)를 렌더링하는 모듈

use crate::app::{App, FocusPane};
use crate::i18n::tr;
use crate::ui::{
    draw_right_scrollbar, panel_block, COLOR_ACCENT, COLOR_FOCUS, COLOR_MUTED, COLOR_OK,
};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, TableState};
use ratatui::Frame;

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == FocusPane::Results;
    let lang = app.settings.language;
    app.result_viewport_rows = area.height.saturating_sub(3).max(1) as usize;
    app.layout_rects.results_rows = Rect {
        x: area.x + 1,
        y: area.y + 2, // 상단 테두리(1) + 테이블 헤더(1) 아래
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(3),
    };

    let title = match &app.query_result {
        Some(res) if res.is_select => {
            if app.paged_sql_base.is_some() {
                let start = app.result_page * app.result_page_size + 1;
                let end = app.result_page * app.result_page_size + res.rows.len();
                let next_hint = if res.has_more {
                    tr(lang, " · ]:다음", " · ]:Next")
                } else {
                    ""
                };
                let prev_hint = if app.result_page > 0 {
                    tr(lang, "[:이전 · ", "[:Prev · ")
                } else {
                    ""
                };
                format!(
                    " {} - Page {} ({}~{}{}, {}{} | {}ms) {} ",
                    tr(lang, "실행 결과 (3)", "Results (3)"),
                    app.result_page + 1,
                    start,
                    end,
                    tr(lang, "건", " rows"),
                    prev_hint,
                    next_hint,
                    res.elapsed_ms,
                    tr(lang, "[←/→:컬럼  x:저장]", "[←/→:Cols  x:Export]")
                )
            } else {
                format!(
                    " {} - {}{} ({}ms) | {} ",
                    tr(lang, "실행 결과 (3)", "Results (3)"),
                    res.rows.len(),
                    tr(lang, "건", " rows"),
                    res.elapsed_ms,
                    tr(lang, "[←/→:컬럼스크롤  x:내보내기]", "[←/→:ColScroll  x:Export]")
                )
            }
        }
        Some(res) => format!(
            " {} - {} {} ({}ms) ",
            tr(lang, "실행 결과 (3)", "Results (3)"),
            tr(lang, "영향 행", "Affected"),
            res.affected_rows,
            res.elapsed_ms
        ),
        None => tr(lang, " 실행 결과 (3) ", " Results (3) ").to_string(),
    };

    let block = panel_block(&title, focused);

    let Some(res) = &app.query_result else {
        let kb = &app.settings.keybindings;
        let empty_text = match lang {
            crate::config::Language::Ko => format!(
                "\nSQL을 실행([{}] 또는 [{}])하거나 탐색기에서 [p]를 눌러 테이블 데이터를 미리보세요.",
                kb.run_all.display(),
                kb.run_line.display()
            ),
            crate::config::Language::En => format!(
                "\nRun SQL ([{}] or [{}]) or press [p] in Explorer to preview table rows.",
                kb.run_all.display(),
                kb.run_line.display()
            ),
        };
        let empty = Paragraph::new(empty_text)
            .style(Style::default().fg(COLOR_MUTED))
            .block(block);
        f.render_widget(empty, area);
        return;
    };

    if !res.is_select {
        let msg = Paragraph::new(format!(
            "\n{}\n\n{}: {}\n{}: {}ms",
            tr(lang, "명령이 정상적으로 실행되었습니다.", "Statement executed successfully."),
            tr(lang, "영향 받은 행", "Affected rows"),
            res.affected_rows,
            tr(lang, "소요 시간", "Elapsed"),
            res.elapsed_ms
        ))
        .style(Style::default().fg(COLOR_OK))
        .block(block);
        f.render_widget(msg, area);
        return;
    }

    if res.columns.is_empty() {
        let empty = Paragraph::new(tr(lang, "\n조회된 결과가 0건입니다.", "\n0 rows returned."))
            .style(Style::default().fg(COLOR_MUTED))
            .block(block);
        f.render_widget(empty, area);
        return;
    }

    let inner_width = area.width.saturating_sub(4) as usize;
    let col_offset = app
        .result_col_offset
        .min(res.columns.len().saturating_sub(1));

    // 화면 너비에 맞게 표시할 컬럼 슬라이스 계산
    let mut widths: Vec<u16> = Vec::new();
    let mut used_width = 0usize;
    let mut visible_cols = Vec::new();

    for (idx, col_name) in res.columns.iter().enumerate().skip(col_offset) {
        let mut max_w = col_name.chars().count().max(4);
        for r in res.rows.iter().take(100) {
            if let Some(cell) = r.get(idx) {
                let w = cell.chars().count();
                if w > max_w {
                    max_w = w;
                }
            }
        }
        let col_w = max_w.min(32) + 2;
        if !visible_cols.is_empty() && used_width + col_w > inner_width {
            break;
        }
        used_width += col_w;
        widths.push(col_w as u16);
        visible_cols.push(idx);
    }

    let header_cells = visible_cols.iter().map(|&idx| {
        let name = &res.columns[idx];
        match app.result_sort {
            Some((sort_col, asc)) if sort_col == idx => {
                let arrow = if asc { " ▲" } else { " ▼" };
                Cell::from(format!("{name}{arrow}"))
            }
            _ => Cell::from(name.as_str()),
        }
    });
    let header = Row::new(header_cells).style(
        Style::default()
            .fg(COLOR_ACCENT)
            .add_modifier(Modifier::BOLD),
    );

    let sel_range = if !res.rows.is_empty() {
        let max_idx = res.rows.len() - 1;
        let cur = app.result_row.min(max_idx);
        app.result_sel_anchor.map(|a| {
            let a = a.min(max_idx);
            if a <= cur { (a, cur) } else { (cur, a) }
        })
    } else {
        None
    };

    let show_search = app.result_search_active || !app.result_search.is_empty();
    let search_lower = app.result_search.to_lowercase();

    let rows: Vec<Row> = res
        .rows
        .iter()
        .enumerate()
        .map(|(row_idx, r)| {
            let in_drag_sel = sel_range
                .map(|(s, e)| row_idx >= s && row_idx <= e)
                .unwrap_or(false);
            let is_search_match = !search_lower.is_empty()
                && r.iter()
                    .any(|cell| cell.to_lowercase().contains(&search_lower));
            let cells = visible_cols.iter().map(|&idx| {
                let val = r.get(idx).map(|s| s.as_str()).unwrap_or("");
                if val == "NULL" {
                    Cell::from("NULL").style(Style::default().fg(COLOR_MUTED))
                } else {
                    Cell::from(val)
                }
            });
            let row = Row::new(cells);
            if in_drag_sel {
                row.style(Style::default().fg(Color::White).bg(Color::Rgb(56, 92, 150)))
            } else if is_search_match {
                row.style(Style::default().fg(COLOR_ACCENT).bg(Color::Rgb(42, 46, 58)))
            } else {
                row
            }
        })
        .collect();

    let constraints: Vec<Constraint> = widths.into_iter().map(Constraint::Length).collect();
    let mut table_state = TableState::default();
    if !res.rows.is_empty() {
        table_state.select(Some(app.result_row.min(res.rows.len() - 1)));
    }

    let highlight_style = Style::default()
        .fg(Color::Black)
        .bg(if focused { COLOR_FOCUS } else { Color::Gray });

    let total_rows = res.rows.len();
    if show_search {
        let inner = block.inner(area);
        f.render_widget(block, area);
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);

        let search_line = Line::from(vec![
            Span::styled(" / ", Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD)),
            Span::styled(
                if app.result_search.is_empty() {
                    tr(lang, "검색어 입력...", "Type to search...")
                } else {
                    app.result_search.as_str()
                },
                Style::default().fg(if app.result_search.is_empty() {
                    COLOR_MUTED
                } else {
                    Color::White
                }),
            ),
            if app.result_search_active {
                Span::styled("_", Style::default().fg(COLOR_FOCUS))
            } else {
                Span::raw("")
            },
            Span::styled(
                tr(
                    lang,
                    "   [Enter] 확정  [n/N] 다음/이전  [Esc] 닫기",
                    "   [Enter] Confirm  [n/N] Next/Prev  [Esc] Clear",
                ),
                Style::default().fg(COLOR_MUTED),
            ),
        ]);
        f.render_widget(Paragraph::new(search_line), chunks[0]);

        let table = Table::new(rows, constraints)
            .header(header)
            .column_spacing(1)
            .row_highlight_style(highlight_style);
        f.render_stateful_widget(table, chunks[1], &mut table_state);
        draw_right_scrollbar(
            f,
            area,
            total_rows,
            chunks[1].height.saturating_sub(1) as usize,
            table_state.offset(),
            focused,
        );
    } else {
        let table = Table::new(rows, constraints)
            .header(header)
            .block(block)
            .column_spacing(1)
            .row_highlight_style(highlight_style);
        f.render_stateful_widget(table, area, &mut table_state);
        draw_right_scrollbar(
            f,
            area,
            total_rows,
            area.height.saturating_sub(3) as usize,
            table_state.offset(),
            focused,
        );
    }
    app.result_scroll_offset = table_state.offset();
}
