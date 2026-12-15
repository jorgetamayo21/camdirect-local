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
    skipped: u64,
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
        Self::from_reader(Box::new(response.into_reader()))
    }

    /// Lee la cabecera SDP de un cuerpo `/livestream/NN` ya abierto.
    pub fn from_reader(reader: Box<dyn Read + Send>) -> Result<Self> {
        let mut reader = BufReader::with_capacity(512, reader);
        let info = read_sdp(&mut reader)?;
        Ok(Self {
            reader,
            info,
            skipped: 0,
        })
    }

    /// Paquetes descartados por RTP inválido desde que se abrió el stream.
    pub fn skipped_packets(&self) -> u64 {
        self.skipped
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
            // La trama está bien delimitada: un RTP inválido se descarta sin
            // perder la sincronía ni la conexión.
            match RtpPacket::parse(&packet) {
                Ok(packet) => return Ok(packet),
                Err(_) => self.skipped = self.skipped.saturating_add(1),
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn frame(rtp: &[u8]) -> Vec<u8> {
        let mut data = vec![0x24, 0, 0, 0];
        data.extend_from_slice(&(rtp.len() as u32).to_be_bytes());
        data.extend_from_slice(rtp);
        data
    }

    fn stream(body: Vec<u8>) -> CameraStream {
        let mut data = b"Session: 8\r\nm=video 96 H264/90000/640/360\r\n\r\n".to_vec();
        data.extend(body);
        CameraStream::from_reader(Box::new(Cursor::new(data))).expect("sdp")
    }

    #[test]
    fn skips_invalid_rtp_without_losing_sync() {
        let mut body = frame(&[0x00; 12]);
        body.extend(frame(&[0x80, 96, 0, 7, 0, 0, 0, 1, 0, 0, 0, 0, 0xAB]));
        let mut stream = stream(body);
        let packet = stream.recv().expect("rtp");
        assert_eq!(packet.sequence, 7);
        assert_eq!(packet.payload, [0xAB]);
        assert_eq!(stream.skipped_packets(), 1);
    }

    #[test]
    fn bad_frame_marker_is_an_error() {
        let mut stream = stream(vec![0x00; 8]);
        assert!(matches!(stream.recv(), Err(Error::Protocol(_))));
    }
}
