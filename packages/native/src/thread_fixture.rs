//! A thread built from the frames a real turn sends, for
//! `CODIBY_SNAPSHOT_THREAD` shots: pictures in user bubbles and in a tool
//! result, a turn whose reply the bridge filed twice, and messages queued
//! behind a running turn.

use base64::Engine as _;
use serde_json::{Value, json};

use crate::api::{ChatMessage, QueuedMessage};
use crate::app::Chat;

pub const SESSION: &str = "thread-fixture";

/// A `w`×`h` PNG with a diagonal gradient, base64.
fn png(w: u32, h: u32, a: [u8; 3], b: [u8; 3]) -> String {
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        let t = (x + y) as f32 / (w + h) as f32;
        let mix = |i: usize| (a[i] as f32 * (1. - t) + b[i] as f32 * t) as u8;
        image::Rgba([mix(0), mix(1), mix(2), 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn msg(v: Value) -> ChatMessage {
    serde_json::from_value(v).unwrap()
}

/// `queued`: the second turn is still running with two messages waiting.
pub fn chat(queued: bool) -> Chat {
    let shot = png(640, 400, [99, 102, 241], [236, 72, 153]);
    let tall = png(300, 480, [16, 185, 129], [59, 130, 246]);
    let wide = png(900, 260, [245, 158, 11], [239, 68, 68]);
    let mut c = Chat { loaded: true, ..Default::default() };

    // Turn 1: a message with two pictures, a tool that returns one, and a
    // reply whose preview a background agent's tool call committed before
    // the turn's result repeated it.
    c.apply_message(msg(json!({"id": "u1", "role": "user", "content": "Why does the header overlap here? Two screenshots attached.",
        "images": [{"media_type": "image/png", "data": shot}, {"media_type": "image/png", "data": tall}], "seq": 1})));
    c.apply_status("streaming", false);
    c.apply_partial_text("Let me look at the page first.".into());
    c.apply_message(msg(json!({"id": "t1", "role": "assistant", "content": "Using tool: **Read**", "toolName": "Read",
        "toolInput": {"file_path": "/tmp/header.png"}, "seq": 2})));
    c.apply_message(msg(json!({"id": "r1", "role": "assistant", "isToolResult": true, "toolUseId": "t1", "seq": 3,
        "content": json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": wide}},
                          {"type": "text", "text": "header.png (900x260)"}]).to_string()})));
    // One question answered as Claude writes it, two as the bridge does.
    let one = json!({"questions": [{"question": "The header is shared with the board. Fix it for both?", "header": "Scope", "multiSelect": false, "options": [
        {"label": "Both (Recommended)", "description": "One change in the shared panel; the board gets the same header."},
        {"label": "Only this page", "description": "A copy of the header for this page, to keep in step by hand."}]}]});
    c.apply_message(msg(json!({"id": "k1", "role": "assistant", "content": "", "toolName": "AskUserQuestion", "toolInput": one, "seq": 3})));
    c.apply_message(msg(json!({"id": "kr1", "role": "assistant", "isToolResult": true, "toolUseId": "k1", "seq": 3,
        "content": "Your questions have been answered: \"The header is shared with the board. Fix it for both?\"=\"Both (Recommended)\". You can now continue with these answers in mind."})));
    let two = json!({"questions": [
        {"question": "Which browsers?", "header": "Browsers", "multiSelect": true, "options": [{"label": "Chrome"}, {"label": "Safari"}, {"label": "Firefox"}]},
        {"question": "When?", "header": "Release", "options": [{"label": "Today"}, {"label": "Next week"}]}]});
    c.apply_message(msg(json!({"id": "k2", "role": "assistant", "content": "", "toolName": "AskUserQuestion", "toolInput": two, "seq": 3})));
    c.apply_message(msg(json!({"id": "kr2", "role": "assistant", "isToolResult": true, "toolUseId": "k2", "seq": 3,
        "content": json!({"answers": {"Which browsers?": "Chrome, Safari", "When?": "Friday, after the demo"}}).to_string()})));
    let reply = "The header is `position: sticky` inside a container with `overflow: hidden`, so it sticks to the wrong box. Moving the overflow to the inner list fixes it.";
    c.apply_partial_text(reply.into());
    c.apply_message(msg(json!({"id": "a1", "role": "assistant", "content": reply, "seq": 4})));
    c.apply_message(msg(json!({"id": "bg1", "role": "assistant", "content": "Using tool: **Bash**", "toolName": "Bash",
        "parentToolUseId": "agent", "agentId": "g1", "seq": 5})));
    c.apply_message(msg(json!({"id": "res1", "role": "assistant", "content": reply, "costUsd": 0.12, "durationMs": 8300, "seq": 6})));
    c.apply_status("turn_complete", false);

    if queued {
        // Turn 2, still running, with follow-ups queued behind it.
        c.apply_message(msg(json!({"id": "u2", "role": "user", "content": "Do it, and check the mobile layout too.", "seq": 7})));
        c.apply_status("streaming", false);
        c.apply_partial_text("Moving `overflow: hidden` from `.panel` to `.panel-list`, then".into());
        c.push_queued(QueuedMessage { id: "q1".into(), content: "Also bump the header z-index while you're there.".into(), images: vec![] });
        c.push_queued(QueuedMessage {
            id: "q2".into(),
            content: "This is how it looks on the phone.".into(),
            images: vec![crate::api::WireImage { media_type: "image/png".into(), data: png(300, 520, [168, 85, 247], [14, 165, 233]) }],
        });
    }
    c
}
