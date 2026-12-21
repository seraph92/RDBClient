// TUI 전체 화면 렌더링, 공통 색상 테마, 중앙 팝업 영역 계산 및 하단 단축키 바를 담당하는 모듈

pub mod connection;
pub mod editor;
pub mod explorer;
pub mod modals;
pub mod results;

use crate::app::{App, FocusPane, MainTab, ModalState, Screen};
use crate::i18n::tr;
use ratatui::layout::{Constraint, Direction, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
};
use ratatui::Frame;

pub const COLOR_ACCENT: Color = Color::Cyan;
pub const COLOR_FOCUS: Color = Color::Yellow;
pub const COLOR_MUTED: Color = Color::DarkGray;
pub const COLOR_OK: Color = Color::Green;
pub const COLOR_ERR: Color = Color::Red;

pub fn draw_right_scrollbar(
    f: &mut Frame,
    border_area: Rect,
    total: usize,
    viewport: usize,
    position: usize,
    focused: bool,
) {
    if total <= viewport || viewport == 0 || border_area.height < 3 || border_area.width < 2 {
        return;
    }
    let track_area = border_area.inner(Margin {
        vertical: 1,
        horizontal: 0,
    });
    let max_pos = total.saturating_sub(viewport);
    let mut state = ScrollbarState::new(max_pos + 1)
        .viewport_content_length(viewport)
        .position(position.min(max_pos));
    let thumb_color = if focused { COLOR_FOCUS } else { COLOR_ACCENT };
    let track_color = if focused { COLOR_FOCUS } else { COLOR_MUTED };
    let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(Some("│"))
        .thumb_symbol("█")
        .track_style(Style::default().fg(track_color))
        .thumb_style(Style::default().fg(thumb_color));
    f.render_stateful_widget(sb, track_area, &mut state);
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    match app.screen {
        Screen::Connections => connection::draw(f, app, area),
        Screen::Workspace => draw_workspace(f, app, area),
    }

    if !matches!(app.modal, ModalState::None) {
        modals::draw(f, app, area);
    }
}

fn draw_workspace(f: &mut Frame, app: &mut App, area: Rect) {
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // 상단 헤더
            Constraint::Min(10),   // 메인 3분할 영역
            Constraint::Length(1), // 상태 메시지
            Constraint::Length(1), // 하단 단축키 안내 바
        ])
        .split(area);

    draw_top_bar(f, app, outer[0]);

    let exp_pct = app.explorer_width_pct.clamp(12, 60);
    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(exp_pct),
            Constraint::Percentage(100 - exp_pct),
        ])
        .split(outer[1]);

    app.layout_rects.workspace_body = outer[1];
    app.layout_rects.explorer = body[0];
    app.layout_rects.right_panel = body[1];
    explorer::draw(f, app, body[0]);

    let ed_pct = app.editor_height_pct.clamp(15, 85);
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(ed_pct),
            Constraint::Percentage(100 - ed_pct),
        ])
        .split(body[1]);

    app.layout_rects.main_panel = right[0];
    app.layout_rects.results = right[1];
    editor::draw(f, app, right[0]);
    results::draw(f, app, right[1]);

    draw_status_line(f, app, outer[2]);
    draw_shortcut_bar(f, app, outer[3]);
}

