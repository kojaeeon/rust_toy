use logwatch::{
    config::{Config, HighlightConfig},
    highlight::{Highlighter, KEYWORD_COLOR, PACKAGE_COLOR},
};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

fn styled(highlighter: &Highlighter, text: &str) -> Line<'static> {
    highlighter.apply(Line::styled(
        text.to_string(),
        Style::default().fg(Color::White),
    ))
}
fn style_at(line: &Line<'_>, needle: &str) -> Style {
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    let position = text.find(needle).expect("expected text");
    let mut start = 0;
    for span in &line.spans {
        if (start..start + span.content.len()).contains(&position) {
            return line.style.patch(span.style);
        }
        start += span.content.len();
    }
    panic!("missing styled span")
}
fn text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn java_signals_highlight_only_relevant_ranges_without_changing_unicode_text() {
    let h = Highlighter::default();
    let original = "한글 원인 Caused by: java.net.SocketException: Connection reset SQLState=08006 ORA-00942 SQLCODE=-204 끝";
    let line = styled(&h, original);
    assert_eq!(text(&line), original);
    assert_eq!(style_at(&line, "한글").fg, Some(Color::White));
    for signal in ["Caused by:", "SQLState=08006", "ORA-00942", "SQLCODE=-204"] {
        assert_eq!(style_at(&line, signal).fg, Some(Color::Yellow));
        assert!(
            style_at(&line, signal)
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }
    assert_eq!(
        style_at(&line, "java.net.SocketException").fg,
        Some(Color::LightRed)
    );
    assert_eq!(style_at(&line, "Connection reset").fg, Some(KEYWORD_COLOR));
    assert_eq!(style_at(&line, "끝").fg, Some(Color::White));
    assert_eq!(
        style_at(
            &styled(&h, "java.lang.OutOfMemoryError"),
            "OutOfMemoryError"
        )
        .fg,
        Some(Color::LightRed)
    );
}

#[test]
fn own_package_matches_stack_frame_and_source_location_but_not_similar_packages() {
    let h = Highlighter::new(&HighlightConfig {
        packages: vec!["com.example".into()],
        ..HighlightConfig::default()
    })
    .unwrap();
    let frame = "    at app//com.example.OrderService.search(OrderService.java:41)";
    let line = styled(&h, frame);
    assert_eq!(text(&line), frame);
    assert_eq!(style_at(&line, "at ").fg, Some(Color::White));
    assert_eq!(style_at(&line, "com.example").fg, Some(PACKAGE_COLOR));
    assert_eq!(
        style_at(&line, "OrderService.java:41").fg,
        Some(PACKAGE_COLOR)
    );
    for other in [
        "    at com.examples.Other.call(Other.java:1)",
        "com.example.OrderService is healthy",
        "    at java.base/java.lang.Thread.run(Thread.java:1)",
    ] {
        let line = styled(&h, other);
        assert!(
            line.spans
                .iter()
                .all(|s| line.style.patch(s.style).fg == Some(Color::White))
        );
    }
}

#[test]
fn custom_keywords_are_literal_case_insensitive_and_do_not_override_exception_color() {
    let h = Highlighter::new(&HighlightConfig {
        keywords: vec![
            "한글 오류".into(),
            "[DB2]+".into(),
            "SocketException".into(),
            "".into(),
        ],
        ..HighlightConfig::default()
    })
    .unwrap();
    let original = "prefix 한글 오류 [db2]+ java.net.SocketException: fine";
    let line = styled(&h, original);
    assert_eq!(text(&line), original);
    assert_eq!(style_at(&line, "한글 오류").fg, Some(KEYWORD_COLOR));
    assert_eq!(style_at(&line, "[db2]+").fg, Some(KEYWORD_COLOR));
    assert_eq!(style_at(&line, "SocketException").fg, Some(Color::LightRed));
    assert_eq!(style_at(&line, "fine").fg, Some(Color::White));
}

#[test]
fn disabled_highlights_preserve_sql_xml_base_styles_and_old_config_still_loads() {
    let h = Highlighter::new(&HighlightConfig {
        enabled: false,
        ..HighlightConfig::default()
    })
    .unwrap();
    let base = Line::from(vec![
        Span::styled("SELECT ", Style::default().fg(Color::Cyan)),
        Span::styled(
            "'SocketException'",
            Style::default().fg(Color::LightMagenta),
        ),
    ]);
    assert_eq!(h.apply(base.clone()), base);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.toml");
    std::fs::write(&path, "[viewer]\nwrap = true\n").unwrap();
    let old = Config::load(&path, true).unwrap();
    assert!(old.highlight.enabled);
    assert!(old.highlight.packages.is_empty());
    std::fs::write(
        &path,
        "[highlight]\npackages=['com.example']\nkeywords=['업무 오류']\n",
    )
    .unwrap();
    let configured = Config::load(&path, true).unwrap();
    assert_eq!(configured.highlight.packages, vec!["com.example"]);
    let h = Highlighter::new(&configured.highlight).unwrap();
    assert_eq!(
        style_at(&styled(&h, "업무 오류"), "업무 오류").fg,
        Some(KEYWORD_COLOR)
    );
    assert!(
        Highlighter::new(&HighlightConfig {
            packages: vec![".*".into()],
            ..HighlightConfig::default()
        })
        .is_err()
    );
    let regular = Highlighter::default();
    let xml = Line::styled(
        "<result>SUCCESS</result>".to_string(),
        Style::default().fg(Color::LightMagenta),
    );
    assert_eq!(regular.apply(xml.clone()), xml);
}

#[test]
fn terminal_detail_renders_java_colors_in_formatted_and_raw_views() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use logwatch::{
        app::App,
        config::{Multiline, Viewer},
        parser::Parser,
        tail::Tail,
    };
    use ratatui::{Terminal, backend::TestBackend, widgets::ListState};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.log");
    std::fs::write(&path, include_str!("../logs/application.log")).unwrap();
    let mut tail = Tail::new(path, "utf-8").unwrap();
    let mut parser = Parser::new(&Multiline::default().start_pattern, 100).unwrap();
    for (n, line) in tail.initial(200).unwrap().lines {
        parser.push(&line, n, 1);
    }
    let selected = parser
        .events
        .iter()
        .find(|e| e.message.contains("주문 조회 실패"))
        .unwrap()
        .id;
    let mut app = App::new(parser, tail, "application.log".into(), &Viewer::default());
    app.highlighter = Highlighter::new(&HighlightConfig {
        packages: vec!["com.example".into()],
        ..HighlightConfig::default()
    })
    .unwrap();
    app.follow = false;
    app.selected = Some(selected);
    app.refresh();
    let mut terminal = Terminal::new(TestBackend::new(180, 40)).unwrap();
    let mut state = ListState::default();
    for _ in 0..2 {
        terminal
            .draw(|frame| logwatch::ui::draw(frame, &mut app, &mut state))
            .unwrap();
        let buffer = terminal.backend().buffer();
        for (needle, color) in [
            ("java.sql.SQLException", Color::LightRed),
            ("Caused by:", Color::Yellow),
            ("Connection reset", KEYWORD_COLOR),
            ("OrderRepository.java:82", PACKAGE_COLOR),
        ] {
            let cells = buffer
                .content
                .windows(needle.len())
                .find(|cells| {
                    cells
                        .iter()
                        .zip(needle.chars())
                        .all(|(cell, ch)| cell.symbol() == ch.to_string())
                })
                .expect("signal visible in detail");
            assert!(
                cells.iter().all(|cell| cell.fg == color),
                "{needle} should be highlighted"
            );
        }
        app.key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
    }
}
