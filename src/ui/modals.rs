// 도움말, 연결 생성/수정 폼, 쿼리 히스토리, 내보내기, 경고/알림 모달 팝업을 렌더링하는 모듈

use crate::app::{
    App, ConnectionFormState, ExportFormat, FilePickerState, ModalState, SavePathPickerState,
};
use crate::config::KeyAction;
use crate::i18n::tr;
use crate::sql_help::search_sql_help;
use crate::ui::{
    centered_rect, draw_right_scrollbar, COLOR_ACCENT, COLOR_ERR, COLOR_FOCUS, COLOR_MUTED,
    COLOR_OK,
};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    match &app.modal {
        ModalState::None => {}
        ModalState::Help => draw_help(f, app, area),
        ModalState::SqlHelp {
            query,
            selected,
            all_dbs,
        } => draw_sql_help(f, app, query, *selected, *all_dbs, area),
        ModalState::Settings {
            active_field,
            capturing_key,
        } => draw_settings(f, app, *active_field, *capturing_key, area),
        ModalState::ConnectionForm(form) => {
            draw_connection_form(f, form, app.settings.language, area)
        }
        ModalState::FilePicker(picker) => draw_file_picker(f, picker, app.settings.language, area),
        ModalState::SavePathPicker(picker) => {
            draw_save_path_picker(f, picker, app.settings.language, area)
        }
        ModalState::History {
            selected,
            filter,
            filter_active,
        } => draw_history(f, app, *selected, filter, *filter_active, area),
        ModalState::SaveQuery {
            name,
            to_file,
            path,
        } => draw_save_query(f, name, *to_file, path, app.settings.language, area),
        ModalState::SaveSqlFile { path, .. } => {
            draw_save_sql_file(f, path, app.settings.language, area)
        }
        ModalState::SavedQueries { selected } => draw_saved_queries(f, app, *selected, area),
        ModalState::Export { path, format } => {
            draw_export(f, path, *format, app.settings.language, area)
        }
        ModalState::ConfirmDestructive { sql, reason } => {
            draw_confirm(f, sql, reason, app.settings.language, area)
        }
        ModalState::UpdatePrompt {
            version,
            asset_name,
            ..
        } => draw_update_prompt(f, version, asset_name, app.settings.language, area),
        ModalState::RowDetail { row_index, scroll } => {
            draw_row_detail(f, app, *row_index, *scroll, area)
        }
        ModalState::Message {
            title,
            body,
            is_error,
        } => draw_message(f, title, body, *is_error, app.settings.language, area),
    }
}