fn draw_top_bar(f: &mut Frame, app: &App, area: Rect) {
    let lang = app.settings.language;
    let conn_label = if let Some(p) = &app.active_profile {
        format!("[{}] {}", p.kind.short_tag(), p.name)
    } else {
        tr(lang, "연결 없음", "No Connection").to_string()
    };
    let busy_tag = if app.is_busy {
        tr(
            lang,
            "  (작업 중... Esc/Ctrl+C 취소)",
            "  (Working... Esc/Ctrl+C cancel)",
        )
    } else {
        ""
    };
    let env_badge = app
        .active_profile
        .as_ref()
        .and_then(|p| p.env_tag.badge())
        .map(|b| {
            let bg = match b {
                "PROD" => Color::Red,
                "STG" => Color::Yellow,
                _ => Color::Green,
            };
            let fg = if b == "PROD" { Color::White } else { Color::Black };
            Span::styled(
                format!(" [{b}] "),
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD),
            )
        });
    let is_ro = app
        .active_profile
        .as_ref()
        .map(|p| p.read_only)
        .unwrap_or(false);
    let tx_badge = if is_ro {
        Span::styled(
            " [READ-ONLY] ",
            Style::default()
                .fg(Color::White)
                .bg(Color::Red)
                .add_modifier(Modifier::BOLD),
        )
    } else if app.auto_commit {
        Span::styled(" [AC:ON] ", Style::default().fg(Color::Green))
    } else {
        Span::styled(
            " [AC:OFF] ",
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_FOCUS)
                .add_modifier(Modifier::BOLD),
        )
    };
    let line = Line::from(vec![
        Span::styled(
            " RDBClient ",
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(conn_label, Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
        env_badge.unwrap_or_else(|| Span::raw("")),
        tx_badge,
        Span::styled(busy_tag, Style::default().fg(COLOR_FOCUS)),
        Span::raw("   "),
        Span::styled(
            format!("{}: {}", tr(lang, "에디터", "Editor"), app.editor().mode_badge()),
            Style::default().fg(Color::LightGreen),
        ),
        if !app.mouse_capture {
            Span::styled(
                tr(lang, "  [터미널마우스:F12]", "  [TermMouse:F12]"),
                Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::raw("")
        },
        Span::raw("   "),
        Span::styled(
            {
                let kb = &app.settings.keybindings;
                match lang {
                    crate::config::Language::Ko => format!(
                        "[{}] 설정  [{}] SQL도움말  [{}] 단축키",
                        kb.settings.display(),
                        kb.sql_help.display(),
                        kb.help.display()
                    ),
                    crate::config::Language::En => format!(
                        "[{}] Settings  [{}] SQL Help  [{}] Keys",
                        kb.settings.display(),
                        kb.sql_help.display(),
                        kb.help.display()
                    ),
                }
            },
            Style::default().fg(COLOR_MUTED),
        ),
    ]);
    f.render_widget(Paragraph::new(line), area);
}

fn draw_status_line(f: &mut Frame, app: &App, area: Rect) {
    if let Some((prefix, buf)) = &app.vim_cmdline {
        let line = Line::from(vec![
            Span::styled(
                format!(" {prefix}"),
                Style::default()
                    .fg(COLOR_FOCUS)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                buf.as_str(),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("_", Style::default().fg(COLOR_FOCUS)),
        ]);
        f.render_widget(
            Paragraph::new(line).style(Style::default().bg(Color::Rgb(30, 34, 42))),
            area,
        );
        return;
    }
    let style = Style::default().fg(Color::White).bg(Color::Rgb(30, 34, 42));
    f.render_widget(
        Paragraph::new(format!(" {}", app.status_message)).style(style),
        area,
    );
}

fn draw_shortcut_bar(f: &mut Frame, app: &App, area: Rect) {
    let lang = app.settings.language;
    let kb = &app.settings.keybindings;
    let hints = match app.focus {
        FocusPane::Explorer => match lang {
            crate::config::Language::Ko => format!(
                " [↑/↓] 이동  [Enter] 펼치기/구조  [p] 미리보기  [r] 새로고침  [Tab] 다음패널  [{}] 설정  [{}] 연결목록 ",
                kb.settings.display(),
                kb.connections.display()
            ),
            crate::config::Language::En => format!(
                " [↑/↓] Move  [Enter] Expand/Describe  [p] Preview  [r] Refresh  [Tab] NextPane  [{}] Settings  [{}] Connections ",
                kb.settings.display(),
                kb.connections.display()
            ),
        },
        FocusPane::MainPanel => match app.main_tab {
            MainTab::Editor => match lang {
                crate::config::Language::Ko => format!(
                    " [{}] 전체실행  [{}] 현재줄  [{}] 포맷  [{}] VIM/TEXT  [{}] 저장  [{}] 불러오기 ",
                    kb.run_all.display(),
                    kb.run_line.display(),
                    kb.format_sql.display(),
                    kb.toggle_editor_mode.display(),
                    kb.save_query.display(),
                    kb.load_query.display()
                ),
                crate::config::Language::En => format!(
                    " [{}] RunAll  [{}] RunLine  [{}] Format  [{}] VIM/TEXT  [{}] Save  [{}] Open ",
                    kb.run_all.display(),
                    kb.run_line.display(),
                    kb.format_sql.display(),
                    kb.toggle_editor_mode.display(),
                    kb.save_query.display(),
                    kb.load_query.display()
                ),
            },
            MainTab::Structure => match lang {
                crate::config::Language::Ko => format!(
                    " [↑/↓] 스크롤  [x/d] DDL 내보내기  [{}] SQL에디터  [Tab] 다음패널  [{}] 설정  [{}] 도움말 ",
                    kb.toggle_main_tab.display(),
                    kb.settings.display(),
                    kb.help.display()
                ),
                crate::config::Language::En => format!(
                    " [↑/↓] Scroll  [x/d] Export DDL  [{}] SQL Editor  [Tab] NextPane  [{}] Settings  [{}] Help ",
                    kb.toggle_main_tab.display(),
                    kb.settings.display(),
                    kb.help.display()
                ),
            },
        },
        FocusPane::Results => match lang {
            crate::config::Language::Ko => format!(
                " [↑/↓] 행 이동  [y/{}/드래그] 복사  [[ / ]] 이전·다음페이지  [←/→] 컬럼 스크롤  [x] 내보내기 ",
                kb.copy_selection.display()
            ),
            crate::config::Language::En => format!(
                " [↑/↓] Row  [y/{}/Drag] Copy  [[ / ]] Prev/NextPage  [←/→] ColScroll  [x] Export ",
                kb.copy_selection.display()
            ),
        },
    };
    let bar = Paragraph::new(hints).style(Style::default().fg(Color::Black).bg(COLOR_ACCENT));
    f.render_widget(bar, area);
}

pub fn panel_block<'a>(title: &'a str, focused: bool) -> Block<'a> {
    let border_style = if focused {
        Style::default().fg(COLOR_FOCUS)
    } else {
        Style::default().fg(COLOR_MUTED)
    };
    let title_style = if focused {
        Style::default()
            .fg(COLOR_FOCUS)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(title, title_style))
}

pub fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}
