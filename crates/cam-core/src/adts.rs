use crate::error::{Error, Result};

const SAMPLE_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdtsHeader {
    pub profile: u8,
    pub sample_rate_index: u8,
    pub sample_rate: u32,
    pub channels: u8,
    pub frame_length: usize,
    pub header_len: usize,
}

impl AdtsHeader {
    pub fn parse(payload: &[u8]) -> Result<Self> {
        if payload.len() < 7 {
            return Err(Error::Protocol("ADTS demasiado corto".to_string()));
        }
        if payload[0] != 0xFF || payload[1] & 0xF0 != 0xF0 {
            return Err(Error::Protocol("ADTS sync inválido".to_string()));
        }
        let protection_absent = payload[1] & 0x01 != 0;
        let profile = (payload[2] >> 6) & 0x03;
        let sample_rate_index = (payload[2] >> 2) & 0x0F;
        let channels = ((payload[2] & 0x01) << 2) | ((payload[3] >> 6) & 0x03);
        let frame_length = ((usize::from(payload[3]) & 0x03) << 11)
            | (usize::from(payload[4]) << 3)
            | (usize::from(payload[5]) >> 5);
        let header_len = if protection_absent { 7 } else { 9 };
        if usize::from(sample_rate_index) >= SAMPLE_RATES.len() {
            return Err(Error::Protocol("ADTS sample rate inválido".to_string()));
        }
        if frame_length < header_len || frame_length > payload.len() {
            return Err(Error::Protocol("ADTS frame length inválido".to_string()));
        }
        Ok(Self {
            profile,
            sample_rate_index,
            sample_rate: SAMPLE_RATES[usize::from(sample_rate_index)],
            channels,
            frame_length,
            header_len,
        })
    }

    pub fn raw_payload<'a>(&self, payload: &'a [u8]) -> &'a [u8] {
        &payload[self.header_len..self.frame_length]
    }

    pub fn audio_specific_config(&self) -> [u8; 2] {
        let object_type = u16::from(self.profile) + 1;
        let value = (object_type << 11)
            | (u16::from(self.sample_rate_index) << 7)
            | (u16::from(self.channels) << 3);
        value.to_be_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut payload = vec![0xFF, 0xF1, 0x6C, 0x40, 0x01, 0x7F, 0xFC];
        payload.extend_from_slice(&[1, 2, 3, 4]);
        payload
    }

    #[test]
    fn parses_aac_lc_8k_mono() {
        let payload = sample();
        let header = AdtsHeader::parse(&payload).expect("adts");
        assert_eq!(header.profile, 1);
        assert_eq!(header.sample_rate, 8000);
        assert_eq!(header.channels, 1);
        assert_eq!(header.frame_length, 11);
        assert_eq!(header.header_len, 7);
        assert_eq!(header.raw_payload(&payload), &[1, 2, 3, 4]);
        assert_eq!(header.audio_specific_config(), [0x15, 0x88]);
    }
}