fn draw_settings(
    f: &mut Frame,
    app: &App,
    active_field: usize,
    capturing_key: bool,
    area: Rect,
) {
    let popup = centered_rect(74, 80, area);
    f.render_widget(Clear, popup);
    let lang = app.settings.language;

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_FOCUS))
        .title(Span::styled(
            tr(lang, " 환경설정 및 단축키 (Settings) ", " Settings & Keybindings "),
            Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(inner);

    let hint_text = if capturing_key {
        tr(
            lang,
            "▶ 원하는 단축키를 누르세요 (예: Alt+T, F2, Ctrl+B) · [Esc] 취소",
            "▶ Press the new key combination (e.g. Alt+T, F2, Ctrl+B) · [Esc] Cancel",
        )
    } else {
        tr(
            lang,
            "↑/↓ 이동 · ←/→ 값 변경 · [Enter/Space] 단축키 변경 · [Del] 기본값 복원 · [Esc] 닫기",
            "↑/↓ Move · ←/→ Change · [Enter/Space] Rebind key · [Del] Reset key · [Esc] Close",
        )
    };
    let hint_style = if capturing_key {
        Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(COLOR_MUTED)
    };
    f.render_widget(Paragraph::new(Line::from(Span::styled(hint_text, hint_style))), chunks[0]);

    let mut rows: Vec<(Option<usize>, Line)> = vec![
        (
            Some(0),
            form_line(
                0,
                active_field,
                tr(lang, "언어 (Language)", "Language"),
                &format!("< {} >", app.settings.language.label()),
            ),
        ),
        (
            Some(1),
            form_line(
                1,
                active_field,
                tr(lang, "SQL 에디터 모드", "SQL Editor Mode"),
                &format!("< {} >", app.settings.editor_mode.label()),
            ),
        ),
        (
            Some(2),
            form_line(
                2,
                active_field,
                tr(lang, "페이지 크기 (행)", "Page Size (rows)"),
                &format!("< {} >", app.settings.preview_limit),
            ),
        ),
        (
            Some(3),
            form_line(
                3,
                active_field,
                tr(lang, "단축키 프리셋", "Keymap Preset"),
                &format!("< {} >", app.settings.keymap_preset.label(lang)),
            ),
        ),
        (
            Some(4),
            form_line(
                4,
                active_field,
                tr(lang, "자동완성 Enter 수락", "Autocomplete Accept on Enter"),
                if app.settings.autocomplete_enter {
                    tr(lang, "< 사용 (Tab / Enter) >", "< Enabled (Tab / Enter) >")
                } else {
                    tr(lang, "< 미사용 (Tab만 사용, Enter는 줄바꿈) >", "< Disabled (Tab only, Enter=newline) >")
                },
            ),
        ),
        (None, Line::from("")),
        (
            None,
            Line::from(Span::styled(
                tr(
                    lang,
                    "── 단축키 세부 설정 (Enter/Space: 키 변경, Del: 기본값 복원) ──",
                    "── Keybindings (Enter/Space: Rebind, Del: Reset to preset) ──",
                ),
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
        ),
    ];

    for (idx, &action) in KeyAction::ALL.iter().enumerate() {
        let field_idx = 5 + idx;
        let val = if capturing_key && active_field == field_idx {
            tr(lang, "[ 새 키 입력 대기중... ]", "[ Press new key... ]").to_string()
        } else {
            format!("[ {} ]", app.settings.keybindings.get(action).display())
        };
        rows.push((
            Some(field_idx),
            form_line(field_idx, active_field, action.label(lang), &val),
        ));
    }

    let reset_field = 5 + KeyAction::ALL.len();
    let ic_field = reset_field + 1;
    let hls_field = reset_field + 2;
    rows.push((None, Line::from("")));
    rows.push((
        Some(reset_field),
        form_line(
            reset_field,
            active_field,
            tr(lang, "단축키 초기화", "Reset Keybindings"),
            tr(lang, "[ 모든 단축키를 기본값으로 복원 ]", "[ Restore all to defaults ]"),
        ),
    ));
    rows.push((
        Some(ic_field),
        form_line(
            ic_field,
            active_field,
            tr(lang, "VIM 대소문자 무시 (ic)", "VIM Ignore Case (ic)"),
            if app.settings.vim_ignore_case {
                tr(lang, "< 사용 (:set ic) >", "< Enabled (:set ic) >")
            } else {
                tr(lang, "< 미사용 (:set noic) >", "< Disabled (:set noic) >")
            },
        ),
    ));
    rows.push((
        Some(hls_field),
        form_line(
            hls_field,
            active_field,
            tr(lang, "VIM 검색 강조 (hls)", "VIM Highlight Search (hls)"),
            if app.settings.vim_hlsearch {
                tr(lang, "< 사용 (:set hls) >", "< Enabled (:set hls) >")
            } else {
                tr(lang, "< 미사용 (:set nohls) >", "< Disabled (:set nohls) >")
            },
        ),
    ));

    let active_row_idx = rows
        .iter()
        .position(|(fid, _)| *fid == Some(active_field))
        .unwrap_or(0);
    let visible_height = chunks[1].height as usize;
    let scroll_offset = if visible_height == 0 {
        0
    } else if active_row_idx >= visible_height {
        active_row_idx + 1 - visible_height
    } else {
        0
    };

    let total_rows = rows.len();
    let visible_lines: Vec<Line> = rows
        .into_iter()
        .skip(scroll_offset)
        .take(visible_height.max(1))
        .map(|(_, line)| line)
        .collect();

    f.render_widget(Paragraph::new(visible_lines), chunks[1]);
    draw_right_scrollbar(f, popup, total_rows, visible_height, scroll_offset, true);

    let footer = Paragraph::new(Line::from(Span::styled(
        tr(
            lang,
            "변경 사항은 settings.toml에 즉시 저장됩니다.",
            "Changes are saved immediately to settings.toml.",
        ),
        Style::default().fg(COLOR_OK),
    )));
    f.render_widget(footer, chunks[2]);
}

fn draw_help(f: &mut Frame, app: &App, area: Rect) {
    let popup = centered_rect(82, 88, area);
    f.render_widget(Clear, popup);
    let lang = app.settings.language;
    let kb = &app.settings.keybindings;

    let lines = if matches!(lang, crate::config::Language::En) {
        vec![
            Line::from(Span::styled(
                "RDBClient Shortcuts & User Guide",
                Style::default()
                    .fg(COLOR_FOCUS)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "[1] Global & Pane Navigation",
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from(format!(
                "  • Tab / Shift+Tab : Cycle panes   • {}/{}/{} (or 1/2/3) : Jump to pane",
                kb.focus_explorer.display(),
                kb.focus_main.display(),
                kb.focus_results.display()
            )),
            Line::from(format!(
                "  • {} (F10/s) : Settings & Keybindings   • {} (F1/?) : Help   • {} (Tab here) : SQL Help",
                kb.settings.display(),
                kb.help.display(),
                kb.sql_help.display()
            )),
            Line::from(format!(
                "  • {} (F9/c) : Connections   • F12 : Toggle Terminal Mouse (native Copy)   • {} (or q) : Quit",
                kb.connections.display(),
                kb.quit.display()
            )),
            Line::from(Span::styled(
                "[2] Explorer (1)",
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from("  • ↑/↓ (j/k) : Navigate   • Enter/→ : Expand schema / Describe table"),
            Line::from("  • p (F4) : Preview rows   • r : Refresh   • / : Filter tables   • i/u : INSERT/UPDATE template"),
            Line::from(Span::styled(
                "[3] SQL Editor & Table Structure (2)",
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from(format!(
                "  • {} (F5) : Run All   • {} (F6) : Run Line   • {} : Explain Plan (EXPLAIN)",
                kb.run_all.display(),
                kb.run_line.display(),
                kb.explain_query.display()
            )),
            Line::from(format!(
                "  • {} : Auto-Commit ON/OFF   • {} : COMMIT   • {} : ROLLBACK",
                kb.toggle_auto_commit.display(),
                kb.commit_tx.display(),
                kb.rollback_tx.display()
            )),
            Line::from(format!(
                "  • {} : Autocomplete   • {} (= in Visual) : Format SQL   • {} (F3) : VIM/TEXT",
                kb.autocomplete.display(),
                kb.format_sql.display(),
                kb.toggle_editor_mode.display()
            )),
            Line::from(format!(
                "  • {} (F2) : Editor/Structure (x/d in Structure: Export DDL)   • {} : History   • {} : Clear",
                kb.toggle_main_tab.display(),
                kb.history.display(),
                kb.clear_editor.display()
            )),
            Line::from(format!(
                "  • {} : Save query   • {} : Saved queries ([o] Open .sql, [s] Save .sql, [d] Delete)",
                kb.save_query.display(),
                kb.load_query.display()
            )),
            Line::from(format!(
                "  • Tabs: {} New  {} / {} Prev/Next  {} Close",
                kb.new_tab.display(),
                kb.prev_tab.display(),
                kb.next_tab.display(),
                kb.close_tab.display()
            )),
            Line::from("  • VIM : h/j/k/l, w/e/b, 0/^/$, gg/G, v/V(Visual), /search(n/N), :w :e :q! :fmt, dt; ct; diw ciw u"),
            Line::from(Span::styled(
                "[4] Results Grid (3)",
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from(format!(
                "  • ↑/↓ : Move row   • Enter : Row detail popup   • / : Search (n/N next/prev, Esc clear)"
            )),
            Line::from(format!(
                "  • [ / ] (p/n) : Prev/Next page   • ←/→ : Col scroll   • s : Sort   • y/Y/{}/Drag : Copy   • x : Export",
                kb.copy_selection.display()
            )),
            Line::from(Span::styled("Close: [Esc] or [Enter]", Style::default().fg(COLOR_MUTED))),
        ]
    } else {
        vec![
            Line::from(Span::styled(
                "RDBClient 단축키 및 사용 가이드",
                Style::default()
                    .fg(COLOR_FOCUS)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "[1] 공통 / 패널 이동 (브라우저 · Antigravity · SSH 호환)",
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from(format!(
                "  • Tab / Shift+Tab : 패널 순환   • {}/{}/{} (또는 1/2/3) : 패널 바로 이동",
                kb.focus_explorer.display(),
                kb.focus_main.display(),
                kb.focus_results.display()
            )),
            Line::from(format!(
                "  • {} (F10/연결화면 s) : 환경설정·단축키   • {} (F1/?) : 도움말   • {} (창 내 Tab) : SQL 문법 도움말",
                kb.settings.display(),
                kb.help.display(),
                kb.sql_help.display()
            )),
            Line::from(format!(
                "  • {} (F9/c) : 연결 관리자   • F12 : 터미널 마우스 전환(드래그 복사)   • {} (q) : 종료",
                kb.connections.display(),
                kb.quit.display()
            )),
            Line::from(Span::styled(
                "[2] 좌측 탐색기 (1)",
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from("  • ↑/↓ (j/k) : 이동   • Enter/→ : 스키마 펼치기·테이블 구조 조회"),
            Line::from("  • p (F4) : 데이터 미리보기   • r : 새로고침   • / : 테이블 필터   • i/u : INSERT/UPDATE 템플릿"),
            Line::from(Span::styled(
                "[3] SQL 에디터 & 테이블 구조 (2)",
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from(format!(
                "  • {} (F5) : 전체 실행   • {} (F6) : 현재 줄 실행   • {} : 실행 계획(EXPLAIN)",
                kb.run_all.display(),
                kb.run_line.display(),
                kb.explain_query.display()
            )),
            Line::from(format!(
                "  • {} : Auto-Commit ON/OFF   • {} : COMMIT   • {} : ROLLBACK",
                kb.toggle_auto_commit.display(),
                kb.commit_tx.display(),
                kb.rollback_tx.display()
            )),
            Line::from(format!(
                "  • {} : 자동완성   • {} (Visual =) : SQL 포맷   • {} (F3) : VIM ↔ TEXT 전환",
                kb.autocomplete.display(),
                kb.format_sql.display(),
                kb.toggle_editor_mode.display()
            )),
            Line::from(format!(
                "  • {} (F2) : 에디터↔구조 탭 (구조 탭 x/d : DDL 내보내기)   • {} : 히스토리   • {} : 비우기",
                kb.toggle_main_tab.display(),
                kb.history.display(),
                kb.clear_editor.display()
            )),
            Line::from(format!(
                "  • {} : 쿼리 저장   • {} : 저장된 쿼리 ([o] .sql 열기, [s] .sql 저장, [d] 삭제)",
                kb.save_query.display(),
                kb.load_query.display()
            )),
            Line::from(format!(
                "  • 탭: {} 새 탭  {} / {} 이전·다음 탭  {} 탭 닫기",
                kb.new_tab.display(),
                kb.prev_tab.display(),
                kb.next_tab.display(),
                kb.close_tab.display()
            )),
            Line::from("  • VIM : h/j/k/l, w/e/b, 0/^/$, gg/G, v/V(d/c/y/=), /검색(n/N), :w :e :q! :fmt, dt; ct; diw u"),
            Line::from(Span::styled(
                "[4] 실행 결과 그리드 (3)",
                Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from("  • ↑/↓ : 행 이동   • Enter : 행 상세 보기(JSON 포맷)   • / : 결과 검색 (n/N 다음·이전, Esc 해제)"),
            Line::from(format!(
                "  • [ / ] (p/n) : 이전·다음 페이지   • ←/→ : 컬럼 스크롤   • s : 정렬   • y/Y/{}/드래그 : 복사   • x : 내보내기",
                kb.copy_selection.display()
            )),
            Line::from(Span::styled(
                "닫기: [Esc] 또는 [Enter]",
                Style::default().fg(COLOR_MUTED),
            )),
        ]
    };

    let p = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(COLOR_ACCENT))
                .title(tr(lang, " 도움말 ", " Help ")),
        );
    f.render_widget(p, popup);
}

fn draw_connection_form(
    f: &mut Frame,
    form: &ConnectionFormState,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(70, 84, area);
    f.render_widget(Clear, popup);

    let title = if form.editing_index.is_some() {
        tr(lang, " 연결 정보 수정 ", " Edit Connection ")
    } else {
        tr(lang, " 새 DB 연결 추가 ", " New Connection ")
    };

    let mut lines = vec![
        Line::from(Span::styled(
            tr(
                lang,
                "↑/↓ 또는 Tab으로 항목 이동, [Enter]로 저장, [Esc]로 취소",
                "↑/↓ or Tab to move, [Enter] to save, [Esc] to cancel",
            ),
            Style::default().fg(COLOR_MUTED),
        )),
        Line::from(""),
        form_line(
            0,
            form.active_field,
            tr(lang, "DB 종류 (←/→ 선택)", "DB Type (←/→)"),
            &format!("< {} >", form.profile.kind.label()),
        ),
        form_line(
            1,
            form.active_field,
            tr(lang, "연결 이름", "Name"),
            &form.profile.name,
        ),
    ];

    let ro_label = if form.profile.read_only {
        tr(lang, "[V] 예 (SELECT만 허용)", "[V] Yes (SELECT only)")
    } else {
        tr(lang, "[ ] 아니오", "[ ] No")
    };

    if form.profile.kind.is_file_based() {
        lines.push(form_line(
            2,
            form.active_field,
            tr(lang, "SQLite 파일 경로", "SQLite File Path"),
            &form.profile.database,
        ));
        lines.push(form_line(
            3,
            form.active_field,
            tr(lang, "읽기 전용 (←/→)", "Read-Only (←/→)"),
            ro_label,
        ));
        lines.push(form_line(
            4,
            form.active_field,
            tr(lang, "환경 태그 (←/→)", "Env Tag (←/→)"),
            form.profile.env_tag.label(lang),
        ));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "  💡 [Alt+O] 또는 [F4]를 눌러 파일 선택 창(File Open Dialog)을 열 수 있습니다.",
                "  💡 Press [Alt+O] or [F4] to open the File Open Dialog.",
            ),
            Style::default().fg(COLOR_ACCENT),
        )));
    } else {
        let db_label = if matches!(form.profile.kind, crate::config::DatabaseKind::Oracle) {
            tr(lang, "서비스명 / SID", "Service Name / SID")
        } else {
            tr(lang, "데이터베이스명", "Database")
        };
        let masked_pw = "*".repeat(form.profile.password.chars().count());
        let save_pw_label = if form.profile.save_password {
            tr(lang, "[V] 예 (파일 권한 0600 저장)", "[V] Yes (mode 0600)")
        } else {
            tr(lang, "[ ] 아니오", "[ ] No")
        };

        lines.push(form_line(
            2,
            form.active_field,
            tr(lang, "호스트", "Host"),
            &form.profile.host,
        ));
        lines.push(form_line(
            3,
            form.active_field,
            tr(lang, "포트", "Port"),
            &form.port_buf,
        ));
        lines.push(form_line(4, form.active_field, db_label, &form.profile.database));
        lines.push(form_line(
            5,
            form.active_field,
            tr(lang, "사용자명", "Username"),
            &form.profile.username,
        ));
        lines.push(form_line(
            6,
            form.active_field,
            tr(lang, "비밀번호", "Password"),
            &masked_pw,
        ));
        lines.push(form_line(
            7,
            form.active_field,
            tr(lang, "비밀번호 저장 (←/→)", "Save Password (←/→)"),
            save_pw_label,
        ));
        lines.push(form_line(
            8,
            form.active_field,
            tr(lang, "읽기 전용 (←/→)", "Read-Only (←/→)"),
            ro_label,
        ));
        let ssh_label = if form.profile.ssh_enabled {
            tr(lang, "[V] 사용 (ssh -N -L)", "[V] Enabled (ssh -N -L)")
        } else {
            tr(lang, "[ ] 사용 안 함", "[ ] Disabled")
        };
        lines.push(form_line(
            9,
            form.active_field,
            tr(lang, "SSH 터널링 (←/→)", "SSH Tunnel (←/→)"),
            ssh_label,
        ));
        lines.push(form_line(
            10,
            form.active_field,
            tr(lang, "SSH 호스트", "SSH Host"),
            &form.profile.ssh_host,
        ));
        lines.push(form_line(
            11,
            form.active_field,
            tr(lang, "SSH 포트", "SSH Port"),
            &form.ssh_port_buf,
        ));
        lines.push(form_line(
            12,
            form.active_field,
            tr(lang, "SSH 사용자", "SSH User"),
            &form.profile.ssh_user,
        ));
        lines.push(form_line(
            13,
            form.active_field,
            tr(lang, "SSH 키 경로(선택)", "SSH Key Path (opt)"),
            &form.profile.ssh_key_path,
        ));
        lines.push(form_line(
            14,
            form.active_field,
            tr(lang, "환경 태그 (←/→)", "Env Tag (←/→)"),
            form.profile.env_tag.label(lang),
        ));
    }

    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(COLOR_FOCUS))
            .title(Span::styled(
                title,
                Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(p, popup);
}

fn form_line<'a>(idx: usize, active: usize, label: &'a str, value: &str) -> Line<'a> {
    let is_active = idx == active;
    let marker = if is_active { "▶ " } else { "  " };
    let label_style = if is_active {
        Style::default()
            .fg(COLOR_FOCUS)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(COLOR_MUTED)
    };
    let val_style = if is_active {
        Style::default().fg(Color::White).bg(Color::Rgb(45, 50, 62))
    } else {
        Style::default().fg(Color::White)
    };
    Line::from(vec![
        Span::styled(format!("{}{:<22}: ", marker, label), label_style),
        Span::styled(format!(" {} ", value), val_style),
    ])
}

fn draw_history(
    f: &mut Frame,
    app: &App,
    selected: usize,
    filter: &str,
    filter_active: bool,
    area: Rect,
) {
    let popup = centered_rect(72, 65, area);
    f.render_widget(Clear, popup);
    let lang = app.settings.language;

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_ACCENT))
        .title(tr(
            lang,
            " 최근 실행 쿼리 히스토리 ([Enter] 불러오기, [/] 검색, [Esc] 닫기) ",
            " Query History ([Enter] Load, [/] Search, [Esc] Close) ",
        ));

    if app.history.is_empty() {
        let p = Paragraph::new(tr(
            lang,
            "\n실행한 쿼리 기록이 아직 없습니다.",
            "\nNo query history yet.",
        ))
        .style(Style::default().fg(COLOR_MUTED))
        .block(block);
        f.render_widget(p, popup);
        return;
    }

    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let show_search = filter_active || !filter.is_empty();
    let list_area = if show_search {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);
        let search_line = Line::from(vec![
            Span::styled(" / ", Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD)),
            Span::styled(
                if filter.is_empty() {
                    tr(lang, "검색어 입력...", "Type to filter...")
                } else {
                    filter
                },
                Style::default().fg(if filter.is_empty() { COLOR_MUTED } else { Color::White }),
            ),
            if filter_active {
                Span::styled("_", Style::default().fg(COLOR_FOCUS))
            } else {
                Span::raw("")
            },
        ]);
        f.render_widget(Paragraph::new(search_line), chunks[0]);
        chunks[1]
    } else {
        inner
    };

    let filtered = app.filtered_history(filter);
    let items: Vec<ListItem> = filtered
        .iter()
        .map(|q| {
            let one_line = q.replace('\n', " ");
            ListItem::new(one_line)
        })
        .collect();

    let mut state = ListState::default();
    if !filtered.is_empty() {
        state.select(Some(selected.min(filtered.len() - 1)));
    }
    let list = List::new(items)
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_FOCUS)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    let total_filtered = filtered.len();
    f.render_stateful_widget(list, list_area, &mut state);
    draw_right_scrollbar(
        f,
        popup,
        total_filtered,
        list_area.height as usize,
        state.offset(),
        true,
    );
}

fn draw_save_query(
    f: &mut Frame,
    name: &str,
    to_file: bool,
    path: &str,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(60, 34, area);
    f.render_widget(Clear, popup);

    let mode_label = if to_file {
        tr(
            lang,
            "즐겨찾기   [.sql 파일로 저장]",
            "Bookmark   [Save as .sql File]",
        )
    } else {
        tr(
            lang,
            "[즐겨찾기]   .sql 파일로 저장",
            "[Bookmark]   Save as .sql File",
        )
    };
    let (field_label, field_value) = if to_file {
        (tr(lang, "파일 경로 : ", "File Path : "), path)
    } else {
        (tr(lang, "쿼리 이름 : ", "Query Name: "), name)
    };

    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled(
                tr(lang, "저장 방식 (Tab) : ", "Target (Tab)    : "),
                Style::default().fg(COLOR_MUTED),
            ),
            Span::styled(mode_label, Style::default().fg(COLOR_ACCENT)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(field_label, Style::default().fg(COLOR_FOCUS)),
            Span::styled(
                format!(" {} ", field_value),
                Style::default().fg(Color::White).bg(Color::Rgb(45, 50, 62)),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            if to_file {
                tr(
                    lang,
                    "[Enter] 저장  [Alt+O/F4] 위치 선택 창  [Tab] 방식 전환  [Esc] 취소",
                    "[Enter] Save  [Alt+O/F4] Browse Path  [Tab] Switch  [Esc] Cancel",
                )
            } else {
                tr(
                    lang,
                    "[Enter] 저장   [Tab] 방식 전환   [Esc] 취소",
                    "[Enter] Save   [Tab] Switch   [Esc] Cancel",
                )
            },
            Style::default().fg(COLOR_MUTED),
        )),
    ];

    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(COLOR_FOCUS))
            .title(tr(lang, " 쿼리 저장 ", " Save Query ")),
    );
    f.render_widget(p, popup);
}

fn draw_save_sql_file(
    f: &mut Frame,
    path: &str,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(60, 30, area);
    f.render_widget(Clear, popup);

    let lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            tr(
                lang,
                "선택한 쿼리를 실제 .sql 파일로 저장합니다.",
                "Save the selected query as a .sql file.",
            ),
            Style::default().fg(COLOR_MUTED),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                tr(lang, "파일 경로 : ", "File Path : "),
                Style::default().fg(COLOR_FOCUS),
            ),
            Span::styled(
                format!(" {} ", path),
                Style::default().fg(Color::White).bg(Color::Rgb(45, 50, 62)),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            tr(
                lang,
                "[Enter] 저장  [Alt+O/F4] 위치 선택 창  [Esc] 취소",
                "[Enter] Save  [Alt+O/F4] Browse Path  [Esc] Cancel",
            ),
            Style::default().fg(COLOR_MUTED),
        )),
    ];

    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(COLOR_ACCENT))
            .title(tr(lang, " .sql 파일로 저장 ", " Save as .sql File ")),
    );
    f.render_widget(p, popup);
}

