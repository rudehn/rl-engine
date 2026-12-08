//! A run written down as its seed, its arguments and every key, so it can
//! be played back.
//!
//! "Sometimes it gets stuck" is a report nobody can act on; the same
//! report with a file attached is a bug with a reproduction. The turn
//! loop, the minds and every roll are deterministic given the seed, so a
//! run is its seed plus the player's keys, and that is all a
//! [`Recording`] holds. It is written as RON, small enough to paste.
//!
//! The keys are the ones the game reads, `ButtonInput<KeyCode>` after the
//! engine's held-key repeat has been turned into presses, and each is
//! stamped with the turn clock it was read at. The clock is what keeps a
//! replay in step: a key is played when the clock reads what it read when
//! the key was pressed, one entry per frame, so nothing in the file
//! depends on how fast the frames came, and a replay that has drifted
//! from the recording stops and says at which key, rather than pressing
//! on into a world that is not the one recorded.
//!
//! The recorder and the player are `ReplayPlugin` in `atglyph-ui`, which knows
//! the direction keys and the repeat. What lives here is the file, and
//! [`args`], which answers from the recording named by [`REPLAY_VAR`] when
//! there is one and from the command line otherwise. A game reads its
//! launch through [`LaunchArgs`](crate::seed::LaunchArgs), which answers
//! the same way and takes the seed out, so it replays with the seed and
//! the arguments it was recorded with.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// The environment variable naming the file to write the run to.
pub const RECORD_VAR: &str = "ATGLYPH_RECORD";
/// The environment variable naming the file to play the run from.
pub const REPLAY_VAR: &str = "ATGLYPH_REPLAY";
/// The environment variable naming where a capture saves the window,
/// which `atglyph-render`'s `CapturePlugin` reads. Declared here, beside the
/// other two, because a capture is a scripted run as they are, and
/// [`scripted`] is asked by crates that know nothing of drawing.
pub const CAPTURE_VAR: &str = "ATGLYPH_CAPTURE";

/// Whether this run plays keys from a script rather than from the player:
/// a replay or a recording, named by [`REPLAY_VAR`] and [`RECORD_VAR`], or
/// a capture, named by [`CAPTURE_VAR`].
///
/// A scripted run plays keys against a seed of its own, so it must neither
/// start on the player's save nor write over it; `atglyph-save`'s `SavePlugin`
/// asks this to keep such a run's saves in memory. Read from the
/// environment, so it can be asked before there is an app.
pub fn scripted() -> bool {
    [REPLAY_VAR, RECORD_VAR, CAPTURE_VAR].into_iter().any(|var| std::env::var_os(var).is_some())
}

/// One frame's keys, and the turn clock they were read at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pressed {
    /// [`Turns::now`](crate::turn::Turns) when the keys were read.
    pub clock: u32,
    /// The keys that went down that frame.
    pub keys: Vec<KeyCode>,
    /// Whether Shift was down with them.
    #[serde(default)]
    pub shift: bool,
}

/// A run: what it was seeded with, what it was run with, and every key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Recording {
    /// The run's seed.
    pub seed: u64,
    /// The command line it was run with, the program's name left off.
    pub args: Vec<String>,
    /// Every frame that pressed something, in order.
    pub keys: Vec<Pressed>,
}

impl Recording {
    /// Reads a recording from `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        ron::from_str(&text).map_err(|e| format!("{} is not a recording: {e}", path.display()))
    }

    /// Writes the recording to `path`, whole, so a run cut short by a
    /// crash or a kill has everything up to its last key on disk.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&self, path: impl AsRef<std::path::Path>) -> Result<(), String> {
        let path = path.as_ref();
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).map_err(|e| format!("cannot write a recording: {e}"))?;
        std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}

/// The recording [`REPLAY_VAR`] names, if it names one.
///
/// # Panics
/// Panics when the variable is set and the file cannot be read, since a
/// replay that quietly started a fresh run is a replay that never
/// happened.
#[cfg(not(target_arch = "wasm32"))]
pub fn replaying() -> Option<Recording> {
    let path = std::env::var_os(REPLAY_VAR)?;
    Some(Recording::load(&path).unwrap_or_else(|e| panic!("{REPLAY_VAR}: {e}")))
}

/// Nothing to replay from: a browser has no environment.
#[cfg(target_arch = "wasm32")]
pub fn replaying() -> Option<Recording> {
    None
}

