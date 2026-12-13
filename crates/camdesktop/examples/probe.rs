use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cam_core::adts::AdtsHeader;
use cam_core::clock::RtpClock;
use cam_core::config::CameraConfig;
use cam_core::h264::to_annexb;
use cam_core::stream::CameraStream;
use ffmpeg_next::{Packet, codec, decoder, frame};

const TARGET_FRAMES: usize = 100;
const TIMEOUT: Duration = Duration::from_secs(30);

fn main() -> Result<()> {
    let env_path = std::env::var("CAM_ENV")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".config/wifi_cam.env")
        });
    let config = CameraConfig::from_env_file(&env_path)
        .with_context(|| format!("config {}", env_path.display()))?;
    let mut stream = CameraStream::open(&config).context("abrir stream")?;
    println!(
        "conectado: video_pt={} audio_pt={:?}",
        stream.info.video_pt, stream.info.audio_pt
    );

    ffmpeg_next::init().context("ffmpeg init")?;
    let mut video_decoder = build_video_decoder()?;
    let mut audio_decoder: Option<decoder::Audio> = None;
    let mut clock = RtpClock::new(1_000_000);

    let mut video_frames = 0_usize;
    let mut audio_frames = 0_usize;
    let mut video_size = None;
    let mut video_pts = (None, None);
    let mut audio_info = None;
    let mut audio_pts = (None, None);
    let deadline = Instant::now() + TIMEOUT;

    while (video_frames < TARGET_FRAMES || audio_frames < TARGET_FRAMES)
        && Instant::now() < deadline
    {
        let packet = stream.recv().context("leer paquete")?;
        if packet.payload_type == stream.info.video_pt {
            let pts = clock.pts_us(packet.timestamp);
            let data = to_annexb(&packet.payload);
            let frames = decode_video(&mut video_decoder, data.as_ref(), pts)?;
            for (width, height, timestamp) in frames {
                video_size = Some((width, height));
                video_pts = (video_pts.0.or(Some(timestamp)), Some(timestamp));
                video_frames += 1;
            }
        } else if Some(packet.payload_type) == stream.info.audio_pt {
            let pts = clock.pts_us(packet.timestamp);
            let header = match AdtsHeader::parse(&packet.payload) {
                Ok(header) => header,
                Err(err) => {
                    eprintln!("ADTS: {err}");
                    continue;
                }
            };
            if audio_decoder.is_none() {
                audio_decoder = Some(build_audio_decoder(&header)?);
            }
            let raw = header.raw_payload(&packet.payload);
            let frames = decode_audio(audio_decoder.as_mut().expect("audio"), raw, pts)?;
            for (rate, channels, timestamp) in frames {
                audio_info = Some((rate, channels));
                audio_pts = (audio_pts.0.or(Some(timestamp)), Some(timestamp));
                audio_frames += 1;
            }
        }
    }

    let Some((width, height)) = video_size else {
        bail!("sin frames de vídeo");
    };
    println!(
        "video: {width}x{height} frames={video_frames} pts={:?}..{:?}",
        video_pts.0, video_pts.1
    );
    if let Some((rate, channels)) = audio_info {
        println!(
            "audio: {rate} Hz channels={channels} frames={audio_frames} pts={:?}..{:?}",
            audio_pts.0, audio_pts.1
        );
    } else {
        println!("audio: sin frames");
    }
    if video_frames < TARGET_FRAMES || audio_frames < TARGET_FRAMES {
        bail!("objetivo incompleto: video={video_frames} audio={audio_frames}");
    }
    Ok(())
}

fn build_video_decoder() -> Result<decoder::Video> {
    let codec = decoder::find(codec::Id::H264).context("decoder H264 no disponible")?;
    let mut context = codec::Context::new_with_codec(codec);
    context.set_time_base((1, 1_000_000));
    context.decoder().video().context("abrir decoder H264")
}

fn build_audio_decoder(header: &AdtsHeader) -> Result<decoder::Audio> {
    let codec = decoder::find(codec::Id::AAC).context("decoder AAC no disponible")?;
    let mut context = codec::Context::new_with_codec(codec);
    context.set_extradata(Some(header.audio_specific_config()));
    context.set_time_base((1, 1_000_000));
    context.decoder().audio().context("abrir decoder AAC")
}

fn decode_video(
    decoder: &mut decoder::Video,
    data: &[u8],
    pts: i64,
) -> Result<Vec<(u32, u32, i64)>> {
    let mut packet = Packet::copy(data);
    packet.set_pts(Some(pts));
    packet.set_dts(Some(pts));
    decoder.send_packet(&packet).context("send H264")?;
    let mut output = frame::Video::empty();
    let mut frames = Vec::new();
    loop {
        match decoder.receive_frame(&mut output) {
            Ok(()) => frames.push((
                output.width(),
                output.height(),
                output.timestamp().unwrap_or(-1),
            )),
            Err(ffmpeg_next::Error::Other { .. }) => break,
            Err(ffmpeg_next::Error::Eof) => break,
            Err(err) => return Err(err).context("receive H264"),
        }
    }
    Ok(frames)
}

fn decode_audio(
    decoder: &mut decoder::Audio,
    data: &[u8],
    pts: i64,
) -> Result<Vec<(u32, u16, i64)>> {
    let mut packet = Packet::copy(data);
    packet.set_pts(Some(pts));
    packet.set_dts(Some(pts));
    decoder.send_packet(&packet).context("send AAC")?;
    let mut output = frame::Audio::empty();
    let mut frames = Vec::new();
    loop {
        match decoder.receive_frame(&mut output) {
            Ok(()) => frames.push((
                output.rate(),
                output.channels(),
                output.timestamp().unwrap_or(-1),
            )),
            Err(ffmpeg_next::Error::Other { .. }) => break,
            Err(ffmpeg_next::Error::Eof) => break,
            Err(err) => return Err(err).context("receive AAC"),
        }
    }
    Ok(frames)
}