fn draw_saved_queries(f: &mut Frame, app: &App, selected: usize, area: Rect) {
    let popup = centered_rect(76, 68, area);
    f.render_widget(Clear, popup);
    let lang = app.settings.language;

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_ACCENT))
        .title(tr(
            lang,
            " 저장된 쿼리 ([Enter] 불러오기, [o] .sql 열기, [s] .sql 저장, [d] 삭제, [Esc] 닫기) ",
            " Saved Queries ([Enter] Load, [o] Open .sql, [s] Save .sql, [d] Delete, [Esc] Close) ",
        ));

    if app.saved_queries.is_empty() {
        let save_key = app.settings.keybindings.save_query.display();
        let empty_msg = match lang {
            crate::config::Language::Ko => format!(
                "\n저장된 쿼리가 없습니다.\n\n에디터에서 [{save_key}]를 눌러 자주 쓰는 쿼리를 저장하세요."
            ),
            crate::config::Language::En => format!(
                "\nNo saved queries.\n\nPress [{save_key}] in the editor to save a query."
            ),
        };
        let p = Paragraph::new(empty_msg)
            .style(Style::default().fg(COLOR_MUTED))
            .block(block);
        f.render_widget(p, popup);
        return;
    }

    let items: Vec<ListItem> = app
        .saved_queries
        .iter()
        .map(|q| {
            let preview = q.sql.replace('\n', " ");
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("[{}] ", q.name),
                    Style::default()
                        .fg(COLOR_ACCENT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("({}) ", q.updated_at),
                    Style::default().fg(COLOR_MUTED),
                ),
                Span::raw(preview),
            ]))
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(selected.min(app.saved_queries.len() - 1)));
    let list = List::new(items)
        .block(block)
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_FOCUS)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    f.render_stateful_widget(list, popup, &mut state);
    draw_right_scrollbar(
        f,
        popup,
        app.saved_queries.len(),
        popup.height.saturating_sub(2) as usize,
        state.offset(),
        true,
    );
}

