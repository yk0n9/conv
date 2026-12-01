use anyhow::Context;
use crossbeam::atomic::AtomicCell;
use std::fs;
use std::path::Path;

use crate::ffmpeg_merge::{encode, VideoEncoderError};

pub static MERGE: AtomicCell<bool> = AtomicCell::new(false);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Encoder {
    #[default]
    Auto,
    Nvidia,
    Amd,
    VideoToolbox,
    Cpu,
}

impl Encoder {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Nvidia,
        Self::Amd,
        Self::VideoToolbox,
        Self::Cpu,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Nvidia => "NVIDIA NVENC",
            Self::Amd => "AMD AMF",
            Self::VideoToolbox => "Apple VideoToolbox (macOS)",
            Self::Cpu => "CPU (libx264)",
        }
    }

    pub(crate) fn native_name(self) -> &'static str {
        match self {
            Self::Nvidia => "h264_nvenc",
            Self::Amd => "h264_amf",
            Self::VideoToolbox => "h264_videotoolbox",
            Self::Cpu => "libx264",
            Self::Auto => unreachable!("automatic selection uses individual encoders"),
        }
    }
}

pub fn merge<F: FnMut(Option<u8>)>(
    audio: &Path,
    image: &Path,
    subtitle: &Path,
    output: &Path,
    encoder: Encoder,
    mut report_progress: F,
) -> anyhow::Result<()> {
    ffmpeg_next::init().context("初始化 FFmpeg")?;
    let staged_output = output.with_file_name(format!(".conv-{}.mp4", nanoid::nanoid!()));
    let encoders: &[Encoder] = match encoder {
        Encoder::Auto if cfg!(target_os = "macos") => &[Encoder::VideoToolbox, Encoder::Cpu],
        Encoder::Auto => &[Encoder::Nvidia, Encoder::Amd, Encoder::Cpu],
        _ => std::slice::from_ref(&encoder),
    };

    let result = (|| {
        for (index, encoder) in encoders.iter().enumerate() {
            report_progress(None);
            match encode(
                audio,
                image,
                subtitle,
                &staged_output,
                *encoder,
                &mut report_progress,
            ) {
                Ok(()) => return fs::rename(&staged_output, output).context("无法保存输出视频"),
                Err(error) if error.is::<VideoEncoderError>() && index + 1 < encoders.len() => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("合并失败（{}）", encoder.label()))
                }
            }
        }
        unreachable!("at least one encoder is always selected")
    })();

    if result.is_err() {
        let _ = fs::remove_file(&staged_output);
    }
    result
}
