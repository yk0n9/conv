use anyhow::{ensure, Context};
use crossbeam::atomic::AtomicCell;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

pub static MERGE: AtomicCell<bool> = AtomicCell::new(false);

const NVENC: &[&str] = &[
    "-c:v",
    "h264_nvenc",
    "-preset",
    "p4",
    "-rc",
    "vbr",
    "-cq",
    "21",
    "-b:v",
    "0",
];
const AMF: &[&str] = &[
    "-c:v", "h264_amf", "-quality", "balanced", "-rc", "cqp", "-qp_i", "19", "-qp_p", "21",
];
const VIDEOTOOLBOX: &[&str] = &["-c:v", "h264_videotoolbox", "-allow_sw", "0", "-b:v", "4M"];
const SOFTWARE: &[&str] = &["-c:v", "libx264", "-preset", "veryfast", "-crf", "21"];

static NVENC_AVAILABLE: LazyLock<bool> = LazyLock::new(|| encoder_available(NVENC));
static AMF_AVAILABLE: LazyLock<bool> = LazyLock::new(|| encoder_available(AMF));
static VIDEOTOOLBOX_AVAILABLE: LazyLock<bool> = LazyLock::new(|| encoder_available(VIDEOTOOLBOX));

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

    fn options(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Auto => None,
            Self::Nvidia => Some(NVENC),
            Self::Amd => Some(AMF),
            Self::VideoToolbox => Some(VIDEOTOOLBOX),
            Self::Cpu => Some(SOFTWARE),
        }
    }
}

fn ffmpeg() -> Command {
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    command
}

fn encoder_available(options: &[&str]) -> bool {
    // Listing encoders does not check whether the driver can actually encode.
    ffmpeg()
        .args([
            "-f",
            "lavfi",
            "-i",
            "color=s=640x360:r=30",
            "-frames:v",
            "1",
            "-pix_fmt",
            "yuv420p",
        ])
        .args(options)
        .args(["-f", "null", "-"])
        .output()
        .is_ok_and(|result| result.status.success())
}

fn quote_filter_value(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn merge(
    audio: &Path,
    image: &Path,
    subtitle: &Path,
    output: &Path,
    encoder: Encoder,
) -> anyhow::Result<()> {
    let subtitle = subtitle.to_str().context("字幕路径不是有效的 UTF-8")?;
    // FFmpeg parses the filtergraph first and the subtitles options second.
    let subtitle_options = format!("filename={}", quote_filter_value(subtitle));
    let filter = format!(
        "scale=-2:'min(1080,trunc(ih/2)*2)',format=yuv420p,\
         loop=loop=-1:size=1:start=0,setpts=N/(30*TB),subtitles={}",
        quote_filter_value(&subtitle_options)
    );
    let staged_output = output.with_file_name(format!(".conv-{}.mp4", nanoid::nanoid!()));
    let encode = |options: &[&str]| -> anyhow::Result<()> {
        let result = ffmpeg()
            .args(["-y", "-xerror", "-framerate", "30", "-i"])
            .arg(image)
            .arg("-i")
            .arg(audio)
            .args(["-map", "0:v:0", "-map", "1:a:0", "-vf"])
            .arg(&filter)
            .args(options)
            .args([
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-shortest",
                "-movflags",
                "+faststart",
            ])
            .arg(&staged_output)
            .output()
            .context("无法启动 FFmpeg")?;
        ensure!(
            result.status.success(),
            "FFmpeg 编码失败 ({}): {}",
            result.status,
            String::from_utf8_lossy(&result.stderr).trim()
        );
        Ok(())
    };

    let result = if let Some(options) = encoder.options() {
        encode(options).with_context(|| format!("{} 编码失败", encoder.label()))
    } else {
        let hardware_encoded = if cfg!(target_os = "macos") {
            *VIDEOTOOLBOX_AVAILABLE && encode(VIDEOTOOLBOX).is_ok()
        } else {
            (*NVENC_AVAILABLE && encode(NVENC).is_ok()) || (*AMF_AVAILABLE && encode(AMF).is_ok())
        };
        if hardware_encoded {
            Ok(())
        } else {
            encode(SOFTWARE).context("CPU (libx264) 编码失败")
        }
    }
    .and_then(|()| fs::rename(&staged_output, output).context("无法保存输出视频"));

    if result.is_err() {
        let _ = fs::remove_file(&staged_output);
    }
    result
}
