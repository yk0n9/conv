use std::path::PathBuf;
use std::sync::Arc;

use crate::font::load_fonts;
use crate::utils::{merge, Encoder, MERGE};
use crossbeam::atomic::AtomicCell;
use eframe::{egui, CreationContext};
use egui::FontFamily::Proportional;
use egui::FontId;
use egui::TextStyle::{Body, Button, Heading, Monospace, Name, Small};
use parking_lot::RwLock;

pub static COUNT: AtomicCell<usize> = AtomicCell::new(0);
pub static ALL: AtomicCell<usize> = AtomicCell::new(0);
static STOP_REQUESTED: AtomicCell<bool> = AtomicCell::new(false);

#[derive(Clone)]
pub struct Conv {
    pub files: Arc<RwLock<Files>>,
    pub encoder: Encoder,
    pub merge_error: Arc<RwLock<Option<String>>>,
}

#[derive(Debug, Clone, Default)]
pub struct Files {
    pub audio: Vec<PathBuf>,
    pub image: Option<PathBuf>,
    pub subtitle: Vec<PathBuf>,
}

impl Conv {
    pub fn new(cc: &CreationContext) -> Box<Self> {
        load_fonts(&cc.egui_ctx);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.text_styles = [
            (Heading, FontId::new(30.0, Proportional)),
            (Name("Heading2".into()), FontId::new(25.0, Proportional)),
            (Name("Context".into()), FontId::new(23.0, Proportional)),
            (Body, FontId::new(18.0, Proportional)),
            (Monospace, FontId::new(14.0, Proportional)),
            (Button, FontId::new(14.0, Proportional)),
            (Small, FontId::new(10.0, Proportional)),
        ]
        .into();
        cc.egui_ctx.set_style(style);

        Box::new(Self {
            files: Default::default(),
            encoder: Encoder::default(),
            merge_error: Default::default(),
        })
    }

    pub fn open_audio(&self, files: Arc<RwLock<Files>>) {
        tokio::spawn(async move {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Audio File", &["mp3", "wav"])
                .pick_files()
            {
                files.write().audio = path;
            }
        });
    }

    pub fn open_image(&self, files: Arc<RwLock<Files>>) {
        tokio::spawn(async move {
            files.write().image = rfd::FileDialog::new()
                .add_filter("Image File", &["png"])
                .pick_file();
        });
    }

    pub fn open_subtitle(&self, files: Arc<RwLock<Files>>) {
        tokio::spawn(async move {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Subtitle File", &["srt", "lrc", "vtt"])
                .pick_files()
            {
                files.write().subtitle = path;
            }
        });
    }

    pub fn ffmpeg_merge(&self) {
        if MERGE.swap(true) {
            return;
        }
        STOP_REQUESTED.store(false);
        *self.merge_error.write() = None;
        let files = self.files.read().clone();
        let encoder = self.encoder;
        let merge_error = self.merge_error.clone();

        tokio::task::spawn_blocking(move || {
            let resources = files.audio.iter().zip(&files.subtitle);
            ALL.store(resources.len());

            if let Some(ref image) = files.image {
                for (audio, subtitle) in resources {
                    if STOP_REQUESTED.load() {
                        break;
                    }
                    COUNT.fetch_add(1);
                    let output = audio.with_extension("mp4");

                    if let Err(error) = merge(audio, image, subtitle, &output, encoder) {
                        *merge_error.write() = Some(format!("{}\n{error:#}", audio.display()));
                    }
                }
            }
            COUNT.store(0);
            ALL.store(0);
            MERGE.store(false);
        });
    }

    pub fn stop_merge(&self) {
        STOP_REQUESTED.store(true);
    }
}