fn draw_export(
    f: &mut Frame,
    path: &str,
    format: ExportFormat,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(58, 34, area);
    f.render_widget(Clear, popup);

    let fmt_str = match format {
        ExportFormat::Csv => "[CSV]  JSON",
        ExportFormat::Json => "CSV  [JSON]",
    };
    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled(
                tr(lang, "형식 (Tab 전환) : ", "Format (Tab)    : "),
                Style::default().fg(COLOR_MUTED),
            ),
            Span::styled(fmt_str, Style::default().fg(COLOR_ACCENT)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                tr(lang, "저장 파일 경로  : ", "Output Path     : "),
                Style::default().fg(COLOR_MUTED),
            ),
            Span::styled(
                format!(" {} ", path),
                Style::default().fg(Color::White).bg(Color::Rgb(45, 50, 62)),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            tr(
                lang,
                "[Enter] 저장  [Alt+O/F4] 위치 선택 창  [Esc] 취소",
                "[Enter] Save  [Alt+O/F4] Browse Path  [Esc] Cancel",
            ),
            Style::default().fg(COLOR_MUTED),
        )),
    ];

    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(COLOR_ACCENT))
            .title(tr(lang, " 결과 내보내기 ", " Export Results ")),
    );
    f.render_widget(p, popup);
}

