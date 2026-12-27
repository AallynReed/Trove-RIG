#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use iced::{Size, window};
use trove_rig_editor::app::App;
use trove_rig_editor::look;

const ICON: &[u8] = include_bytes!("../icons/icon.rgba");

fn main() -> iced::Result {
    iced::application(App::start, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .default_font(look::FONT)
        .window(window::Settings {
            size: Size::new(1180.0, 720.0),
            min_size: Some(Size::new(820.0, 520.0)),
            exit_on_close_request: false,
            icon: window::icon::from_rgba(ICON.to_vec(), 64, 64).ok(),
            ..window::Settings::default()
        })
        .run()
}
