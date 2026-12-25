//! Draws the tables.

use std::net::SocketAddr;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line as TextLine;
use ratatui::widgets::{Block, Cell, Paragraph, Row, Table};

use super::Status;
use super::traffic::{Line, TargetLine, Traffic};

const COUNT_COLUMNS: [&str; 4] = ["req/s", "total", "4xx/s", "5xx/s"];
const DURATION_COLUMN: &str = "avg ms";
const NUMBER_WIDTH: u16 = 9;
const HEADER_AND_BORDERS: u16 = 3;

/// The gateway measures durations per route only, to keep the number of metrics small.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Durations {
    Shown,
    NotMeasured,
}

pub fn draw(frame: &mut Frame, address: SocketAddr, status: &Status, traffic: &Traffic) {
    let target_rows = u16::try_from(traffic.targets().len()).unwrap_or(u16::MAX);
    let [title, routes, keys, targets, help] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Fill(1),
        Constraint::Max(target_rows.saturating_add(HEADER_AND_BORDERS)),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(title_line(address, status, traffic), title);
    draw_lines(frame, routes, "Routes", &traffic.routes, Durations::Shown);
    draw_lines(frame, keys, "Keys", &traffic.keys, Durations::NotMeasured);
    draw_targets(frame, targets, traffic.targets());
    frame.render_widget(
        Paragraph::new("q quits. Lines named - are requests without a valid key or route.").dim(),
        help,
    );
}

fn title_line(address: SocketAddr, status: &Status, traffic: &Traffic) -> TextLine<'static> {
    match status {
        Status::Connected => {
            format!("citadel-gateway {address}   {:.1} req/s", traffic.requests_per_second()).bold().into()
        }
        Status::Unreachable(problem) => {
            format!("citadel-gateway {address}   {problem}, showing the last known numbers").red().into()
        }
    }
}

fn draw_lines(frame: &mut Frame, area: Rect, title: &'static str, lines: &[Line], durations: Durations) {
    let mut columns = COUNT_COLUMNS.to_vec();
    if durations == Durations::Shown {
        columns.push(DURATION_COLUMN);
    }
    let number_widths = columns.iter().map(|_| Constraint::Length(NUMBER_WIDTH));
    let widths = [Constraint::Fill(1)].into_iter().chain(number_widths);
    let header = [Cell::from("name")].into_iter().chain(columns.iter().copied().map(number_cell));
    let table = Table::new(lines.iter().map(|line| traffic_row(line, durations)), widths)
        .header(Row::new(header).bold())
        .block(Block::bordered().title(title));
    frame.render_widget(table, area);
}

fn traffic_row(line: &Line, durations: Durations) -> Row<'static> {
    let server_errors = number_cell(format!("{:.1}", line.server_errors_per_second));
    let has_server_errors = line.server_errors_per_second > 0.0;
    let mut cells = vec![
        Cell::from(line.name.clone()),
        number_cell(format!("{:.1}", line.requests_per_second)),
        number_cell(format!("{:.0}", line.total_requests)),
        number_cell(format!("{:.1}", line.client_errors_per_second)),
        server_errors.style(if has_server_errors { Style::new().red() } else { Style::new() }),
    ];
    if durations == Durations::Shown {
        cells.push(number_cell(line.mean_milliseconds.map_or("-".to_owned(), |mean| format!("{mean:.1}"))));
    }
    Row::new(cells)
}

fn number_cell(text: impl Into<String>) -> Cell<'static> {
    Cell::from(TextLine::from(text.into()).alignment(Alignment::Right))
}

fn draw_targets(frame: &mut Frame, area: Rect, targets: &[TargetLine]) {
    let rows = targets.iter().map(|line| {
        let state = if line.works { Cell::from("in use".green()) } else { Cell::from("left out".red()) };
        Row::new([Cell::from(line.route.clone()), Cell::from(line.target.clone()), state])
    });
    let widths = [Constraint::Fill(1), Constraint::Fill(1), Constraint::Length(NUMBER_WIDTH)];
    let table = Table::new(rows, widths)
        .header(Row::new(["route", "target", "state"]).bold())
        .block(Block::bordered().title("Targets"));
    frame.render_widget(table, area);
}
