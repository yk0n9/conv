use std::ffi::{CStr, CString};
use std::fmt;
use std::path::Path;
use std::ptr;

use anyhow::{bail, ensure, Context, Result};
use ffmpeg::{codec, encoder, ffi, filter, format, frame, media, ChannelLayout, Dictionary, Frame};
use ffmpeg::{Error, Packet, Rational, Rescale};
use ffmpeg_next as ffmpeg;

use crate::utils::Encoder;

const FPS: i32 = 30;
const VIDEO_TIME_BASE: Rational = Rational(1, FPS);

#[derive(Debug)]
pub(crate) struct VideoEncoderError;

impl fmt::Display for VideoEncoderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("视频编码器不可用或编码失败")
    }
}

struct Input {
    file: format::context::Input,
    decoder: codec::decoder::Opened,
    stream: usize,
    draining: bool,
}

impl Input {
    fn open(path: &Path) -> Result<Self> {
        let path = native_path(path)?;
        let mut raw_input = ptr::null_mut();
        // Use a C string rather than the wrapper's UTF-8-only path conversion.
        let status = unsafe {
            ffi::avformat_open_input(&mut raw_input, path.as_ptr(), ptr::null(), ptr::null_mut())
        };
        check(status)?;
        let mut file = unsafe { format::context::Input::wrap(raw_input) };
        check(unsafe { ffi::avformat_find_stream_info(file.as_mut_ptr(), ptr::null_mut()) })?;
        let stream = file
            .streams()
            .best(media::Type::Audio)
            .context("找不到音频流")?;
        let index = stream.index();
        let mut decoder = codec::context::Context::from_parameters(stream.parameters())?.decoder();
        decoder.set_packet_time_base(stream.time_base());
        let codec = codec::decoder::find(decoder.id()).context("找不到输入流解码器")?;
        Ok(Self {
            file,
            decoder: decoder.open_as(codec)?,
            stream: index,
            draining: false,
        })
    }

