#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod message;
mod screens;
mod state;
mod theme;
mod commands;
mod components;
mod panes;
mod subscriptions;
mod update_handler;

use app::App;
use iced::{window, Application, Settings, Size};

fn main() -> iced::Result {
    let (w, h) = commands::settings_commands::load_window_size();
    App::run(Settings {
        window: window::Settings {
            size: Size::new(w, h),
            min_size: Some(Size::new(900.0, 620.0)),
            ..Default::default()
        },
        ..Default::default()
    })
}
