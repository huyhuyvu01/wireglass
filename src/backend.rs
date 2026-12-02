use crate::protocol::{self, Command, Event, MAX_VIDEO, State, Video};
use anyhow::{Context, Result, anyhow, ensure};
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use serde::{Deserialize, Serialize};
use smallvec::smallvec;
use std::{
    io::{BufReader, BufWriter},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command as Process, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
};

pub struct Picture {
    pub session: u32,
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub display_size: (u32, u32),
    pub rotation: i16,
    pub codec: String,
    pub codec_profile: String,
}

#[derive(Default)]
pub struct Updates {
    pub events: Vec<Event>,
    pub latest: Option<Picture>,
    pub failure: Option<String>,
}

struct Mailbox {
    updates: Mutex<Updates>,
    wake: async_channel::Sender<()>,
}

impl Mailbox {
    fn update(&self, change: impl FnOnce(&mut Updates)) {
        change(&mut self.updates.lock().unwrap());
        let _ = self.wake.try_send(());
    }
}

pub struct Backend {
    pub commands: mpsc::Sender<Command>,
    mailbox: Arc<Mailbox>,
    pub wake: async_channel::Receiver<()>,
}

impl Backend {
    pub fn launch(demo: bool, trace: bool, device: Option<&str>) -> Result<Self> {
        let root = std::env::var_os("WIREGLASS_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        let python = std::env::var_os("WIREGLASS_PYTHON")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                root.join(if cfg!(windows) {
                    ".venv/Scripts/python.exe"
                } else {
                    ".venv/bin/python"
                })
            });
        let script = root.join("sidecar/backend.py");
        let mut process = child_process(&python, &script);
        if demo {
            process.arg("--demo");
        }
        if let Some(device) = device {
            process.arg(format!("--device={device}"));
        }
        let mut child = process.spawn().with_context(|| {
            format!(
                "Could not launch Python at {}. Follow the dependency setup in README.md.",
                python.display()
            )
        })?;
        let mut input = BufWriter::new(child.stdin.take().expect("piped stdin"));
        let output = BufReader::new(child.stdout.take().expect("piped stdout"));
        let (commands, outgoing) = mpsc::channel::<Command>();
        let (wake_sender, wake) = async_channel::bounded(1);
        let mailbox = Arc::new(Mailbox {
            updates: Mutex::default(),
            wake: wake_sender,
        });
        let command_mailbox = mailbox.clone();
        thread::spawn(move || {
            for command in outgoing {
                if let Err(error) = protocol::write(&mut input, &command, command.payload()) {
                    command_mailbox.update(|pending| pending.failure = Some(error.to_string()));
                    break;
                }
            }
        });

        let reader_mailbox = mailbox.clone();
        thread::spawn(move || {
            let result = read_backend(output, &python, &root, &reader_mailbox, trace);
            let _ = child.kill();
            let _ = child.wait();
            if let Err(error) = result {
                reader_mailbox.update(|pending| {
                    if !pending.events.iter().any(
                        |event| matches!(event, Event::Error { stage, .. } if stage == "backend"),
                    ) {
                        pending.failure = Some(format!("{error:#}"));
                    }
                });
            }
        });
        Ok(Self {
            commands,
            mailbox,
            wake,
        })
    }

    pub fn drain(&self) -> Updates {
        std::mem::take(&mut self.mailbox.updates.lock().unwrap())
    }
}

fn child_process(python: &Path, script: &Path) -> Process {
    let mut process = Process::new(python);
    process
        .arg("-u")
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    process
}

