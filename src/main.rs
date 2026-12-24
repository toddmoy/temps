mod crag;
mod location;
mod score;
mod ui;
mod weather;

use std::{
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, SystemTime},
};

use anyhow::Result;
use chrono::{Local, NaiveDate, TimeDelta};
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
};

use crag::Crag;
use score::{Activity, best_on};
use weather::Forecast;

const REFRESH: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);

enum Message {
    Forecasts {
        ids: Vec<String>,
        /// Whether this covered every crag, rather than one just added.
        full: bool,
        result: Result<Vec<Forecast>>,
    },
    Here(Result<Place>),
    Found {
        query: String,
        result: Result<Vec<Crag>>,
    },
}

pub struct Place {
    crag: Crag,
    forecast: Option<Forecast>,
}

#[derive(Default)]
pub struct Search {
    input: String,
    /// The query that `results` answers, or that is still running.
    query: String,
    results: Vec<Crag>,
    selected: usize,
    loading: bool,
    error: Option<String>,
}

pub enum View {
    Compare,
    Detail,
    Search(Search),
}

pub struct App {
    places: Vec<Place>,
    /// Where we are. None unless a Starlink dish is sharing its location.
    here: Option<Place>,
    locating: bool,
    view: View,
    activity: Activity,
    /// Selected crag id. None follows whichever crag ranks first.
    selected: Option<String>,
    selected_day: usize,
    error: Option<String>,
    refreshing: bool,
    updated: Option<SystemTime>,
    next_fetch: SystemTime,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
}

impl App {
    fn new(crags: Vec<Crag>) -> Self {
        let (sender, receiver) = channel();
        Self {
            places: crags
                .into_iter()
                .map(|crag| Place {
                    crag,
                    forecast: None,
                })
                .collect(),
            here: None,
            locating: false,
            view: View::Compare,
            activity: Activity::Sport,
            selected: None,
            selected_day: 0,
            error: None,
            refreshing: false,
            updated: None,
            next_fetch: SystemTime::now(),
            sender,
            receiver,
        }
    }

    fn date(&self, day: usize) -> NaiveDate {
        Local::now().date_naive() + TimeDelta::days(day as i64)
    }

    /// Places ordered best first for the selected day. Those without the chosen
    /// kind of climbing go last.
    fn ranked(&self) -> Vec<&Place> {
        let date = self.date(self.selected_day);
        let mut ranked: Vec<(bool, f64, &Place)> = self
            .places
            .iter()
            .map(|place| {
                let best = place
                    .forecast
                    .as_ref()
                    .and_then(|f| best_on(f, date, self.activity))
                    .map_or(-1.0, |w| w.score);
                (place.crag.offers(self.activity), best, place)
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
        ranked.into_iter().map(|(_, _, place)| place).collect()
    }

    fn position(&self, ranked: &[&Place]) -> usize {
        self.selected
            .as_ref()
            .and_then(|id| ranked.iter().position(|p| p.crag.id == *id))
            .unwrap_or(0)
    }

    fn current(&self) -> Option<&Place> {
        let ranked = self.ranked();
        ranked.get(self.position(&ranked)).copied()
    }

    fn move_selection(&mut self, step: isize) {
        let ranked = self.ranked();
        let last = ranked.len().saturating_sub(1);
        let next = self.position(&ranked).saturating_add_signed(step).min(last);
        self.selected = ranked.get(next).map(|p| p.crag.id.clone());
    }

    fn move_day(&mut self, step: isize) {
        self.selected_day = self
            .selected_day
            .saturating_add_signed(step)
            .min(ui::DAYS - 1);
    }

    fn locate(&mut self) {
        if self.locating {
            return;
        }
        self.locating = true;
        let sender = self.sender.clone();
        thread::spawn(move || {
            let here = location::locate().and_then(|crag| {
                let forecast = weather::fetch(std::slice::from_ref(&crag))?.pop();
                Ok(Place { crag, forecast })
            });
            let _ = sender.send(Message::Here(here));
        });
    }

    fn refresh(&mut self) {
        if self.refreshing || self.places.is_empty() {
            return;
        }
        self.refreshing = true;
        self.locate();
        self.fetch(self.places.iter().map(|p| p.crag.clone()).collect(), true);
    }

    fn fetch(&self, crags: Vec<Crag>, full: bool) {
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = weather::fetch(&crags);
            let ids = crags.into_iter().map(|c| c.id).collect();
            let _ = sender.send(Message::Forecasts { ids, full, result });
        });
    }

    fn save(&mut self) {
        let crags: Vec<&Crag> = self.places.iter().map(|p| &p.crag).collect();
        if let Err(error) = crag::save(&crags) {
            self.error = Some(format!("could not save crags: {error}"));
        }
    }

