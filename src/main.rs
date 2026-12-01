#![windows_subsystem = "windows"]

use eframe::{egui, NativeOptions};
use egui::{Vec2, ViewportBuilder};

use crate::conv::Conv;

mod conv;
mod ffmpeg_merge;
mod font;
mod ui;
mod utils;

#[tokio::main]
async fn main() {
    run().await;
}

async fn run() {
    let viewport = ViewportBuilder {
        resizable: Some(false),
        inner_size: Some(Vec2::new(400.0, 500.0)),
        maximize_button: Some(false),
        ..Default::default()
    };

    let option = NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native("Conv", option, Box::new(|cc| Ok(Conv::new(cc)))).ok();
}
