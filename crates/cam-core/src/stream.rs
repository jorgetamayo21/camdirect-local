use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

use crate::config::CameraConfig;
use crate::error::{Error, Result};
use crate::rtp::RtpPacket;
use crate::sdp::SdpInfo;

const MAX_PACKET_SIZE: u32 = 16 * 1024 * 1024;

pub struct CameraStream {
    reader: BufReader<Box<dyn Read + Send>>,
    pub info: SdpInfo,
}

impl CameraStream {
    pub fn open(config: &CameraConfig) -> Result<Self> {
        let agent = ureq::AgentBuilder::new()
            .timeout_read(Duration::from_secs(4))
            .build();
        let response = agent
            .get(&config.stream_url())
            .set("Authorization", &config.authorization_header())
            .call()
            .map_err(|err| Error::Http(err.to_string()))?;
        let reader: Box<dyn Read + Send> = Box::new(response.into_reader());
        let mut reader = BufReader::with_capacity(512, reader);
        let info = read_sdp(&mut reader)?;
        Ok(Self { reader, info })
    }

    pub fn recv(&mut self) -> Result<RtpPacket> {
        loop {
            let mut header = [0_u8; 8];
            self.reader.read_exact(&mut header)?;
            if header[0] != 0x24 {
                return Err(Error::Protocol(format!(
                    "trama intercalada inválida: 0x{:02x}",
                    header[0]
                )));
            }
            let size = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
            if size == 0 {
                continue;
            }
            if size > MAX_PACKET_SIZE {
                return Err(Error::Protocol(format!("paquete demasiado grande: {size}")));
            }
            let mut packet = vec![0_u8; size as usize];
            self.reader.read_exact(&mut packet)?;
            return RtpPacket::parse(&packet);
        }
    }
}

fn read_sdp<R: BufRead>(reader: &mut R) -> Result<SdpInfo> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            return Err(Error::Protocol("SDP truncado".to_string()));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        lines.push(trimmed.to_string());
        if lines.len() > 128 {
            return Err(Error::Protocol("SDP demasiado largo".to_string()));
        }
    }
    SdpInfo::parse_lines(lines.iter().map(String::as_str))
}