fn draw_update_prompt(
    f: &mut Frame,
    version: &str,
    asset_name: &str,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(64, 38, area);
    f.render_widget(Clear, popup);

    let current = format!("v{}", crate::updater::CURRENT_VERSION);
    let lines = vec![
        Line::from(Span::styled(
            match lang {
                crate::config::Language::Ko => {
                    format!("새 버전 {version}이 있습니다. 다운로드 후 재시작할까요?")
                }
                crate::config::Language::En => {
                    format!("New version {version} is available. Download and restart?")
                }
            },
            Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(format!(
            "{}: {}  →  {}: {}",
            tr(lang, "현재 버전", "Current"),
            current,
            tr(lang, "최신 버전", "Latest"),
            version
        )),
        Line::from(Span::styled(
            format!("{}: {}", tr(lang, "패키지", "Package"), asset_name),
            Style::default().fg(COLOR_MUTED),
        )),
        Line::from(""),
        Line::from(Span::styled(
            tr(
                lang,
                "[y / Enter] 다운로드 및 재시작   [n / Esc] 나중에",
                "[y / Enter] Download & Restart   [n / Esc] Later",
            ),
            Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD),
        )),
    ];

    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(COLOR_ACCENT))
            .title(tr(lang, " 업데이트 알림 ", " Update Available ")),
    );
    f.render_widget(p, popup);
}

