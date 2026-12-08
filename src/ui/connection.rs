// 시작 화면인 DB 연결 관리자(목록, 상세 정보, 초보자 안내)를 렌더링하는 모듈

use crate::app::App;
use crate::i18n::tr;
use crate::ui::{draw_right_scrollbar, COLOR_ACCENT, COLOR_FOCUS, COLOR_MUTED};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    let lang = app.settings.language;
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(area);

    let header = Paragraph::new(vec![Line::from(vec![
        Span::styled(
            " RDBClient ",
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(tr(
            lang,
            "  터미널 전용 멀티 DB 클라이언트 (PostgreSQL · MySQL · SQLite · Oracle Thin)",
            "  Terminal Multi-DB Client (PostgreSQL · MySQL · SQLite · Oracle Thin)",
        )),
    ])])
    .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(COLOR_ACCENT)));
    f.render_widget(header, outer[0]);

    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(outer[1]);

    draw_profile_list(f, app, body[0]);
    draw_profile_detail(f, app, body[1]);

    let status = Paragraph::new(format!(" {}", app.status_message))
        .style(Style::default().fg(Color::White).bg(Color::Rgb(30, 34, 42)));
    f.render_widget(status, outer[2]);

    let kb = &app.settings.keybindings;
    let shortcuts = Paragraph::new(match lang {
        crate::config::Language::Ko => format!(
            " [Enter] 접속  [n] 새 연결  [e] 수정  [d] 삭제  [t] 테스트  [s/{}] 설정  [?/{}] 도움말  [q] 종료 ",
            kb.settings.display(),
            kb.help.display()
        ),
        crate::config::Language::En => format!(
            " [Enter] Connect  [n] New  [e] Edit  [d] Delete  [t] Test  [s/{}] Settings  [?/{}] Help  [q] Quit ",
            kb.settings.display(),
            kb.help.display()
        ),
    })
    .style(Style::default().fg(Color::Black).bg(COLOR_ACCENT));
    f.render_widget(shortcuts, outer[3]);
}

fn draw_profile_list(f: &mut Frame, app: &App, area: Rect) {
    let lang = app.settings.language;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_FOCUS))
        .title(Span::styled(
            tr(lang, " 저장된 연결 프로파일 ", " Saved Connections "),
            Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD),
        ));

    if app.profiles.is_empty() {
        let empty_msg = Paragraph::new(tr(
            lang,
            "\n저장된 연결이 없습니다.\n\n[n] 키를 눌러 새 DB 연결을 추가하세요.\n\n예) SQLite 파일, PostgreSQL, MySQL, Oracle",
            "\nNo saved connections.\n\nPress [n] to add a new DB connection.\n\nSupports SQLite, PostgreSQL, MySQL, Oracle",
        ))
        .style(Style::default().fg(COLOR_MUTED))
        .wrap(Wrap { trim: false })
        .block(block);
        f.render_widget(empty_msg, area);
        return;
    }

    let items: Vec<ListItem> = app
        .profiles
        .iter()
        .map(|p| {
            let mut spans = vec![
                Span::styled(
                    format!("[{}] ", p.kind.short_tag()),
                    Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::raw(&p.name),
            ];
            if p.read_only {
                spans.push(Span::styled(
                    " [RO]",
                    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(app.selected_profile));
    let list = List::new(items)
        .block(block)
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_FOCUS)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    let total_profiles = app.profiles.len();
    f.render_stateful_widget(list, area, &mut state);
    draw_right_scrollbar(
        f,
        area,
        total_profiles,
        area.height.saturating_sub(2) as usize,
        state.offset(),
        true,
    );
}

fn draw_profile_detail(f: &mut Frame, app: &App, area: Rect) {
    let lang = app.settings.language;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_MUTED))
        .title(tr(lang, " 연결 상세 정보 ", " Connection Details "));

    let Some(p) = app.profiles.get(app.selected_profile) else {
        let sk = app.settings.keybindings.settings.display();
        let guide_text = match lang {
            crate::config::Language::Ko => format!(
                "\n초보자 안내\n\n\
                 • SQLite: 로컬 .db 파일 경로만 입력하면 바로 열 수 있습니다.\n\
                 • PostgreSQL / MySQL: 호스트, 포트, DB명, 계정 정보를 입력하세요.\n\
                 • Oracle: 별도의 Oracle Client 설치 없이 Thin 모드로 직접 접속합니다.\n\
                   (DB 필드에 Service Name 또는 SID를 입력하세요.)\n\n\
                 • [s] 또는 [{sk}]로 환경설정(언어/에디터 모드/단축키)을 변경할 수 있습니다."
            ),
            crate::config::Language::En => format!(
                "\nQuick Start Guide\n\n\
                 • SQLite: Enter the local .db file path to open immediately.\n\
                 • PostgreSQL / MySQL: Enter host, port, database, and credentials.\n\
                 • Oracle: Connects directly in Thin mode without Oracle Client.\n\
                   (Enter Service Name or SID in the Database field.)\n\n\
                 • Press [s] or [{sk}] to open Settings (Language / Editor Mode / Keybindings)."
            ),
        };
        let guide = Paragraph::new(guide_text)
            .wrap(Wrap { trim: false })
            .block(block);
        f.render_widget(guide, area);
        return;
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(tr(lang, "이름      : ", "Name      : "), Style::default().fg(COLOR_MUTED)),
            Span::styled(&p.name, Style::default().add_modifier(Modifier::BOLD)),
        ]),
        Line::from(vec![
            Span::styled(tr(lang, "DB 종류   : ", "DB Type   : "), Style::default().fg(COLOR_MUTED)),
            Span::raw(p.kind.label()),
        ]),
    ];

    if p.kind.is_file_based() {
        lines.push(Line::from(vec![
            Span::styled(tr(lang, "파일 경로 : ", "File Path : "), Style::default().fg(COLOR_MUTED)),
            Span::raw(&p.database),
        ]));
    } else {
        lines.push(Line::from(vec![
            Span::styled(tr(lang, "호스트    : ", "Host      : "), Style::default().fg(COLOR_MUTED)),
            Span::raw(format!("{}:{}", p.host, p.port)),
        ]));
        lines.push(Line::from(vec![
            Span::styled(tr(lang, "DB/서비스 : ", "DB/Service: "), Style::default().fg(COLOR_MUTED)),
            Span::raw(&p.database),
        ]));
        lines.push(Line::from(vec![
            Span::styled(tr(lang, "사용자    : ", "Username  : "), Style::default().fg(COLOR_MUTED)),
            Span::raw(&p.username),
        ]));
        lines.push(Line::from(vec![
            Span::styled(tr(lang, "암호 저장 : ", "Save Pass : "), Style::default().fg(COLOR_MUTED)),
            Span::raw(if p.save_password {
                tr(lang, "예", "Yes")
            } else {
                tr(lang, "아니오", "No")
            }),
        ]));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(
            lang,
            "• [Enter]를 누르면 DB에 접속하고 테이블 탐색 화면으로 이동합니다.",
            "• Press [Enter] to connect and open the workspace.",
        ),
        Style::default().fg(Color::Green),
    )));
    lines.push(Line::from(Span::styled(
        tr(
            lang,
            "• [t]를 누르면 접속 가능 여부만 먼저 테스트할 수 있습니다.",
            "• Press [t] to test the connection first.",
        ),
        Style::default().fg(COLOR_ACCENT),
    )));

    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(block);
    f.render_widget(p, area);
}
