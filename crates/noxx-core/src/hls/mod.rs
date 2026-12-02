//! HLS and container plumbing shared by downloads, the song cache and live playback:
//! m3u8 parsing, MPEG-TS demuxing to raw ADTS / MP3, sniffing, ID3 stripping (`media`) and
//! rebuilding fragmented MP4 into a plain `.m4a` (`mp4`). Moved out of `downloads`.

pub(crate) mod media;
pub(crate) mod mp4;

pub use media::{parse_playlist, Playlist};
