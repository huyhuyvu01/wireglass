use crate::protocol::{Command, MAX_CLIPBOARD};
use gpui::{App, ClipboardEntry, ClipboardItem, Global, SharedString};

#[derive(Clone, Copy)]
pub enum ClipboardShortcut {
    Copy,
    Paste,
}

impl ClipboardShortcut {
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "c" => Some(Self::Copy),
            "v" => Some(Self::Paste),
            _ => None,
        }
    }
}

#[derive(Default)]
struct ClipboardRequests(u64);

impl Global for ClipboardRequests {}

enum Transfer {
    ToPc { previous: Option<ClipboardItem> },
    ToDevice,
}

#[derive(Default)]
pub struct ClipboardBridge {
    held: [bool; 2],
    pending: Option<(u64, Transfer)>,
    pub status: Option<SharedString>,
}

impl ClipboardBridge {
    pub fn press(
        &mut self,
        shortcut: ClipboardShortcut,
        transfer_only: bool,
        session: u32,
        cx: &mut App,
    ) -> Option<Command> {
        if std::mem::replace(&mut self.held[shortcut as usize], true) {
            return None;
        }
        let desktop = cx.read_from_clipboard();
        match shortcut {
            ClipboardShortcut::Copy => {
                let request = self.begin(Transfer::ToPc { previous: desktop }, cx);
                Some(Command::ClipboardRead {
                    session,
                    request,
                    copy: !transfer_only,
                })
            }
            ClipboardShortcut::Paste => {
                let text: String = desktop
                    .into_iter()
                    .flat_map(ClipboardItem::into_entries)
                    .filter_map(|entry| match entry {
                        ClipboardEntry::String(text) => Some(text.into_text()),
                        _ => None,
                    })
                    .collect();
                if text.is_empty() {
                    self.status = Some("No text in PC clipboard".into());
                    return None;
                }
                if text.len() > MAX_CLIPBOARD {
                    self.status = Some("PC clipboard exceeds 1 MiB".into());
                    return None;
                }
                let request = self.begin(Transfer::ToDevice, cx);
                Some(Command::ClipboardWrite {
                    session,
                    request,
                    paste: !transfer_only,
                    text,
                })
            }
        }
    }

    fn begin(&mut self, transfer: Transfer, cx: &mut App) -> u64 {
        let latest = &mut cx.default_global::<ClipboardRequests>().0;
        *latest += 1;
        self.pending = Some((*latest, transfer));
        self.status = Some("Transferring clipboard…".into());
        *latest
    }

    pub fn release(&mut self, key: &str) {
        if let Some(shortcut) = ClipboardShortcut::from_key(key) {
            self.held[shortcut as usize] = false;
        }
    }

    pub fn release_shortcuts(&mut self) {
        self.held = [false; 2];
    }

    pub fn complete(
        &mut self,
        request: u64,
        text: Option<String>,
        error: Option<String>,
        cx: &App,
    ) {
        let Some((_, transfer)) = self.pending.take_if(|(id, _)| *id == request) else {
            return;
        };
        self.status = Some(if let Some(error) = error {
            error.into()
        } else {
            match transfer {
                Transfer::ToPc { previous } => {
                    if let Some(text) = text {
                        if cx.global::<ClipboardRequests>().0 == request
                            && cx.read_from_clipboard() == previous
                        {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            "Copied to PC".into()
                        } else {
                            "Kept the newer PC clipboard".into()
                        }
                    } else {
                        "No text in device clipboard".into()
                    }
                }
                Transfer::ToDevice => "Sent to device clipboard".into(),
            }
        });
    }
}
