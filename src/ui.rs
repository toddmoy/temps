use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeDelta, Timelike};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Padding, Paragraph},
};

use crate::{
    App, Place, Search, View,
    location::miles,
    score::{Activity, Window, best_on, label, recent_rain, score},
    weather::Forecast,
};

pub const DAYS: usize = 7;

pub fn draw(frame: &mut Frame, app: &App) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    draw_header(frame, header, app);
    let keys = match &app.view {
        View::Compare => {
            " ↑↓ crag  ←→ day  enter open  tab activity  a add  x remove  r refresh  q quit"
        }
        View::Detail => " ←→ day  tab activity  esc back  r refresh  q quit",
        View::Search(_) => " enter search, then add  ↑↓ choose  esc cancel",
    };
    frame.render_widget(Line::from(keys).dark_gray(), footer);

    match &app.view {
        View::Compare => draw_compare(frame, body, app),
        View::Detail => draw_detail(frame, body, app),
        View::Search(search) => draw_search(frame, body, app, search),
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let tab = |name: &'static str, activity| {
        let text = format!(" {name} ");
        if app.activity == activity {
            text.bold().reversed()
        } else {
            text.dark_gray()
        }
    };
    let status = if app.refreshing {
        "updating…".dark_gray()
    } else if app.error.is_some() {
        "update failed".red()
    } else if let Some(updated) = app.updated {
        let time: DateTime<Local> = updated.into();
        format!("updated {}", time.format("%-I:%M%P")).dark_gray()
    } else {
        "".into()
    };
    let right = Line::from(vec![
        status,
        "  ".into(),
        tab("Sport", Activity::Sport),
        tab("Bouldering", Activity::Bouldering),
        " ".into(),
    ])
    .right_aligned();
    let [left_area, right_area] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(right.width() as u16),
    ])
    .areas(area);

    let left = match (&app.view, app.current()) {
        (View::Detail, Some(place)) => {
            let room = (left_area.width as usize).saturating_sub(4);
            let name = fit(&place.crag.name, room);
            let room = room.saturating_sub(name.chars().count());
            Line::from(vec![
                " ".into(),
                name.bold(),
                "  ".into(),
                fit(&place.crag.area, room).dark_gray(),
            ])
        }
        (View::Search(_), _) => Line::from(" Add a crag".bold()),
        _ => Line::from(" Where to climb".bold()),
    };
    frame.render_widget(left, left_area);
    frame.render_widget(right, right_area);
}

fn draw_compare(frame: &mut Frame, area: Rect, app: &App) {
    const DAY_WIDTH: usize = 5;
    const MILES_WIDTH: usize = 8;
    const WHEN_WIDTH: usize = 11;

    let ranked = app.ranked();
    if ranked.is_empty() {
        let message = Paragraph::new("No crags yet. Press a to add one.").block(panel(""));
        frame.render_widget(message, area);
        return;
    }
    let today = app.date(0);
    let date = app.date(app.selected_day);
    let inner = area.width.saturating_sub(4) as usize;
    let name_width = inner
        .saturating_sub(2 + DAYS * DAY_WIDTH + WHEN_WIDTH + MILES_WIDTH)
        .clamp(8, 40);

    let mut head = vec![" ".repeat(2 + name_width).into()];
    for day in 0..DAYS {
        let name = match day {
            0 => "Today".to_string(),
            _ => app.date(day).format("%a").to_string(),
        };
        let name = format!("{name:>DAY_WIDTH$}");
        head.push(if day == app.selected_day {
            name.bold()
        } else {
            name.dark_gray()
        });
    }
    head.push(format!("{:>WHEN_WIDTH$}", "when").dark_gray());
    if app.here.is_some() {
        head.push(format!("{:>MILES_WIDTH$}", "away").dark_gray());
    }

    let days = |place: &Place| -> Vec<Span<'static>> {
        (0..DAYS)
            .map(|day| {
                let best = place
                    .forecast
                    .as_ref()
                    .map(|f| best_on(f, app.date(day), app.activity));
                let cell = match best {
                    Some(Some(window)) => {
                        format!("{:>DAY_WIDTH$.1}", window.score).fg(color(window.score))
                    }
                    Some(None) => format!("{:>DAY_WIDTH$}", "–").dark_gray(),
                    None => format!("{:>DAY_WIDTH$}", "…").dark_gray(),
                };
                if day == app.selected_day {
                    cell.bold()
                } else {
                    cell
                }
            })
            .collect()
    };

    let mut lines = vec![verdict(app, ranked[0]), Line::default(), Line::from(head)];
    let here = app.here.as_ref();
    if let Some(here) = here {
        let mut spans = vec![format!("  {:<name_width$}", here.crag.name).italic()];
        spans.extend(days(here));
        lines.push(Line::from(spans));
    }
    let position = app.position(&ranked);
    let visible = (area.height as usize)
        .saturating_sub(2 + lines.len())
        .max(1);
    let first = (position + 1).saturating_sub(visible);
    for (row, place) in ranked.iter().enumerate().skip(first).take(visible) {
        let offered = place.crag.offers(app.activity);
        let name = format!("{:<name_width$}", fit(&place.crag.name, name_width - 1));
        let mut spans = vec![if row == position {
            format!("› {name}").bold()
        } else {
            format!("  {name}").into()
        }];
        let best = place
            .forecast
            .as_ref()
            .and_then(|f| best_on(f, date, app.activity));
        spans.extend(days(place));
        let when = match (offered, &place.forecast, best) {
            (false, _, _) => match app.activity {
                Activity::Sport => "no sport".into(),
                Activity::Bouldering => "no boulder".into(),
            },
            (true, Some(forecast), Some(window)) if window.score >= 0.05 => span(forecast, &window),
            _ => String::new(),
        };
        spans.push(format!("{when:>WHEN_WIDTH$}").dark_gray());
        if let Some(here) = here {
            let away = format!("{:.0} mi", miles(&here.crag, &place.crag));
            spans.push(format!("{away:>MILES_WIDTH$}").dark_gray());
        }
        let line = Line::from(spans);
        lines.push(if offered { line } else { line.dim() });
    }
    if let Some(error) = &app.error {
        lines.push(Line::from(error.as_str()).red());
    }
    let title = format!("Best score each day, ranked for {}", day_name(date, today));
    frame.render_widget(Paragraph::new(lines).block(panel(&title)), area);
}

