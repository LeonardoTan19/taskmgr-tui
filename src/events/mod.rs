use std::{io, time::Duration};

use crossterm::event::{self, Event, KeyEvent};

pub enum Input {
    Key(KeyEvent),
    Resize,
    Tick,
}

pub fn next() -> io::Result<Input> {
    if event::poll(Duration::from_millis(100))? {
        match event::read()? {
            Event::Key(key) => return Ok(Input::Key(key)),
            Event::Resize(_, _) => return Ok(Input::Resize),
            _ => {}
        }
    }
    Ok(Input::Tick)
}
