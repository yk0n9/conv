use eframe::{egui, Frame};
use egui::Context;

use crate::conv::Conv;
use crate::utils::{Encoder, MERGE};

impl eframe::App for Conv {
    fn update(&mut self, ctx: &Context, _: &mut Frame) {
        ctx.request_repaint();

        egui::CentralPanel::default().show(ctx, |ui| {
            let files = self.files.read();

            if ui.button("选择背景图片").clicked() {
                self.open_image(self.files.clone());
            }
            ui.label(format!(
                "背景图片: {}",
                if let Some(ref image) = files.image {
                    image
                        .file_name()
                        .unwrap_or_default()
                        .to_str()
                        .unwrap_or_default()
                } else {
                    "None"
                }
            ));
            if ui.button("选择音频").clicked() {
                self.open_audio(self.files.clone());
            }
            ui.collapsing("音频", |ui| {
                files.audio.iter().for_each(|path| {
                    ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                });
            });

            if ui.button("选择字幕").clicked() {
                self.open_subtitle(self.files.clone());
            }
            ui.collapsing("字幕", |ui| {
                files.subtitle.iter().for_each(|path| {
                    ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                });
            });
            drop(files);

            ui.separator();

            ui.add_enabled_ui(!MERGE.load(), |ui| {
                egui::ComboBox::from_label("视频编码")
                    .selected_text(self.encoder.label())
                    .show_ui(ui, |ui| {
                        for encoder in Encoder::ALL {
                            ui.add_enabled_ui(
                                encoder != Encoder::VideoToolbox || cfg!(target_os = "macos"),
                                |ui| {
                                    ui.selectable_value(
                                        &mut self.encoder,
                                        encoder,
                                        encoder.label(),
                                    );
                                },
                            );
                        }
                    });
            });

            ui.horizontal(|ui| {
                if ui.button("合并音频/图片/字幕").clicked() && !MERGE.load() {
                    self.ffmpeg_merge();
                }
                if ui
                    .add_enabled(MERGE.load(), egui::Button::new("停止"))
                    .clicked()
                {
                    self.stop_merge();
                }
            });
            let merging = MERGE.load();
            let progress = self.merge_progress.read();
            if merging && progress.total > 0 {
                let index = (progress.processed + 1).min(progress.total);
                let mut label = format!("合并中 {index}/{}", progress.total);
                if let Some(percent) = progress.current_percent {
                    label.push_str(&format!("（当前文件 {percent}%）"));
                }
                ui.label(label);
                let percent = progress.percent().min(99);
                ui.add(egui::ProgressBar::new(percent as f32 / 100.0).text(format!("{percent}%")));
            } else if let Some(error) = &progress.error {
                ui.label("部分或全部合并失败（悬停查看最近一次错误）")
                    .on_hover_text(error);
            } else if progress.total > 0 && progress.processed == progress.total {
                ui.label("合并完成");
                ui.add(egui::ProgressBar::new(1.0).text("100%"));
            } else {
                ui.label("合并结束");
            }
        });
    }
}
