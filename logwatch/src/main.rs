//! CLI와 설정을 합쳐 로그 파일을 선택하고 덤프 또는 실시간 뷰어로 실행한다.

use anyhow::{Context, Result, bail};
// clap 트레이트의 이름을 바꿔 자체 로그 Parser와 구분한다.
use clap::Parser as ClapParser;
use logwatch::{
    app::App,
    config::{Config, Source},
    highlight::Highlighter,
    input::LogInput,
    parser::Parser,
    ssh_tail::SshTail,
    tail::Tail,
};
use std::{
    io::{self, IsTerminal},
    path::PathBuf,
};

#[derive(ClapParser)]
#[command(version, about = "Live Java / SQL / XML log viewer for your terminal")]
struct Args {
    /// Log file (overrides configured source path; relative to current directory)
    file: Option<PathBuf>,
    /// TOML configuration file
    #[arg(short, long)]
    config: Option<PathBuf>,
    /// Select a configured source by name (one file per session)
    #[arg(short, long)]
    source: Option<String>,
    /// Select an SSH profile from the TOML configuration
    #[arg(long, conflicts_with_all = ["file", "source"])]
    ssh: Option<String>,
    /// Override the SSH profile's log path for this invocation
    #[arg(long, requires = "ssh")]
    remote_path: Option<String>,
    /// Print parsed events once without opening the terminal UI
    #[arg(long)]
    dump: bool,
}
fn main() -> Result<()> {
    let args = Args::parse();
    // as_deref()는 Option<PathBuf>를 Option<&Path>로 빌린다. 명시 설정인지도 따로 전달한다.
    let mut config = Config::load(
        args.config
            .as_deref()
            .unwrap_or(std::path::Path::new("logwatch.toml")),
        args.config.is_some(),
    )?;
    let highlighter = Highlighter::new(&config.highlight)?;
    if !args.dump && (!io::stdin().is_terminal() || !io::stdout().is_terminal()) {
        bail!("Run in an interactive terminal (ezTerm / PowerShell), or use --dump");
    }
    let (parser, input, display_path) = if let Some(name) = args.ssh {
        let mut profile = config
            .ssh
            .remove(&name)
            .with_context(|| format!("Unknown SSH profile: {name}"))?;
        if let Some(path) = args.remote_path {
            profile.path = path;
        }
        let display_path = format!("SSH [{name}] {}:{}", profile.host, profile.path);
        let mut parser = new_parser(&profile.multiline.start_pattern, config.viewer.max_events)?;
        let tail = SshTail::new(profile, config.viewer.initial_lines, !args.dump)?;
        let input = if args.dump {
            tail.dump(|number, line| parser.push(line, number, 1))?;
            None
        } else {
            Some(LogInput::Ssh(tail))
        };
        (parser, input, display_path)
    } else {
        let source = match args.source {
            Some(name) => config
                .sources
                .into_iter()
                .find(|source| source.name == name)
                .with_context(|| format!("Unknown source: {name}"))?,
            None => config
                .sources
                .into_iter()
                .next()
                .unwrap_or_else(Source::default),
        };
        let path = args.file.unwrap_or(source.path);
        let mut parser = new_parser(&source.multiline.start_pattern, config.viewer.max_events)?;
        let mut tail = Tail::new(path.clone(), &source.encoding)?;
        let batch = tail
            .initial(config.viewer.initial_lines)
            .with_context(|| format!("Cannot open log file: {}", path.display()))?;
        for (number, line) in batch.lines {
            parser.push(&line, number, tail.generation);
        }
        if args.dump {
            for (number, line) in tail.finish() {
                parser.push(&line, number, tail.generation);
            }
        }
        (
            parser,
            Some(LogInput::Local(tail)),
            path.display().to_string(),
        )
    };

    if args.dump {
        for event in &parser.events {
            println!(
                "{} {:5} {:4} gen:{} lines:{}-{} {}",
                event.time,
                event.level.label(),
                event.kind.label(),
                event.generation,
                event.first_line,
                event.last_line,
                logwatch::ui::safe(&event.request)
            );
            println!(
                "{}\n",
                logwatch::ui::safe(&logwatch::format::detail(event, true))
            );
        }
        println!("{} events", parser.events.len());
        return Ok(());
    }
    let mut app = App::new(
        parser,
        input.context("Missing log input")?,
        display_path,
        &config.viewer,
    );
    app.highlighter = highlighter;
    ratatui::run(|terminal| app.run(terminal, config.viewer.poll_ms))
}

fn new_parser(pattern: &str, max_events: usize) -> Result<Parser> {
    Parser::new(pattern, max_events).context("Invalid multiline start_pattern")
}