fn draw_confirm(
    f: &mut Frame,
    sql: &str,
    reason: &str,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(64, 42, area);
    f.render_widget(Clear, popup);

    let preview: String = sql.chars().take(180).collect();
    let lines = vec![
        Line::from(Span::styled(
            tr(lang, "주의가 필요한 쿼리입니다!", "Warning: Destructive Query!"),
            Style::default().fg(COLOR_ERR).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(reason),
        Line::from(""),
        Line::from(Span::styled(preview, Style::default().fg(COLOR_FOCUS))),
        Line::from(""),
        Line::from(Span::styled(
            tr(
                lang,
                "정말 실행하시겠습니까?  [y / Enter] 실행   [n / Esc] 취소",
                "Execute anyway?  [y / Enter] Execute   [n / Esc] Cancel",
            ),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        )),
    ];

    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(COLOR_ERR))
            .title(tr(lang, " 실행 확인 ", " Confirm Execution ")),
    );
    f.render_widget(p, popup);
}

fn draw_message(
    f: &mut Frame,
    title: &str,
    body: &str,
    is_error: bool,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(64, 42, area);
    f.render_widget(Clear, popup);

    let color = if is_error { COLOR_ERR } else { COLOR_OK };
    let lines = vec![
        Line::from(""),
        Line::from(body),
        Line::from(""),
        Line::from(Span::styled(
            tr(
                lang,
                "[Enter] 또는 [Esc]를 눌러 닫기",
                "Press [Enter] or [Esc] to close",
            ),
            Style::default().fg(COLOR_MUTED),
        )),
    ];

    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(color))
            .title(Span::styled(
                format!(" {} ", title),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(p, popup);
}

fn draw_file_picker(
    f: &mut Frame,
    picker: &FilePickerState,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(76, 76, area);
    f.render_widget(Clear, popup);

    let is_open_sql = matches!(
        picker.purpose,
        crate::app::FilePickerPurpose::OpenSqlFile
    );
    let title_str = if is_open_sql {
        tr(lang, " .sql 파일 열기 (Open SQL File) ", " Open .sql File ")
    } else {
        tr(lang, " SQLite 파일 선택 (File Open) ", " Open SQLite File ")
    };

    let outer_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_ACCENT))
        .title(Span::styled(
            title_str,
            Style::default()
                .fg(COLOR_ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = outer_block.inner(popup);
    f.render_widget(outer_block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(inner);

    let path_line = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(
                tr(lang, " 현재 경로: ", " Directory: "),
                Style::default().fg(COLOR_MUTED),
            ),
            Span::styled(
                picker.current_dir.to_string_lossy().to_string(),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(Span::styled(
            "────────────────────────────────────────────────────────────────────────",
            Style::default().fg(COLOR_MUTED),
        )),
    ]);
    f.render_widget(path_line, chunks[0]);

    let items: Vec<ListItem> = picker
        .entries
        .iter()
        .map(|e| {
            if e.is_dir {
                ListItem::new(Line::from(vec![
                    Span::styled(" [DIR]  ", Style::default().fg(COLOR_FOCUS)),
                    Span::styled(
                        format!("{}/", e.name),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                ]))
            } else {
                let is_highlighted = if is_open_sql {
                    e.name.ends_with(".sql")
                } else {
                    e.name.ends_with(".db")
                        || e.name.ends_with(".sqlite")
                        || e.name.ends_with(".sqlite3")
                };
                let size_str = if e.size >= 1024 {
                    format!(" ({} KB)", e.size / 1024)
                } else {
                    format!(" ({} B)", e.size)
                };
                let name_style = if is_highlighted {
                    Style::default().fg(COLOR_OK).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(" [FILE] ", Style::default().fg(COLOR_MUTED)),
                    Span::styled(&e.name, name_style),
                    Span::styled(size_str, Style::default().fg(COLOR_MUTED)),
                ]))
            }
        })
        .collect();

    let mut state = ListState::default();
    if !picker.entries.is_empty() {
        state.select(Some(picker.selected.min(picker.entries.len() - 1)));
    }
    let list = List::new(items)
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_FOCUS)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    f.render_stateful_widget(list, chunks[1], &mut state);
    draw_right_scrollbar(
        f,
        popup,
        picker.entries.len(),
        chunks[1].height as usize,
        state.offset(),
        true,
    );

    let hint = Paragraph::new(tr(
        lang,
        " [Enter] 열기/선택  [Backspace] 상위폴더  [~] 홈  [.] 숨김파일  [Esc] 취소 ",
        " [Enter] Open/Select  [Backspace] Up  [~] Home  [.] Hidden  [Esc] Cancel ",
    ))
    .style(Style::default().fg(Color::Black).bg(COLOR_ACCENT));
    f.render_widget(hint, chunks[2]);
}

