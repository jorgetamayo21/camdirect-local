pub mod adts;
pub mod clock;
pub mod config;
pub mod error;
pub mod h264;
pub mod ptz;
pub mod rtp;
pub mod sdp;
pub mod stream;

pub use adts::AdtsHeader;
pub use clock::{PlayoutClock, RtpClock};
pub use config::CameraConfig;
pub use error::{Error, Result};
pub use h264::to_annexb;
pub use ptz::{Axis, PtzClient};
pub use rtp::RtpPacket;
pub use sdp::SdpInfo;
pub use stream::CameraStream;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
