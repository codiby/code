//! Live voice dictation for the composer. The default microphone streams PCM16
//! over `ws://localhost:<port>/dictation/ws` (`packages/core/integrations/
//! dictation.ts`), and the transcript replaces the dictated part of the input
//! as Deepgram refines it. Unlike voice mode (`VoiceModeButton.tsx`) nothing is
//! sent to the agent: the user reviews the text and sends it themselves.

use std::net::TcpStream;
use std::sync::mpsc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use serde_json::Value;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::app::CodibyApp;

/// What the dictation button shows.
#[derive(Default)]
pub(crate) enum Dictation {
    #[default]
    Idle,
    /// The mic is open and audio is streaming.
    Recording { stream: cpal::Stream, cmd: mpsc::Sender<Cmd>, base: String, generation: u64 },
    /// The mic is closed; Deepgram's last results are still on their way.
    Finishing { base: String, generation: u64 },
}

/// UI → socket thread.
pub(crate) enum Cmd {
    Audio(Vec<u8>),
    Finalize,
}

/// Socket thread → UI.
enum Event {
    Transcript(String),
    Error(String),
    Done,
}

/// Opens the default microphone. Every callback's frames are downmixed to mono
/// PCM16 and handed to `cmd` as one binary frame.
fn open_mic(cmd: mpsc::Sender<Cmd>) -> anyhow::Result<(cpal::Stream, u32)> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or_else(|| anyhow::anyhow!("no microphone available"))?;
    let supported = device.default_input_config()?;
    let format = supported.sample_format();
    let config = supported.config();
    let channels = config.channels.max(1) as usize;
    let sample_rate = config.sample_rate;
    let on_err = |e| crate::shell::log_main(&format!("dictation: mic stream error: {e}"));

    fn sink<T: Copy + Send + 'static>(cmd: mpsc::Sender<Cmd>, channels: usize, to_f32: fn(T) -> f32) -> impl FnMut(&[T], &cpal::InputCallbackInfo) + Send + 'static {
        move |data: &[T], _| {
            let _ = cmd.send(Cmd::Audio(pcm16_mono(data, channels, to_f32)));
        }
    }

    let stream = match format {
        SampleFormat::F32 => device.build_input_stream(config, sink::<f32>(cmd, channels, |s| s), on_err, None)?,
        SampleFormat::I16 => device.build_input_stream(config, sink::<i16>(cmd, channels, |s| s as f32 / i16::MAX as f32), on_err, None)?,
        SampleFormat::U16 => device.build_input_stream(config, sink::<u16>(cmd, channels, |s| (s as f32 - 32768.0) / 32768.0), on_err, None)?,
        SampleFormat::I32 => device.build_input_stream(config, sink::<i32>(cmd, channels, |s| s as f32 / i32::MAX as f32), on_err, None)?,
        other => anyhow::bail!("unsupported microphone sample format: {other:?}"),
    };
    stream.play()?;
    Ok((stream, sample_rate))
}