    fn next_frame(&mut self, frame: &mut Frame) -> Result<bool> {
        loop {
            match self.decoder.receive_frame(frame) {
                Ok(()) => return Ok(true),
                Err(Error::Eof) => return Ok(false),
                Err(error) if needs_input(error) && !self.draining => {}
                Err(error) => return Err(error.into()),
            }
            loop {
                let mut packet = Packet::empty();
                match packet.read(&mut self.file) {
                    Ok(()) if packet.stream() == self.stream => {
                        self.decoder.send_packet(&packet)?;
                        break;
                    }
                    Ok(()) => {}
                    Err(Error::Eof) => {
                        self.decoder.send_eof()?;
                        self.draining = true;
                        break;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        }
    }

    fn total_samples(&self, time_base: Rational) -> i64 {
        let stream = self
            .file
            .stream(self.stream)
            .expect("selected input stream");
        if stream.duration() > 0 {
            stream.duration().rescale(stream.time_base(), time_base)
        } else {
            self.file
                .duration()
                .rescale(ffmpeg::rescale::TIME_BASE, time_base)
        }
    }
}

fn needs_input(error: Error) -> bool {
    error
        == Error::Other {
            errno: ffmpeg::error::EAGAIN,
        }
}

fn native_path(path: &Path) -> Result<CString> {
    let path = std::path::absolute(path).context("无法解析文件路径")?;
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes()
    };
    #[cfg(not(unix))]
    let bytes = path
        .to_str()
        .context("文件路径不是有效的 UTF-8")?
        .as_bytes();
    CString::new(bytes).context("文件路径包含 NUL 字符")
}

fn check(status: i32) -> Result<()> {
    if status < 0 {
        Err(Error::from(status).into())
    } else {
        Ok(())
    }
}

fn open_mp4(path: &Path) -> Result<format::context::Output> {
    let path = native_path(path)?;
    let mut raw_output = ptr::null_mut();
    check(unsafe {
        ffi::avformat_alloc_output_context2(
            &mut raw_output,
            ptr::null(),
            c"mp4".as_ptr(),
            path.as_ptr(),
        )
    })?;
    let mut output = unsafe { format::context::Output::wrap(raw_output) };
    check(unsafe {
        ffi::avio_open(
            &mut (*output.as_mut_ptr()).pb,
            path.as_ptr(),
            ffi::AVIO_FLAG_WRITE,
        )
    })?;
    Ok(output)
}

fn make_filter(source: &str, args: &str, sink: &str, filters: &str) -> Result<filter::Graph> {
    let mut graph = filter::Graph::new();
    graph.add(
        &filter::find(source).context("缺少 FFmpeg 输入滤镜")?,
        "in",
        args,
    )?;
    graph.add(
        &filter::find(sink).context("缺少 FFmpeg 输出滤镜")?,
        "out",
        "",
    )?;
    graph.output("in", 0)?.input("out", 0)?.parse(filters)?;
    graph.validate()?;
    Ok(graph)
}

fn load_background(path: &Path) -> Result<frame::Video> {
    let image = image::ImageReader::open(path)?
        .with_guessed_format()?
        .decode()?
        .into_rgb8();
    let mut frame = frame::Video::empty();
    frame.set_format(format::Pixel::RGB24);
    frame.set_width(image.width());
    frame.set_height(image.height());
    frame.set_color_space(ffmpeg::color::Space::RGB);
    frame.set_color_range(ffmpeg::color::Range::JPEG);
    let status = unsafe { ffi::av_frame_get_buffer(frame.as_mut_ptr(), 0) };
    if status < 0 {
        return Err(Error::from(status).into());
    }
    let stride = frame.stride(0);
    let row_bytes = image.width() as usize * 3;
    for (row, pixels) in frame
        .data_mut(0)
        .chunks_exact_mut(stride)
        .zip(image.as_raw().chunks_exact(row_bytes))
    {
        row[..row_bytes].copy_from_slice(pixels);
    }
    Ok(frame)
}

fn make_video_filter(image: &mut frame::Video, subtitle: &Path) -> Result<filter::Graph> {
    let subtitle = native_path(subtitle)?;
    let aspect = image.aspect_ratio();
    let aspect = if aspect.0 > 0 && aspect.1 > 0 {
        aspect
    } else {
        Rational(1, 1)
    };
    let pixel: ffi::AVPixelFormat = image.format().into();
    let colorspace: ffi::AVColorSpace = image.color_space().into();
    let range: ffi::AVColorRange = image.color_range().into();
    let args = format!(
        "video_size={}x{}:pix_fmt={}:time_base=1/{FPS}:frame_rate={FPS}/1:pixel_aspect={}:colorspace={}:range={}",
        image.width(), image.height(), pixel as i32, aspect, colorspace as i32, range as i32
    );
    let mut graph = filter::Graph::new();
    graph.add(
        &filter::find("buffer").context("缺少 FFmpeg 视频输入滤镜")?,
        "in",
        &args,
    )?;
    let mut sink = graph.add(
        &filter::find("buffersink").context("缺少 FFmpeg 视频输出滤镜")?,
        "out",
        "",
    )?;
    let filter = filter::find("subtitles").context("FFmpeg 未启用 libass 字幕滤镜")?;
    // The graph owns this node. Setting the path option directly bypasses graph escaping.
    unsafe {
        let caption = ffi::avfilter_graph_alloc_filter(
            graph.as_mut_ptr(),
            filter.as_ptr(),
            c"caption".as_ptr(),
        );
        ensure!(!caption.is_null(), "无法创建字幕滤镜");
        check(ffi::av_opt_set(
            caption.cast(),
            c"filename".as_ptr(),
            subtitle.as_ptr(),
            ffi::AV_OPT_SEARCH_CHILDREN,
        ))?;
        check(ffi::avfilter_init_str(caption, ptr::null()))?;
        check(ffi::avfilter_link(caption, 0, sink.as_mut_ptr(), 0))?;
    }
    graph.output("in", 0)?.input("caption", 0)?.parse(
        "[in]scale=-2:'max(2,min(1080,trunc(ih/2)*2))',format=yuv420p,loop=loop=-1:size=1:start=0,setpts=N[caption]",
    )?;
    graph.validate()?;
    image.set_pts(Some(0));
    // The loop filter uses the duration of its single input frame.
    unsafe { (*image.as_mut_ptr()).duration = 1 };
    let mut input = graph.get("in").expect("created filter input");
    input.source().add(image)?;
    input.source().close(1)?;
    Ok(graph)
}

fn specify_channel_layout(frame: &mut frame::Audio) {
    if frame.channel_layout().is_empty() {
        frame.set_channel_layout(ChannelLayout::default(i32::from(frame.channels())));
    }
}

fn describe_layout(layout: ChannelLayout) -> Result<String> {
    let mut buffer = [0; 256];
    let length =
        unsafe { ffi::av_channel_layout_describe(&layout.0, buffer.as_mut_ptr(), buffer.len()) };
    ensure!(
        length >= 0 && (length as usize) < buffer.len(),
        "无法读取音频声道布局"
    );
    Ok(unsafe { CStr::from_ptr(buffer.as_ptr()) }
        .to_str()?
        .to_owned())
}

fn open_video_encoder(
    selected: Encoder,
    image: &frame::Video,
    flags: codec::Flags,
) -> Result<encoder::video::Encoder> {
    let codec = encoder::find_by_name(selected.native_name()).context("未编译此视频编码器")?;
    let mut video = codec::context::Context::new_with_codec(codec)
        .encoder()
        .video()?;
    video.set_flags(flags);
    video.set_width(image.width());
    video.set_height(image.height());
    video.set_format(image.format());
    video.set_aspect_ratio(image.aspect_ratio());
    video.set_colorspace(image.color_space());
    video.set_color_range(image.color_range());
    video.set_time_base(VIDEO_TIME_BASE);
    video.set_frame_rate(Some(Rational(FPS, 1)));
    let mut options = Dictionary::new();
    match selected {
        Encoder::Nvidia => {
            options.set("preset", "p4");
            options.set("rc", "vbr");
            options.set("cq", "21");
        }
        Encoder::Amd => {
            options.set("quality", "balanced");
            options.set("rc", "cqp");
            options.set("qp_i", "19");
            options.set("qp_p", "21");
        }
        Encoder::VideoToolbox => {
            options.set("allow_sw", "0");
            video.set_bit_rate(4_000_000);
        }
        Encoder::Cpu => {
            options.set("preset", "veryfast");
            options.set("crf", "21");
        }
        Encoder::Auto => unreachable!("automatic selection uses individual encoders"),
    }
    Ok(video.open_with(options)?)
}

fn open_audio_encoder(
    first: &frame::Audio,
    flags: codec::Flags,
) -> Result<encoder::audio::Encoder> {
    const AAC_RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let codec = encoder::find_by_name("aac").context("缺少 AAC 编码器")?;
    let mut audio = codec::context::Context::new_with_codec(codec)
        .encoder()
        .audio()?;
    let rate = if AAC_RATES.contains(&first.rate()) {
        first.rate()
    } else {
        48000
    };
    audio.set_flags(flags);
    audio.set_rate(rate as i32);
    audio.set_time_base((1, rate as i32));
    audio.set_format(format::Sample::F32(format::sample::Type::Planar));
    audio.set_bit_rate(192_000);
    // An arbitrary channel layout may own a channel map; copy it for the encoder.
    let status = unsafe {
        ffi::av_channel_layout_copy(
            &mut (*audio.as_mut_ptr()).ch_layout,
            &first.channel_layout().0,
        )
    };
    if status < 0 {
        return Err(Error::from(status).into());
    }
    Ok(audio.open()?)
}

fn make_audio_filter(
    first: &frame::Audio,
    encoder: &encoder::audio::Encoder,
) -> Result<filter::Graph> {
    let input_layout = describe_layout(first.channel_layout())?;
    let output_layout = describe_layout(encoder.channel_layout())?;
    ensure!(
        first.rate() > 0 && first.format() != format::Sample::None,
        "无效的音频格式"
    );
    let args = format!(
        "time_base=1/{}:sample_rate={}:sample_fmt={}:channel_layout={input_layout}",
        first.rate(),
        first.rate(),
        first.format().name()
    );
    make_filter(
        "abuffer",
        &args,
        "abuffersink",
        &format!(
            "aformat=sample_fmts=fltp:sample_rates={}:channel_layouts={output_layout}",
            encoder.rate()
        ),
    )
}

fn write_encoded(
    output: &mut format::context::Output,
    encoder: &mut encoder::Encoder,
    stream: usize,
    frame: Option<&Frame>,
    video: bool,
) -> Result<()> {
    let encode_error = |error: Error| {
        if video {
            anyhow::Error::new(error).context(VideoEncoderError)
        } else {
            anyhow::Error::new(error).context("AAC 编码失败")
        }
    };
    match frame {
        Some(frame) => encoder.send_frame(frame),
        None => encoder.send_eof(),
    }
    .map_err(encode_error)?;
    let time_base = output
        .stream(stream)
        .expect("created output stream")
        .time_base();
    let mut packet = Packet::empty();
    loop {
        match encoder.receive_packet(&mut packet) {
            Ok(()) => {}
            Err(Error::Eof) => return Ok(()),
            Err(error) if needs_input(error) => return Ok(()),
            Err(error) => return Err(encode_error(error)),
        }
        if video && packet.duration() <= 0 {
            packet.set_duration(1);
        }
        packet.set_stream(stream);
        packet.rescale_ts(encoder.time_base(), time_base);
        packet
            .write_interleaved(output)
            .context("写入 MP4 数据包")?;
    }
}

struct VideoOutput {
    stream: usize,
    encoder: encoder::video::Encoder,
    filter: filter::Graph,
    frame: frame::Video,
    frames: i64,
}

impl VideoOutput {
    fn write_until(&mut self, output: &mut format::context::Output, limit: i64) -> Result<()> {
        let mut sink = self.filter.get("out").expect("created video filter output");
        while self.frames < limit {
            if self.frames > 0 {
                sink.sink().frame(&mut self.frame).context("生成视频帧")?;
            }
            self.frame.set_pts(Some(self.frames));
            self.frame.set_kind(ffmpeg::picture::Type::None);
            unsafe { (*self.frame.as_mut_ptr()).duration = 1 };
            write_encoded(
                output,
                &mut self.encoder,
                self.stream,
                Some(&self.frame),
                true,
            )?;
            self.frames += 1;
        }
        Ok(())
    }
}

pub(crate) fn encode(
    audio: &Path,
    image: &Path,
    subtitle: &Path,
    output: &Path,
    selected: Encoder,
    report_progress: &mut impl FnMut(Option<u8>),
) -> Result<()> {
    let mut background = load_background(image).context("读取背景图片")?;
    let mut video_filter =
        make_video_filter(&mut background, subtitle).context("配置图片和字幕滤镜")?;
    let mut video_frame = frame::Video::empty();
    video_filter
        .get("out")
        .expect("created video filter output")
        .sink()
        .frame(&mut video_frame)?;
    let mut audio_input = Input::open(audio).context("打开音频")?;
    let mut input_frame = frame::Audio::empty();
    ensure!(
        audio_input
            .next_frame(&mut input_frame)
            .context("解码音频")?,
        "音频没有采样"
    );
    specify_channel_layout(&mut input_frame);

    let mut output = open_mp4(output).context("打开 MP4 输出")?;
    let flags = if output
        .format()
        .flags()
        .contains(format::Flags::GLOBAL_HEADER)
    {
        codec::Flags::GLOBAL_HEADER
    } else {
        codec::Flags::empty()
    };
    let video_encoder =
        open_video_encoder(selected, &video_frame, flags).context(VideoEncoderError)?;
    let mut audio_encoder = open_audio_encoder(&input_frame, flags).context("打开 AAC 编码器")?;
    let mut resample = make_audio_filter(&input_frame, &audio_encoder).context("配置音频重采样")?;

    let mut stream = output.add_stream_with(&video_encoder)?;
    stream.set_time_base(VIDEO_TIME_BASE);
    stream.set_avg_frame_rate((FPS, 1));
    let mut metadata = Dictionary::new();
    metadata.set("encoder", selected.native_name());
    stream.set_metadata(metadata);
    let mut video = VideoOutput {
        stream: stream.index(),
        encoder: video_encoder,
        filter: video_filter,
        frame: video_frame,
        frames: 0,
    };
    let mut stream = output.add_stream_with(&audio_encoder)?;
    stream.set_time_base(audio_encoder.time_base());
    let audio_stream = stream.index();
    let mut options = Dictionary::new();
    options.set("movflags", "+faststart");
    output
        .write_header_with(options)
        .context("写入 MP4 文件头")?;

    let total_samples = audio_input.total_samples(audio_encoder.time_base());
    let mut last_percent = 0;
    if total_samples > 0 {
        report_progress(Some(0));
    }

    let mut input_samples = 0;
    let mut audio_samples = 0;
    let mut audio_frame = frame::Audio::empty();
    let mut input_ready = true;
    let mut audio_eof = false;
    let mut source = resample.get("in").expect("created audio filter input");
    let mut sink = resample.get("out").expect("created audio filter output");
    loop {
        match sink
            .sink()
            .samples(&mut audio_frame, audio_encoder.frame_size() as usize)
        {
            Ok(()) => {}
            Err(Error::Eof) => break,
            Err(error) if needs_input(error) && !audio_eof => {
                if !input_ready
                    && !audio_input
                        .next_frame(&mut input_frame)
                        .context("解码音频")?
                {
                    source.source().close(input_samples)?;
                    audio_eof = true;
                    continue;
                }
                specify_channel_layout(&mut input_frame);
                input_frame.set_pts(Some(input_samples));
                input_samples += input_frame.samples() as i64;
                source.source().add(&input_frame)?;
                input_ready = false;
                continue;
            }
            Err(error) => return Err(error).context("读取重采样音频"),
        }

        audio_frame.set_pts(Some(audio_samples));
        audio_samples += audio_frame.samples() as i64;
        write_encoded(
            &mut output,
            &mut audio_encoder,
            audio_stream,
            Some(&audio_frame),
            false,
        )?;
        let limit = audio_samples * i64::from(FPS) / i64::from(audio_encoder.rate());
        video.write_until(&mut output, limit)?;
        if total_samples > 0 {
            let percent =
                (i128::from(audio_samples) * 100 / i128::from(total_samples)).min(99) as u8;
            if percent > last_percent {
                last_percent = percent;
                report_progress(Some(percent));
            }
        }
    }
    if audio_samples == 0 {
        bail!("音频没有采样");
    }
    video.write_until(&mut output, 1)?;
    write_encoded(&mut output, &mut audio_encoder, audio_stream, None, false)?;
    write_encoded(&mut output, &mut video.encoder, video.stream, None, true)?;
    output.write_trailer().context("写入 MP4 文件尾")?;
    // Explicitly close the native output so final I/O errors are reported before renaming.
    let status = unsafe { ffi::avio_closep(&mut (*output.as_mut_ptr()).pb) };
    if status < 0 {
        return Err(Error::from(status)).context("关闭 MP4 文件");
    }
    Ok(())
}
