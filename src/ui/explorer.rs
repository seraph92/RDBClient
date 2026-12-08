// 좌측 패널의 스키마 및 테이블/뷰 트리 탐색기를 렌더링하는 모듈

use crate::app::{App, ExplorerItem, FocusPane};
use crate::i18n::tr;
use crate::ui::{draw_right_scrollbar, panel_block, COLOR_ACCENT, COLOR_FOCUS, COLOR_MUTED};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};
use ratatui::Frame;

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    let focused = app.focus == FocusPane::Explorer;
    let lang = app.settings.language;
    let block = panel_block(tr(lang, " 탐색기 (1) ", " Explorer (1) "), focused);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let show_filter = app.explorer_filter_active || !app.explorer_filter.is_empty();
    let list_area = if show_filter && inner.height > 2 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);

        let filter_style = if app.explorer_filter_active {
            Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(COLOR_ACCENT)
        };
        let bar = Paragraph::new(Line::from(vec![
            Span::styled(tr(lang, " 필터 /: ", " Filter /: "), filter_style),
            Span::raw(&app.explorer_filter),
            Span::styled(
                if app.explorer_filter_active { "_" } else { "" },
                Style::default().fg(COLOR_FOCUS),
            ),
        ]));
        f.render_widget(bar, chunks[0]);
        chunks[1]
    } else {
        inner
    };

    let items: Vec<ListItem> = app
        .explorer_items
        .iter()
        .map(|item| match item {
            ExplorerItem::Schema { name, expanded } => {
                let arrow = if *expanded { "▼ " } else { "▶ " };
                ListItem::new(Line::from(vec![
                    Span::styled(arrow, Style::default().fg(COLOR_ACCENT)),
                    Span::styled(name, Style::default().add_modifier(Modifier::BOLD)),
                ]))
            }
            ExplorerItem::Table { summary, .. } => {
                let icon = if summary.table_type == "VIEW" {
                    "  [V] "
                } else {
                    "  [T] "
                };
                ListItem::new(Line::from(vec![
                    Span::styled(icon, Style::default().fg(COLOR_MUTED)),
                    Span::raw(&summary.name),
                ]))
            }
        })
        .collect();

    let mut state = ListState::default();
    if !app.explorer_items.is_empty() {
        state.select(Some(app.explorer_selected));
    }

    let list = List::new(items).highlight_style(
        Style::default()
            .fg(Color::Black)
            .bg(if focused { COLOR_FOCUS } else { Color::Gray })
            .add_modifier(Modifier::BOLD),
    );
    let total_items = app.explorer_items.len();
    f.render_stateful_widget(list, list_area, &mut state);
    draw_right_scrollbar(
        f,
        area,
        total_items,
        list_area.height as usize,
        state.offset(),
        focused,
    );
}