/// Interleaved samples → mono little-endian PCM16 bytes.
fn pcm16_mono<T: Copy>(data: &[T], channels: usize, to_f32: fn(T) -> f32) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / channels * 2 + 2);
    for frame in data.chunks(channels) {
        let mono = frame.iter().map(|&s| to_f32(s)).sum::<f32>() / frame.len() as f32;
        out.extend_from_slice(&((mono.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
    }
    out
}

fn open_socket(port: u16, sample_rate: u32) -> anyhow::Result<WebSocket<MaybeTlsStream<TcpStream>>> {
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_nodelay(true)?;
    let (ws, _) = tungstenite::client::client(format!("ws://localhost:{port}/dictation/ws?sample_rate={sample_rate}"), MaybeTlsStream::Plain(stream))
        .map_err(|e| anyhow::anyhow!("dictation handshake: {e}"))?;
    if let MaybeTlsStream::Plain(s) = ws.get_ref() {
        s.set_read_timeout(Some(Duration::from_millis(20)))?;
    }
    Ok(ws)
}

/// Forwards audio to the bridge and transcripts back until the bridge closes
/// the socket (after `Finalize`) or something fails.
fn run_socket(mut ws: WebSocket<MaybeTlsStream<TcpStream>>, cmd: mpsc::Receiver<Cmd>, ev: async_channel::Sender<Event>) {
    let mut finalized = false;
    let result: anyhow::Result<()> = (|| loop {
        loop {
            match cmd.try_recv() {
                Ok(Cmd::Audio(bytes)) if !finalized => ws.send(Message::binary(bytes))?,
                Ok(Cmd::Audio(_)) => {}
                Ok(Cmd::Finalize) if !finalized => {
                    finalized = true;
                    ws.send(Message::text(r#"{"type":"finalize"}"#))?;
                }
                Ok(Cmd::Finalize) => {}
                Err(mpsc::TryRecvError::Empty) => break,
                // The UI let go of the recording without finalizing.
                Err(mpsc::TryRecvError::Disconnected) if !finalized => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                match v["type"].as_str() {
                    Some("transcript") => {
                        let text = v["text"].as_str().unwrap_or_default().to_owned();
                        let _ = ev.send_blocking(Event::Transcript(text));
                    }
                    Some("error") => {
                        let msg = v["message"].as_str().unwrap_or("dictation failed").to_owned();
                        let _ = ev.send_blocking(Event::Error(msg));
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    })();
    if let Err(e) = result {
        let _ = ev.send_blocking(Event::Error(e.to_string()));
    }
    let _ = ev.send_blocking(Event::Done);
}

/// The composer text with the dictated part after what was already typed.
fn compose(base: &str, dictated: &str) -> String {
    if dictated.is_empty() || base.is_empty() || base.ends_with(char::is_whitespace) {
        format!("{base}{dictated}")
    } else {
        format!("{base} {dictated}")
    }
}

impl CodibyApp {
    /// The round button beside the mic icon. `select` is the session an
    /// unfocused split card belongs to: clicking it focuses that card first.
    pub(crate) fn render_dictation_button(&self, id: SharedString, select: Option<String>, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::assets::IconName;
        use crate::theme;
        // Only the focused composer reflects the dictation state.
        let state = if select.is_none() { &self.dictation } else { &Dictation::Idle };
        let (glyph, fg, bg) = match state {
            Dictation::Idle => (IconName::AudioLines, Hsla::from(theme::zinc_500()), None),
            Dictation::Recording { .. } => (IconName::AudioLines, Hsla::from(gpui_kit::white()), Some(Hsla::from(theme::rgb(0xdc2626)))),
            Dictation::Finishing { .. } => (IconName::LoaderCircle, Hsla::from(theme::zinc_400()), None),
        };
        div()
            .id(id)
            .size(px(26.))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when_some(bg, |d, bg| d.bg(bg))
            .when(bg.is_none(), |d| d.hover(|s| s.bg(theme::surface_lighter())))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if let Some(sid) = &select {
                    this.select_session(sid.clone(), cx);
                    // Swap drafts now, so the switch doesn't cancel the
                    // dictation this click is about to start.
                    this.sync_composer_draft(window, cx);
                }
                this.toggle_dictation(window, cx);
            }))
            .child(crate::ui::icon(glyph, 14., fg))
    }

    /// First click opens the mic and streams it; the transcript fills the
    /// composer live. Second click stops the mic and waits for the last words.
    pub(crate) fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match std::mem::take(&mut self.dictation) {
            Dictation::Idle => self.start_dictation(window, cx),
            Dictation::Recording { stream, cmd, base, generation } => {
                drop(stream); // closes the mic
                let _ = cmd.send(Cmd::Finalize);
                self.dictation = Dictation::Finishing { base, generation };
            }
            // A click while the last words arrive does nothing.
            finishing @ Dictation::Finishing { .. } => self.dictation = finishing,
        }
        cx.notify();
    }

    /// Drops the dictation without waiting for its last words: the message was
    /// sent or the composer moved to another session, and a late transcript
    /// must not write the text back in. Closing the command channel without
    /// `Finalize` ends the socket thread; its leftover events fail the
    /// generation check in `on_dictation_event`.
    pub(crate) fn cancel_dictation(&mut self) {
        // Dropping `Recording` closes the mic and the command channel.
        self.dictation = Dictation::Idle;
    }

    fn start_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Always the local bridge: dictation only turns this Mac's mic into
        // text, and a remote session's bridge may predate /dictation/ws or
        // have no Deepgram key.
        let port = crate::api::server_port();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (stream, sample_rate) = match open_mic(cmd_tx.clone()) {
            Ok(v) => v,
            Err(e) => {
                crate::shell::log_main(&format!("dictation: {e}"));
                return;
            }
        };
        let (ev_tx, ev_rx) = async_channel::unbounded();
        std::thread::Builder::new()
            .name("dictation".into())
            .spawn(move || match open_socket(port, sample_rate) {
                Ok(ws) => run_socket(ws, cmd_rx, ev_tx),
                Err(e) => {
                    let _ = ev_tx.send_blocking(Event::Error(e.to_string()));
                    let _ = ev_tx.send_blocking(Event::Done);
                }
            })
            .ok();

        self.dictation_generation += 1;
        let generation = self.dictation_generation;
        let base = self.composer.read(cx).value().to_string();
        self.dictation = Dictation::Recording { stream, cmd: cmd_tx, base, generation };

        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = ev_rx.recv().await {
                let done = matches!(event, Event::Done);
                let alive = cx.update_window(win, |_, window, cx| {
                    this.update(cx, |this, cx| this.on_dictation_event(generation, event, window, cx)).is_ok()
                });
                if done || !matches!(alive, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_dictation_event(&mut self, generation: u64, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let base = match &self.dictation {
            Dictation::Recording { base, generation: g, .. } | Dictation::Finishing { base, generation: g } if *g == generation => base.clone(),
            _ => return, // a newer dictation owns the composer
        };
        match event {
            Event::Transcript(text) => {
                let value = compose(&base, &text);
                self.composer.update(cx, |s, cx| s.set_value(&value, window, cx));
            }
            Event::Error(msg) => {
                crate::shell::log_main(&format!("dictation: {msg}"));
                self.dictation = Dictation::Idle;
            }
            Event::Done => {
                self.dictation = Dictation::Idle;
                self.composer.update(cx, |s, cx| s.focus(window, cx));
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{compose, pcm16_mono};

    #[test]
    fn downmixes_to_pcm16() {
        let bytes = pcm16_mono(&[1.0f32, 0.0, -1.0, -1.0, 3.0, 3.0], 2, |s| s);
        let s: Vec<i16> = bytes.chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(s, vec![i16::MAX / 2, -i16::MAX, i16::MAX]); // out-of-range clamps
    }

    #[test]
    fn appends_after_typed_text() {
        assert_eq!(compose("", "hola"), "hola");
        assert_eq!(compose("fix", "the bug"), "fix the bug");
        assert_eq!(compose("fix ", "the bug"), "fix the bug");
        assert_eq!(compose("fix", ""), "fix");
    }
}
