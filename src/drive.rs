//! Debug builds only: plays the steps in TWOMIN_DRIVE, for checking the app without a person at the keyboard.
//! Steps are separated by ";": `type:<query>`, `enter`, `down`, `up`, `esc`, `undo`, `hotkey`, `wait:<ms>`,
//! `shot:<file.png>` and `quit`.
use std::time::Duration;

use iced::futures::{SinkExt, Stream};
use iced::keyboard::key::Named;

use crate::Message;
use crate::node::Action;

pub fn steps() -> impl Stream<Item = Message> {
    iced::stream::channel(8, async |mut out| {
        let script = std::env::var("TWOMIN_DRIVE").unwrap_or_default();
        for step in script.split(';').filter(|step| !step.is_empty()) {
            let (name, value) = step.split_once(':').unwrap_or((step, ""));
            let message = match name {
                "wait" => {
                    tokio::time::sleep(Duration::from_millis(value.parse().unwrap_or(500))).await;
                    continue;
                }
                "type" => Message::Ui(Action::Query(value.into())),
                "enter" => Message::Key(Named::Enter),
                "down" => Message::Key(Named::ArrowDown),
                "up" => Message::Key(Named::ArrowUp),
                "esc" => Message::Key(Named::Escape),
                "undo" => Message::Undo,
                "hotkey" => Message::Hotkey,
                "shot" => Message::Shoot(value.into()),
                "quit" => Message::Quit,
                _ => {
                    eprintln!("drive: unknown step {step}");
                    continue;
                }
            };
            let _ = out.send(message).await;
        }
    })
}

pub fn save(path: &str, shot: &iced::window::Screenshot) {
    let mut colors = std::collections::HashMap::<[u8; 4], u32>::new();
    shot.rgba.as_chunks::<4>().0.iter().for_each(|p| *colors.entry(*p).or_default() += 1);
    let mut colors: Vec<_> = colors.into_iter().collect();
    colors.sort_by_key(|c| std::cmp::Reverse(c.1));
    eprintln!("raw {:?}", &colors[..colors.len().min(12)]);
    // Stands in for the glass, which iced does not draw.
    let mut rgba = shot.rgba.to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        for (channel, back) in pixel.iter_mut().zip([44u32, 48, 58]) {
            *channel = u8::try_from((u32::from(*channel) * alpha + back * (255 - alpha)) / 255).unwrap_or(255);
        }
        pixel[3] = 255;
    }
    let saved = image::save_buffer(path, &rgba, shot.size.width, shot.size.height, image::ColorType::Rgba8);
    eprintln!("drive: {path} {}x{} {saved:?}", shot.size.width, shot.size.height);
}

/// With TWOMIN_TRACE set, logs when each message arrives and how long it blocks the interface.
pub struct Trace(Option<(String, std::time::Instant)>);

impl Trace {
    pub fn start(message: &Message) -> Self {
        static FIRST: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let now = std::time::Instant::now();
        Self(std::env::var_os("TWOMIN_TRACE").map(|_| {
            let at = now.duration_since(*FIRST.get_or_init(|| now)).as_millis();
            (format!("{at:>5}ms {:.90}", format!("{message:?}")), now)
        }))
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if let Some((label, start)) = &self.0 {
            eprintln!("trace {label} took {:.1}ms", start.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

pub fn trace(line: impl FnOnce() -> String) {
    if std::env::var_os("TWOMIN_TRACE").is_some() {
        eprintln!("trace       {}", line());
    }
}
