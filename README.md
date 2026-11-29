# Conv

使用FFmpeg合并音频，图片和字幕生成视频的工具

### 使用
下载[FFmpeg](https://github.com/BtbN/FFmpeg-Builds/releases/latest)并设置环境变量(ffmpeg/bin)

可在「视频编码」下拉框选择自动、NVIDIA NVENC、AMD AMF、Apple VideoToolbox（仅 macOS）或 CPU（`libx264`）。自动模式在 macOS 尝试 VideoToolbox，在其他系统依次尝试 NVENC 和 AMF，硬件编码失败时回退到 CPU。手动选择时，编码失败会在界面提示。

硬件编码需要 FFmpeg 包含对应编码器且显卡驱动可用；字幕烧录需要 FFmpeg 包含 `libass`。

注意：png图片尺寸不要过大，保持在1MB - 2MB

Scoop:
```
scoop install ffmpeg
```

macOS（Homebrew）：`brew install ffmpeg`

运行 `conv.exe`（Windows），或执行 `cargo run --release`（macOS）。

### 构建
安装

[Rustup](https://rustup.rs/)

[C++ 构建工具](https://visualstudio.microsoft.com/visual-cpp-build-tools/)（Windows）

Scoop:
```
scoop install rustup
```