    fn add(&mut self, crag: Crag) {
        self.selected = Some(crag.id.clone());
        self.view = View::Compare;
        if self.places.iter().any(|p| p.crag.id == crag.id) {
            return;
        }
        self.fetch(vec![crag.clone()], false);
        self.places.push(Place {
            crag,
            forecast: None,
        });
        self.save();
    }

    fn remove_current(&mut self) {
        let Some(id) = self.current().map(|p| p.crag.id.clone()) else {
            return;
        };
        self.places.retain(|p| p.crag.id != id);
        self.selected = None;
        self.save();
    }

    /// Uses the wall clock so a laptop waking from sleep refreshes straight away.
    fn tick(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::Forecasts { ids, full, result } => self.receive(ids, full, result),
                Message::Here(here) => {
                    self.locating = false;
                    self.here = here.ok();
                }
                Message::Found { query, result } => {
                    let View::Search(search) = &mut self.view else {
                        continue;
                    };
                    if search.query != query {
                        continue;
                    }
                    search.loading = false;
                    match result {
                        Ok(results) => search.results = results,
                        Err(error) => search.error = Some(error.to_string()),
                    }
                }
            }
        }
        if SystemTime::now() >= self.next_fetch {
            self.refresh();
        }
    }

    fn receive(&mut self, ids: Vec<String>, full: bool, result: Result<Vec<Forecast>>) {
        let now = SystemTime::now();
        if full {
            self.refreshing = false;
        }
        match result {
            Ok(forecasts) => {
                for (id, forecast) in ids.into_iter().zip(forecasts) {
                    if let Some(place) = self.places.iter_mut().find(|p| p.crag.id == id) {
                        place.forecast = Some(forecast);
                    }
                }
                if full {
                    // Opened in the evening: start on tomorrow.
                    let today = self.date(0);
                    let over = self.places.iter().all(|p| {
                        p.forecast
                            .as_ref()
                            .is_none_or(|f| best_on(f, today, self.activity).is_none())
                    });
                    if self.updated.is_none() && self.selected_day == 0 && over {
                        self.selected_day = 1;
                    }
                    self.error = None;
                    self.updated = Some(now);
                    self.next_fetch = now + REFRESH;
                }
            }
            Err(error) => {
                self.error = Some(error.to_string());
                self.next_fetch = now + RETRY;
            }
        }
    }

    /// Returns false when it is time to quit.
    fn on_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
        if matches!(self.view, View::Search(_)) {
            self.on_search_key(key.code);
            return true;
        }
        let comparing = matches!(self.view, View::Compare);
        match key.code {
            KeyCode::Char('q') => return false,
            KeyCode::Tab => self.activity = self.activity.toggle(),
            KeyCode::Char('r') => self.refresh(),
            KeyCode::Char('a') => self.view = View::Search(Search::default()),
            KeyCode::Left | KeyCode::Char('h') => self.move_day(-1),
            KeyCode::Right | KeyCode::Char('l') => self.move_day(1),
            KeyCode::Up | KeyCode::Char('k') if comparing => self.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') if comparing => self.move_selection(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_day(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_day(1),
            KeyCode::Char('x') if comparing => self.remove_current(),
            KeyCode::Enter if comparing => {
                // Pin the crag so changing day cannot swap it for another.
                self.selected = self.current().map(|p| p.crag.id.clone());
                if self.selected.is_some() {
                    self.view = View::Detail;
                }
            }
            KeyCode::Esc => self.view = View::Compare,
            _ => {}
        }
        true
    }

    fn on_search_key(&mut self, key: KeyCode) {
        let View::Search(search) = &mut self.view else {
            return;
        };
        match key {
            KeyCode::Esc => self.view = View::Compare,
            KeyCode::Char(c) => search.input.push(c),
            KeyCode::Backspace => {
                search.input.pop();
            }
            KeyCode::Up => search.selected = search.selected.saturating_sub(1),
            KeyCode::Down => {
                search.selected = (search.selected + 1).min(search.results.len().saturating_sub(1));
            }
            KeyCode::Enter => {
                let query = search.input.trim().to_string();
                if query.is_empty() {
                    return;
                }
                if query == search.query && search.error.is_none() {
                    if let Some(crag) = search.results.get(search.selected).cloned() {
                        self.add(crag);
                    }
                    return;
                }
                search.query = query.clone();
                search.results.clear();
                search.selected = 0;
                search.loading = true;
                search.error = None;
                let sender = self.sender.clone();
                thread::spawn(move || {
                    let result = crag::search(&query);
                    let _ = sender.send(Message::Found { query, result });
                });
            }
            _ => {}
        }
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        loop {
            self.tick();
            terminal.draw(|frame| ui::draw(frame, self))?;
            if !event::poll(Duration::from_millis(250))? {
                continue;
            }
            if let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
                && !self.on_key(key)
            {
                return Ok(());
            }
        }
    }
}

fn main() -> Result<()> {
    let mut app = App::new(crag::load()?);
    let mut terminal = ratatui::init();
    let result = app.run(&mut terminal);
    ratatui::restore();
    result
}