fn draw_sql_help(
    f: &mut Frame,
    app: &App,
    query: &str,
    selected: usize,
    all_dbs: bool,
    area: Rect,
) {
    let popup = centered_rect(86, 82, area);
    f.render_widget(Clear, popup);
    let lang = app.settings.language;
    let current_db = app.active_profile.as_ref().map(|p| p.kind);

    let scope_label = if all_dbs {
        tr(lang, "전체 DB", "All DBs")
    } else if let Some(db) = current_db {
        db.label()
    } else {
        tr(lang, "전체 DB", "All DBs")
    };

    let outer_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_ACCENT))
        .title(Span::styled(
            format!(
                " {} [{}] ",
                tr(lang, "DB별 SQL 문법 · 함수 도움말", "DB SQL Syntax & Function Help"),
                scope_label
            ),
            Style::default()
                .fg(COLOR_ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = outer_block.inner(popup);
    f.render_widget(outer_block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Length(1),
        ])
        .split(inner);

    // 상단 검색창
    let search_box = Paragraph::new(Line::from(vec![
        Span::styled(
            tr(lang, " 검색어: ", " Search: "),
            Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            if query.is_empty() {
                tr(
                    lang,
                    "(키워드 입력 예: nvl, join, date, json, 페이징...)",
                    "(type keyword e.g. nvl, join, date, json...)",
                )
            } else {
                query
            },
            if query.is_empty() {
                Style::default().fg(COLOR_MUTED)
            } else {
                Style::default().fg(Color::White)
            },
        ),
    ]))
    .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(COLOR_FOCUS)));
    f.render_widget(search_box, chunks[0]);

    let matches = search_sql_help(current_db, all_dbs, query);
    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(42), Constraint::Percentage(58)])
        .split(chunks[1]);

    if matches.is_empty() {
        let empty = Paragraph::new(tr(
            lang,
            "\n일치하는 SQL 도움말이 없습니다.\n[Tab]으로 전체 DB 검색으로 전환해 보세요.",
            "\nNo matching SQL help found.\nPress [Tab] to search across all DBs.",
        ))
        .style(Style::default().fg(COLOR_MUTED))
        .block(Block::default().borders(Borders::ALL));
        f.render_widget(empty, chunks[1]);
    } else {
        let sel = selected.min(matches.len() - 1);
        let items: Vec<ListItem> = matches
            .iter()
            .map(|e| {
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("[{}] ", e.db_tag()),
                        Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(e.keyword),
                ]))
            })
            .collect();

        let mut list_state = ListState::default();
        list_state.select(Some(sel));
        let list = List::new(items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(" {} ({}) ", tr(lang, "항목", "Topics"), matches.len())),
            )
            .highlight_style(
                Style::default()
                    .fg(Color::Black)
                    .bg(COLOR_FOCUS)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▶ ");
        f.render_stateful_widget(list, body[0], &mut list_state);
        draw_right_scrollbar(
            f,
            body[0],
            matches.len(),
            body[0].height.saturating_sub(2) as usize,
            list_state.offset(),
            true,
        );

        let entry = matches[sel];
        let mut detail_lines = vec![
            Line::from(vec![
                Span::styled(
                    format!("[{}] ", entry.db_tag()),
                    Style::default().fg(COLOR_ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    entry.keyword,
                    Style::default().fg(COLOR_FOCUS).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  ({})", entry.category),
                    Style::default().fg(COLOR_MUTED),
                ),
            ]),
            Line::from(""),
            Line::from(Span::styled(entry.signature, Style::default().fg(Color::LightGreen))),
            Line::from(""),
            Line::from(entry.desc(lang)),
            Line::from(""),
            Line::from(Span::styled(
                tr(lang, "── 사용 예제 ──", "── Example ──"),
                Style::default().fg(COLOR_MUTED),
            )),
        ];
        for ex_line in entry.example.lines() {
            detail_lines.push(Line::from(Span::styled(
                ex_line,
                Style::default().fg(Color::White),
            )));
        }
        let detail = Paragraph::new(detail_lines)
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(tr(lang, " 상세 설명 및 예제 ", " Details & Example ")),
            );
        f.render_widget(detail, body[1]);
    }

    let hint = Paragraph::new(tr(
        lang,
        " [타이핑] 검색  [↑/↓] 선택  [Tab] 현재DB/전체DB 전환  [Enter] 에디터에 예제 삽입  [Esc] 닫기 ",
        " [Type] Search  [↑/↓] Select  [Tab] Current/All DB  [Enter] Insert Example  [Esc] Close ",
    ))
    .style(Style::default().fg(Color::Black).bg(COLOR_ACCENT));
    f.render_widget(hint, chunks[2]);
}