/// The arguments this run was started with: the recording's when
/// replaying, the command line's otherwise, the program's name left off,
/// and `--seed` left in. What the recorder writes down; a game reads its
/// own flags through [`LaunchArgs`](crate::seed::LaunchArgs), which takes
/// the seed out and hands it over beside them.
pub fn args() -> Vec<String> {
    match replaying() {
        Some(recording) => recording.args,
        None => own_args(),
    }
}

/// The command line, the program's name left off.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn own_args() -> Vec<String> {
    std::env::args().skip(1).collect()
}

/// What the page's address asks for, read as the command line it stands for.
///
/// A browser's only "command line" is its address, so `?seed=7&tty` is
/// `--seed 7 --tty`: `key=value` becomes `--key value` and a bare `key`
/// becomes `--key`, which keeps one parser, [`LaunchArgs::parse`](crate::seed::LaunchArgs::parse),
/// for both. An empty pair is skipped, a repeated key is repeated, and
/// `?seed=` is `--seed` with an empty value, so `parse` refuses it as it
/// would a command line's. Keys and values are percent-decoded. Not
/// gated on the target, so it is tested natively.
pub fn query_args(search: &str) -> Vec<String> {
    let mut args = Vec::new();
    for pair in search.strip_prefix('?').unwrap_or(search).split('&').filter(|pair| !pair.is_empty()) {
        match pair.split_once('=') {
            Some((key, value)) => {
                args.push(format!("--{}", percent_decode(key)));
                args.push(percent_decode(value));
            }
            None => args.push(format!("--{}", percent_decode(pair))),
        }
    }
    args
}

/// `%XX` escapes turned back into their bytes, read as UTF-8. An escape
/// that is not two hex digits is left as written, and bytes that are not
/// UTF-8 become the replacement character, since an address is typed by
/// anyone.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = match bytes[at..] {
            [b'%', hi, lo, ..] => (hi as char).to_digit(16).zip((lo as char).to_digit(16)).map(|(hi, lo)| (hi * 16 + lo) as u8),
            _ => None,
        };
        match escaped {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The page's address, read as a command line by [`query_args`]. An
/// address the browser will not give is read as an empty one, which is a
/// fresh run.
#[cfg(target_arch = "wasm32")]
pub(crate) fn own_args() -> Vec<String> {
    let search = web_sys::window().and_then(|window| window.location().search().ok()).unwrap_or_default();
    query_args(&search)
}

#[cfg(test)]
mod tests {
    use atglyph_core::RunSeed;

    use super::*;
    use crate::seed::LaunchArgs;

    #[test]
    fn a_query_string_reads_as_the_command_line_it_stands_for() {
        assert_eq!(query_args("?seed=7"), ["--seed", "7"]);
        assert_eq!(query_args("?seed=7&tty"), ["--seed", "7", "--tty"]);
        assert_eq!(query_args("?seed=%37"), ["--seed", "7"]);
        assert_eq!(query_args("?seed=7&seed=8"), ["--seed", "7", "--seed", "8"]);
        assert!(query_args("").is_empty());
        assert!(query_args("?").is_empty());
        assert_eq!(query_args("?seed=7&"), ["--seed", "7"]);
    }

    #[test]
    fn a_bad_seed_in_a_query_string_is_refused_as_on_a_command_line() {
        let err = LaunchArgs::parse(query_args("?seed=abc"), None).unwrap_err();
        assert!(err.contains("\"abc\""), "{err}");
        assert!(LaunchArgs::parse(query_args("?seed="), None).is_err());
        assert_eq!(LaunchArgs::parse(query_args("?seed=7&seed=8"), None).unwrap().seed, Some(RunSeed(8)));
    }

    #[test]
    fn a_recording_round_trips_through_its_file() {
        let recording = Recording {
            seed: 7,
            args: vec!["--seed".into(), "7".into(), "--floor".into(), "2".into()],
            keys: vec![
                Pressed { clock: 0, keys: vec![KeyCode::Digit1], shift: false },
                Pressed { clock: 0, keys: vec![KeyCode::Enter], shift: false },
                Pressed { clock: 100, keys: vec![KeyCode::KeyH], shift: false },
            ],
        };
        let dir = std::env::temp_dir().join(format!("rl-recording-round-trip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("run.ron");
        recording.save(&path).unwrap();
        assert_eq!(Recording::load(&path).unwrap(), recording);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
