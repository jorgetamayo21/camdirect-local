//! Graba una traza de temporización del stream: hora de llegada y cabecera RTP
//! de cada paquete. No guarda vídeo ni audio, solo tiempos y tamaños.
//!
//! cargo run -p cam-core --example record_trace -- --stream 12 --seconds 300 [--out traza.csv]
//!
//! Formato CSV (`#` = comentario):
//!   arrival_us,pt,seq,rtp_ts,bytes,aac_samples
//! `arrival_us` es tiempo monotónico desde el inicio de la grabación.
//! `aac_samples` cuenta muestras AAC del payload (0 en vídeo/control).
//! Una línea `# reconnect arrival_us=N` marca una reconexión.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cam_core::adts::AdtsHeader;
use cam_core::config::CameraConfig;
use cam_core::stream::CameraStream;

const AAC_FRAME_SAMPLES: usize = 1024;

struct Args {
    stream: u16,
    seconds: u64,
    out: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        stream: 12,
        seconds: 300,
        out: None,
    };
    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        let mut value = || iter.next().ok_or(format!("falta valor para {flag}"));
        match flag.as_str() {
            "--stream" => args.stream = value()?.parse().map_err(|_| "stream inválido")?,
            "--seconds" => args.seconds = value()?.parse().map_err(|_| "seconds inválido")?,
            "--out" => args.out = Some(PathBuf::from(value()?)),
            other => return Err(format!("argumento desconocido: {other}")),
        }
    }
    Ok(args)
}

fn aac_samples(payload: &[u8]) -> usize {
    let mut offset = 0;
    let mut samples = 0;
    while offset < payload.len() {
        match AdtsHeader::parse(&payload[offset..]) {
            Ok(header) => {
                samples += AAC_FRAME_SAMPLES;
                offset += header.frame_length;
            }
            Err(_) => break,
        }
    }
    samples
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args()?;
    let env_path = std::env::var("CAM_ENV")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".config/wifi_cam.env")
        });
    let mut config = CameraConfig::from_env_file(&env_path)?;
    config.stream = args.stream;

    let unix = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let out = args
        .out
        .unwrap_or_else(|| PathBuf::from(format!("traces/trace-{}-{unix}.csv", args.stream)));
    if let Some(parent) = out.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut writer = BufWriter::new(File::create(&out)?);
    writeln!(writer, "# camdirect trace v1")?;
    writeln!(
        writer,
        "# stream={} seconds={} unix={unix}",
        args.stream, args.seconds
    )?;

    let start = Instant::now();
    let deadline = Duration::from_secs(args.seconds);
    let mut packets = 0_u64;
    let mut reconnects = 0_u64;
    let mut header_written = false;
    let mut last_report = Instant::now();

    while start.elapsed() < deadline {
        let mut stream = match CameraStream::open(&config) {
            Ok(stream) => stream,
            Err(err) => {
                eprintln!("abrir stream: {err}; reintento en 2 s");
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        if !header_written {
            writeln!(
                writer,
                "# video_pt={} audio_pt={}",
                stream.info.video_pt,
                stream.info.audio_pt.map_or(-1, i32::from)
            )?;
            writeln!(writer, "arrival_us,pt,seq,rtp_ts,bytes,aac_samples")?;
            header_written = true;
        } else {
            reconnects += 1;
            writeln!(
                writer,
                "# reconnect arrival_us={}",
                start.elapsed().as_micros()
            )?;
        }
        let audio_pt = stream.info.audio_pt;
        while start.elapsed() < deadline {
            let packet = match stream.recv() {
                Ok(packet) => packet,
                Err(err) => {
                    eprintln!("stream: {err}; reconectando");
                    break;
                }
            };
            let arrival = start.elapsed().as_micros();
            let samples = if Some(packet.payload_type) == audio_pt {
                aac_samples(&packet.payload)
            } else {
                0
            };
            writeln!(
                writer,
                "{arrival},{},{},{},{},{samples}",
                packet.payload_type,
                packet.sequence,
                packet.timestamp,
                packet.payload.len()
            )?;
            packets += 1;
            if last_report.elapsed() >= Duration::from_secs(10) {
                eprintln!(
                    "{:>4} s: paquetes={packets} reconexiones={reconnects}",
                    start.elapsed().as_secs()
                );
                last_report = Instant::now();
            }
        }
    }
    writer.flush()?;
    eprintln!(
        "traza: {} paquetes={packets} reconexiones={reconnects}",
        out.display()
    );
    Ok(())
}