/// One-line answer for the selected day.
fn verdict<'a>(app: &App, top: &'a Place) -> Line<'a> {
    let day = day_name(app.date(app.selected_day), app.date(0));
    let Some(forecast) = &top.forecast else {
        return Line::from("Loading forecasts…").dark_gray();
    };
    if !top.crag.offers(app.activity) {
        return Line::from("None of your crags have this kind of climbing.").dark_gray();
    }
    match best_on(forecast, app.date(app.selected_day), app.activity) {
        Some(window) if window.score >= 1.0 => Line::from(vec![
            format!("{day}: ").into(),
            top.crag.name.as_str().bold(),
            format!(", {}  ", span(forecast, &window)).into(),
            stars(window.score),
            format!(" {}", label(window.score)).into(),
        ]),
        Some(_) => Line::from(format!("{day}: nowhere looks good")),
        None => Line::from(format!("{day}: no daylight left")),
    }
}

fn draw_search(frame: &mut Frame, area: Rect, app: &App, search: &Search) {
    let mut lines = vec![
        Line::from(vec![
            "Name  ".dark_gray(),
            search.input.as_str().bold(),
            "▏".into(),
        ]),
        Line::default(),
    ];
    if search.loading {
        lines.push(Line::from("Searching OpenBeta…").dark_gray());
    } else if let Some(error) = &search.error {
        lines.push(Line::from(error.as_str()).red());
    } else if search.query.is_empty() {
        lines.push(Line::from("Type part of a crag's name and press enter.").dark_gray());
    } else if search.results.is_empty() {
        lines.push(Line::from(format!("Nothing found for “{}”.", search.query)).dark_gray());
    }

    let inner = area.width.saturating_sub(4) as usize;
    let visible = (area.height as usize)
        .saturating_sub(2 + lines.len())
        .max(1);
    let first = (search.selected + 1).saturating_sub(visible);
    for (row, crag) in search.results.iter().enumerate().skip(first).take(visible) {
        let saved = app.places.iter().any(|p| p.crag.id == crag.id);
        let counts = if saved {
            "saved".to_string()
        } else {
            format!("{} sport, {} boulder", crag.sport, crag.bouldering)
        };
        let name = format!("{:<26}", fit(&crag.name, 25));
        let room = inner.saturating_sub(2 + 26 + 25);
        lines.push(Line::from(vec![
            if row == search.selected {
                format!("› {name}").bold()
            } else {
                format!("  {name}").into()
            },
            format!("{:<room$}", fit(&crag.area, room.saturating_sub(1))).dark_gray(),
            format!("{counts:>25}").into(),
        ]));
    }
    frame.render_widget(Paragraph::new(lines).block(panel("Search OpenBeta")), area);
}

fn draw_detail(frame: &mut Frame, area: Rect, app: &App) {
    let Some(forecast) = app.current().and_then(|p| p.forecast.as_ref()) else {
        let message = app.error.as_deref().unwrap_or("Loading forecast…");
        frame.render_widget(Paragraph::new(message).block(panel("")), area);
        return;
    };
    let [left, right] =
        Layout::horizontal([Constraint::Length(38), Constraint::Min(42)]).areas(area);
    let [now, week] = Layout::vertical([Constraint::Length(11), Constraint::Min(9)]).areas(left);

    draw_now(frame, now, forecast, app.activity);
    draw_week(frame, week, forecast, app);
    draw_hours(frame, right, forecast, app);
}