fn draw_save_path_picker(
    f: &mut Frame,
    picker: &SavePathPickerState,
    lang: crate::config::Language,
    area: Rect,
) {
    let popup = centered_rect(76, 76, area);
    f.render_widget(Clear, popup);

    let outer_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_ACCENT))
        .title(Span::styled(
            tr(lang, " 저장 위치 선택 (Save Location) ", " Choose Save Location "),
            Style::default()
                .fg(COLOR_ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = outer_block.inner(popup);
    f.render_widget(outer_block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(inner);

    let path_line = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(
                tr(lang, " 현재 폴더: ", " Folder   : "),
                Style::default().fg(COLOR_MUTED),
            ),
            Span::styled(
                picker.current_dir.to_string_lossy().to_string(),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                tr(lang, " 파일 이름: ", " File Name: "),
                Style::default().fg(COLOR_MUTED),
            ),
            Span::styled(&picker.filename, Style::default().fg(COLOR_OK)),
        ]),
        Line::from(Span::styled(
            "────────────────────────────────────────────────────────────────────────",
            Style::default().fg(COLOR_MUTED),
        )),
    ]);
    f.render_widget(path_line, chunks[0]);

    let items: Vec<ListItem> = picker
        .entries
        .iter()
        .map(|e| {
            if e.is_dir {
                ListItem::new(Line::from(vec![
                    Span::styled(" [DIR]  ", Style::default().fg(COLOR_FOCUS)),
                    Span::styled(
                        format!("{}/", e.name),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                ]))
            } else {
                ListItem::new(Line::from(vec![
                    Span::styled(" [FILE] ", Style::default().fg(COLOR_MUTED)),
                    Span::raw(&e.name),
                ]))
            }
        })
        .collect();

    let mut state = ListState::default();
    if !picker.entries.is_empty() {
        state.select(Some(picker.selected.min(picker.entries.len() - 1)));
    }
    let list = List::new(items)
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(COLOR_FOCUS)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    f.render_stateful_widget(list, chunks[1], &mut state);
    draw_right_scrollbar(
        f,
        popup,
        picker.entries.len(),
        chunks[1].height as usize,
        state.offset(),
        true,
    );

    let hint = Paragraph::new(tr(
        lang,
        " [s/Space] 이 폴더에 저장  [Enter] 폴더열기/파일선택  [Backspace] 상위폴더  [~] 홈  [Esc] 취소 ",
        " [s/Space] Use Folder  [Enter] Open Dir/File  [Backspace] Up  [~] Home  [Esc] Cancel ",
    ))
    .style(Style::default().fg(Color::Black).bg(COLOR_ACCENT));
    f.render_widget(hint, chunks[2]);
}

fn draw_row_detail(f: &mut Frame, app: &App, row_index: usize, scroll: usize, area: Rect) {
    let popup = centered_rect(76, 78, area);
    f.render_widget(Clear, popup);
    let lang = app.settings.language;

    let Some(res) = &app.query_result else {
        return;
    };
    let Some(row) = res.rows.get(row_index) else {
        return;
    };

    let title = format!(
        " {} (#{} / {}) ",
        tr(lang, "행 상세 보기", "Row Detail"),
        row_index + 1,
        res.rows.len()
    );

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(COLOR_FOCUS))
        .title(Span::styled(
            title,
            Style::default()
                .fg(COLOR_FOCUS)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = outer.inner(popup);
    f.render_widget(outer, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .split(inner);

    let mut lines: Vec<Line> = Vec::new();
    for (idx, col) in res.columns.iter().enumerate() {
        let val = row.get(idx).map(|s| s.as_str()).unwrap_or("");
        let trimmed = val.trim();
        let pretty_json = if (trimmed.starts_with('{') && trimmed.ends_with('}'))
            || (trimmed.starts_with('[') && trimmed.ends_with(']'))
        {
            serde_json::from_str::<serde_json::Value>(trimmed)
                .ok()
                .and_then(|v| serde_json::to_string_pretty(&v).ok())
        } else {
            None
        };

        if let Some(json_str) = pretty_json {
            lines.push(Line::from(Span::styled(
                format!("{col}:"),
                Style::default()
                    .fg(COLOR_ACCENT)
                    .add_modifier(Modifier::BOLD),
            )));
            for jline in json_str.lines() {
                lines.push(Line::from(Span::styled(
                    format!("  {jline}"),
                    Style::default().fg(Color::White),
                )));
            }
        } else if val.contains('\n') {
            lines.push(Line::from(Span::styled(
                format!("{col}:"),
                Style::default()
                    .fg(COLOR_ACCENT)
                    .add_modifier(Modifier::BOLD),
            )));
            for vline in val.lines() {
                lines.push(Line::from(Span::styled(
                    format!("  {vline}"),
                    Style::default().fg(Color::White),
                )));
            }
        } else {
            let val_style = if val == "NULL" {
                Style::default().fg(COLOR_MUTED)
            } else {
                Style::default().fg(Color::White)
            };
            lines.push(Line::from(vec![
                Span::styled(
                    format!("{col}: "),
                    Style::default()
                        .fg(COLOR_ACCENT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(val.to_string(), val_style),
            ]));
        }
        lines.push(Line::from(""));
    }

    let total_lines = lines.len();
    let max_scroll = total_lines.saturating_sub(chunks[0].height as usize);
    let clamped_scroll = scroll.min(max_scroll) as u16;
    let body = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((clamped_scroll, 0));
    f.render_widget(body, chunks[0]);
    draw_right_scrollbar(
        f,
        popup,
        total_lines,
        chunks[0].height as usize,
        clamped_scroll as usize,
        true,
    );

    let hint = Paragraph::new(tr(
        lang,
        " [y] 행 복사  [↑/↓, j/k] 스크롤  [Esc/Enter/q] 닫기 ",
        " [y] Copy Row  [↑/↓, j/k] Scroll  [Esc/Enter/q] Close ",
    ))
    .style(Style::default().fg(Color::Black).bg(COLOR_FOCUS));
    f.render_widget(hint, chunks[1]);
}
