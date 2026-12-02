use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Read, Write};

const VERSION: u8 = 1;
const MAX_HEADER: usize = 64 * 1024;
pub const MAX_VIDEO: usize = 16 * 1024 * 1024;
pub const MAX_CLIPBOARD: usize = 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Envelope<T> {
    v: u8,
    #[serde(flatten)]
    pub message: T,
}

pub fn read<T: DeserializeOwned>(
    source: &mut impl Read,
    max_payload: usize,
) -> Result<Option<(T, Vec<u8>)>> {
    let mut prefix = [0; 8];
    if source.read(&mut prefix[..1])? == 0 {
        return Ok(None);
    }
    source.read_exact(&mut prefix[1..])?;
    let header_size = u32::from_be_bytes(prefix[..4].try_into().unwrap()) as usize;
    let payload_size = u32::from_be_bytes(prefix[4..].try_into().unwrap()) as usize;
    ensure!(
        (1..=MAX_HEADER).contains(&header_size) && payload_size <= max_payload,
        "message exceeds framing limits"
    );
    let mut header = vec![0; header_size];
    source.read_exact(&mut header)?;
    let header: Envelope<T> = serde_json::from_slice(&header).context("invalid message header")?;
    ensure!(
        header.v == VERSION,
        "unsupported protocol version {}",
        header.v
    );
    let mut payload = vec![0; payload_size];
    source.read_exact(&mut payload)?;
    Ok(Some((header.message, payload)))
}

pub fn write<T: Serialize>(target: &mut impl Write, message: T, payload: &[u8]) -> Result<()> {
    let header = serde_json::to_vec(&Envelope {
        v: VERSION,
        message,
    })?;
    ensure!(
        header.len() <= MAX_HEADER && payload.len() <= MAX_VIDEO,
        "message exceeds framing limits"
    );
    target.write_all(&(header.len() as u32).to_be_bytes())?;
    target.write_all(&(payload.len() as u32).to_be_bytes())?;
    target.write_all(&header)?;
    target.write_all(payload)?;
    target.flush()?;
    Ok(())
}

#[derive(Clone, Debug, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub product: Option<String>,
    pub os_version: Option<String>,
    pub os_build: Option<String>,
    pub trusted: Option<bool>,
}

impl Device {
    pub fn is_tablet(&self) -> bool {
        self.product
            .as_deref()
            .unwrap_or(&self.name)
            .starts_with("iPad")
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Touch {
    Down,
    Move,
    Up,
    Cancel,
}

pub type TouchPath = [(u16, u16); 2];

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    Press,
    Down,
    Up,
    Cancel,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    Start {
        session: u32,
        device: String,
        dim_on_connect: bool,
    },
    Stop {
        session: u32,
    },
    Touch {
        session: u32,
        phase: Touch,
        x: u16,
        y: u16,
    },
    Swipe {
        session: u32,
        start: (u16, u16),
        end: (u16, u16),
    },
    Pinch {
        session: u32,
        fingers: [TouchPath; 2],
    },
    Keyboard {
        session: u32,
        usages: Vec<u8>,
    },
    SelectAll {
        session: u32,
    },
    ClipboardRead {
        session: u32,
        request: u64,
        copy: bool,
    },
    ClipboardWrite {
        session: u32,
        request: u64,
        paste: bool,
        #[serde(skip)]
        text: String,
    },
    Back {
        session: u32,
    },
    Home {
        session: u32,
    },
    AppSwitcher {
        session: u32,
    },
    Power {
        session: u32,
        phase: Power,
    },
    Rotate {
        session: u32,
        direction: &'static str,
    },
}

impl Command {
    pub fn payload(&self) -> &[u8] {
        match self {
            Self::ClipboardWrite { text, .. } => text.as_bytes(),
            _ => &[],
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Video {
    pub session: u32,
    pub codec: String,
    pub codec_profile: String,
    pub format: String,
    pub keyframe: bool,
    pub rtp_timestamp: u32,
    pub received_us: u64,
    pub rotation: i16,
    pub display_width: u32,
    pub display_height: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Connecting,
    TrustRequired,
    DeveloperModeRequired,
    PreparingImage,
    WaitingUsb,
    Live,
    Stopped,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Hello {
        backend: String,
    },
    Devices {
        devices: Vec<Device>,
        service_error: Option<String>,
    },
    State {
        session: u32,
        state: State,
        message: Option<String>,
        codec_profile: Option<String>,
    },
    Rotation {
        session: u32,
        degrees: i16,
        width: u32,
        height: u32,
    },
    Video(Video),
    Clipboard {
        session: u32,
        request: u64,
        error: Option<String>,
        #[serde(skip)]
        text: Option<String>,
    },
    Error {
        session: Option<u32>,
        stage: String,
        code: String,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_an_access_unit() {
        let mut wire = Vec::new();
        let header = serde_json::json!({"type": "video", "session": 4, "codec": "hevc",
            "codec_profile": "hev1.1.6.L150.B0", "format": "annex_b", "keyframe": true,
            "rtp_timestamp": 4294967295_u64, "received_us": 123, "rotation": -90,
            "display_width": 1284, "display_height": 2778});
        write(&mut wire, header, &[0, 0, 0, 1, 64]).unwrap();
        let (message, payload) = read::<Event>(&mut wire.as_slice(), MAX_VIDEO)
            .unwrap()
            .unwrap();
        let Event::Video(video) = message else {
            panic!("expected video")
        };
        assert_eq!(video.rtp_timestamp, u32::MAX);
        assert_eq!(video.rotation, -90);
        assert_eq!(payload, [0, 0, 0, 1, 64]);
    }

    #[test]
    fn rejects_truncation_and_excess_lengths() {
        assert!(read::<Event>(&mut [0, 1].as_slice(), MAX_VIDEO).is_err());
        assert!(read::<Event>(&mut [0, 1, 0, 1, 0, 0, 0, 0].as_slice(), MAX_VIDEO).is_err());
        assert!(
            read::<Event>(&mut [].as_slice(), MAX_VIDEO)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn clipboard_text_travels_outside_the_header() {
        let text = "Điện thoại 📝\n".repeat(8192);
        let command = Command::ClipboardWrite {
            session: 1,
            request: 7,
            paste: true,
            text: text.clone(),
        };
        let mut wire = Vec::new();
        write(&mut wire, &command, command.payload()).unwrap();
        let (header, payload) = read::<serde_json::Value>(&mut wire.as_slice(), MAX_CLIPBOARD)
            .unwrap()
            .unwrap();
        assert_eq!(
            header,
            serde_json::json!({"type": "clipboard_write", "session": 1, "request": 7, "paste": true})
        );
        assert_eq!(String::from_utf8(payload).unwrap(), text);
    }
}