fn read_backend(
    mut output: BufReader<ChildStdout>,
    python: &Path,
    root: &Path,
    mailbox: &Mailbox,
    trace: bool,
) -> Result<()> {
    let mut decoder = None;
    let mut epoch = 0_u64;
    let mut first_picture = true;
    let mut last_rotation = None;
    let mut hello = false;
    while let Some((mut event, payload)) = protocol::read::<Event>(&mut output, MAX_VIDEO)? {
        if !hello {
            ensure!(
                matches!(&event, Event::Hello { .. }),
                "backend did not send a protocol handshake"
            );
            hello = true;
        }
        if let Event::Video(video) = event {
            ensure!(video.format == "annex_b", "unsupported video framing");
            if decoder.is_none() {
                decoder = Some(Decoder::launch(python, &root.join("sidecar/decode.py"))?);
            }
            if let Some(picture) = decoder.as_mut().unwrap().decode(&video, epoch, &payload)? {
                if trace && (first_picture || last_rotation != Some(picture.rotation)) {
                    eprintln!(
                        "picture session={} codec={} profile={} {}x{} applied_rotation={} rtp={}",
                        picture.session,
                        picture.codec,
                        picture.codec_profile,
                        picture.width,
                        picture.height,
                        picture.rotation,
                        video.rtp_timestamp
                    );
                }
                first_picture = false;
                last_rotation = Some(picture.rotation);
                mailbox.update(|pending| pending.latest = Some(picture));
            }
            continue;
        }
        if let Event::Clipboard { text, .. } = &mut event {
            ensure!(
                payload.len() <= protocol::MAX_CLIPBOARD,
                "clipboard reply exceeds the size limit"
            );
            if !payload.is_empty() {
                *text = Some(String::from_utf8(payload).context("clipboard reply is not UTF-8")?);
            }
        } else {
            ensure!(payload.is_empty(), "unexpected payload on a control event");
        }
        let reset = matches!(
            event,
            Event::State {
                state: State::Connecting | State::WaitingUsb | State::Stopped,
                ..
            }
        ) || matches!(&event, Event::Error { stage, .. } if stage == "setup" || stage == "backend");
        if reset {
            epoch += 1;
            first_picture = true;
        }
        if trace {
            match &event {
                Event::Devices { devices, .. } => eprintln!("USB devices: {}", devices.len()),
                Event::Clipboard {
                    session, request, ..
                } => {
                    eprintln!("clipboard reply session={session} request={request}");
                }
                _ => eprintln!("{event:?}"),
            }
        }
        let terminal_error = matches!(&event, Event::Error { stage, .. } if stage == "backend");
        mailbox.update(|pending| {
            if reset || matches!(event, Event::Rotation { .. }) {
                pending.latest = None;
            }
            pending.events.push(event);
        });
        if terminal_error {
            return Ok(());
        }
    }
    Err(anyhow!(
        "The Python backend closed its connection. Restart Wireglass to retry."
    ))
}

struct Decoder {
    child: Child,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
}

#[derive(Serialize)]
struct DecodeRequest<'a> {
    #[serde(flatten)]
    video: &'a Video,
    epoch: u64,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum DecodeReply {
    Picture {
        width: u32,
        height: u32,
        display_width: u32,
        display_height: u32,
        rotation: i16,
    },
    Decoded,
}

impl Decoder {
    fn launch(python: &Path, script: &Path) -> Result<Self> {
        let mut child = child_process(python, script)
            .spawn()
            .context("could not start the video decoder")?;
        let input = BufWriter::new(child.stdin.take().expect("piped stdin"));
        let output = BufReader::new(child.stdout.take().expect("piped stdout"));
        Ok(Self {
            child,
            input,
            output,
        })
    }

    fn decode(&mut self, video: &Video, epoch: u64, bytes: &[u8]) -> Result<Option<Picture>> {
        protocol::write(&mut self.input, DecodeRequest { video, epoch }, bytes)?;
        let mut latest = None;
        while let Some((reply, raw)) = protocol::read::<DecodeReply>(&mut self.output, MAX_VIDEO)? {
            match reply {
                DecodeReply::Decoded => return Ok(latest),
                DecodeReply::Picture {
                    width,
                    height,
                    display_width,
                    display_height,
                    rotation,
                } => {
                    ensure!(
                        (1..=1600).contains(&width)
                            && (1..=1600).contains(&height)
                            && display_width > 0
                            && display_height > 0
                            && raw.len() == width as usize * height as usize * 4,
                        "invalid decoded frame dimensions"
                    );
                    let rgba =
                        RgbaImage::from_raw(width, height, raw).context("invalid pixel buffer")?;
                    let image = Arc::new(RenderImage::new(smallvec![Frame::new(rgba)]));
                    latest = Some(Picture {
                        session: video.session,
                        image,
                        width,
                        height,
                        display_size: (display_width, display_height),
                        rotation,
                        codec: video.codec.clone(),
                        codec_profile: video.codec_profile.clone(),
                    });
                }
            }
        }
        Err(anyhow!(
            "The video decoder exited. Check the PyAV and Pillow setup in README.md."
        ))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