fn draw_now(frame: &mut Frame, area: Rect, forecast: &Forecast, activity: Activity) {
    let i = forecast.index_at(forecast.local_now());
    let hour = &forecast.hours[i];
    let s = score(&forecast.hours, i, activity);
    let (low, high) = activity.ideal_temp();

    let factor = |name: &str, value: String, part: f64| {
        Line::from(vec![
            format!("{name:<10}").dark_gray(),
            format!("{value:<13}").into(),
            bar(part, 10),
        ])
    };
    let lines = vec![
        Line::from(vec![
            format!("{:.1}", s.total).bold().fg(color(s.total)),
            "  ".into(),
            stars(s.total),
            format!("  {}", label(s.total)).bold(),
        ]),
        Line::default(),
        factor("Feels", format!("{}°F", whole(hour.feels_like_f)), s.temp),
        factor("Humidity", format!("{:.0}%", hour.humidity), s.humidity),
        factor("Wind", format!("{:.0} mph", hour.wind_mph), s.wind),
        factor(
            "Dryness",
            format!("{:.0}% rain", hour.precip_chance),
            s.dryness,
        ),
        Line::default(),
        Line::from(format!(
            "{:.2}\" in last 72h   ideal {low:.0}–{high:.0}°F",
            recent_rain(&forecast.hours, i)
        ))
        .dark_gray(),
    ];
    frame.render_widget(Paragraph::new(lines).block(panel("Now")), area);
}

fn draw_week(frame: &mut Frame, area: Rect, forecast: &Forecast, app: &App) {
    let lines: Vec<Line> = (0..DAYS)
        .map(|day| {
            let date = app.date(day);
            let name = format!("{:<7}", day_name(date, app.date(0)));
            let mut spans = vec![if day == app.selected_day {
                format!("› {name}").bold()
            } else {
                format!("  {name}").into()
            }];
            match best_on(forecast, date, app.activity) {
                Some(window) if window.score < 0.05 => {
                    spans.extend([stars(0.0), " 0.0".fg(color(0.0))]);
                }
                Some(window) => spans.extend([
                    stars(window.score),
                    format!(" {:.1}  ", window.score).fg(color(window.score)),
                    span(forecast, &window).dark_gray(),
                ]),
                None if day == 0 => spans.push("no daylight left".dark_gray()),
                None => spans.push("no forecast yet".dark_gray()),
            }
            Line::from(spans)
        })
        .collect();
    frame.render_widget(
        Paragraph::new(lines).block(panel("Best window each day")),
        area,
    );
}

fn draw_hours(frame: &mut Frame, area: Rect, forecast: &Forecast, app: &App) {
    let now = forecast.local_now();
    let date = app.date(app.selected_day);
    let mut lines = vec![
        Line::from(format!(
            "{:<6}{:<12}{:>5}{:>5}{:>5}{:>5}",
            "", "score", "feels", "hum", "wind", "rain"
        ))
        .dark_gray(),
    ];
    for i in forecast.daylight(date) {
        let hour = &forecast.hours[i];
        let total = score(&forecast.hours, i, app.activity).total;
        let line = Line::from(vec![
            format!("{:<6}", clock(hour.time)).into(),
            bar(total / 5.0, 7),
            format!(" {total:.1} ").fg(color(total)),
            format!(
                "{:>4}°{:>4.0}%{:>5.0}{:>4.0}%",
                whole(hour.feels_like_f),
                hour.humidity,
                hour.wind_mph,
                hour.precip_chance
            )
            .into(),
        ]);
        let past = hour.time + TimeDelta::hours(1) <= now;
        lines.push(if past { line.dim() } else { line });
    }
    let title = format!("{}, hour by hour", day_name(date, app.date(0)));
    frame.render_widget(Paragraph::new(lines).block(panel(&title)), area);
}

fn span(forecast: &Forecast, window: &Window) -> String {
    format!(
        "{}–{}",
        clock(forecast.hours[window.start].time),
        clock(forecast.hours[window.end].time + TimeDelta::hours(1))
    )
}

fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.into();
    }
    let mut short: String = text.chars().take(width.saturating_sub(1)).collect();
    short.push('…');
    short
}

fn day_name(date: NaiveDate, today: NaiveDate) -> String {
    if date == today {
        "Today".into()
    } else {
        date.format("%a %-d").to_string()
    }
}

fn clock(time: NaiveDateTime) -> String {
    let (pm, hour) = time.hour12();
    format!("{hour}{}", if pm { "pm" } else { "am" })
}

fn whole(value: f64) -> i64 {
    value.round() as i64
}

fn panel(title: &str) -> Block<'_> {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().dark_gray())
        .padding(Padding::horizontal(1));
    if title.is_empty() {
        block
    } else {
        block.title(format!(" {title} ").bold())
    }
}

fn stars(total: f64) -> Span<'static> {
    let full = total.round().clamp(0.0, 5.0) as usize;
    format!("{}{}", "★".repeat(full), "☆".repeat(5 - full)).fg(color(total))
}

fn bar(part: f64, width: usize) -> Span<'static> {
    let full = (part * width as f64).round().clamp(0.0, width as f64) as usize;
    format!("{}{}", "█".repeat(full), "░".repeat(width - full)).fg(color(part * 5.0))
}

fn color(total: f64) -> Color {
    match total {
        t if t >= 3.0 => Color::Green,
        t if t >= 2.0 => Color::Yellow,
        _ => Color::Red,
    }
}
