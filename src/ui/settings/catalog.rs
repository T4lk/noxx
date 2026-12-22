//! Every settings row: which tab and group it sits in, what it is called, what
//! it says and when it shows.
//!
//! What each setting does follows the Tauri app (docs/port/audit.md §1). Where
//! the rows sit does not copy Tauri's page row for row: rows are grouped by
//! what you are trying to do (all background and glass controls together,
//! every lyrics switch together, the player bar's options together …), and a
//! row that only matters while another setting is on is hidden until then
//! (greyed instead while searching, so search still finds it). The table is
//! the one source of truth: the tab builders only make each row's control,
//! keyed by the row's id, and the page draws the rows in table order. Search
//! runs over this table too, so the tests below check it without a window.
//! The final structure is listed in docs/port/audit.md (W1).

use super::super::SettingsTab;
use crate::model::{Prefs, ThemeMode};
use SettingsTab::*;

/// What draws behind the app (Theme › Background). Picking one sets Tauri's
/// own layer switches (`coverBg`, `mesh`, `bgMedia`), so the layers still work
/// the Tauri way; showing them as one choice is the switcher's Appearance ›
/// Background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BgSource {
    None,
    Glow,
    Mesh,
    Image,
}

/// The source the prefs show: an image wins, then the album glow, then the
/// mesh (the order `glow.rs` layers them in).
pub fn bg_source(p: &Prefs) -> BgSource {
    if p.bg_media.is_some() {
        BgSource::Image
    } else if p.cover_bg {
        BgSource::Glow
    } else if p.mesh {
        BgSource::Mesh
    } else {
        BgSource::None
    }
}

/// Sets the prefs for one background source. `image` is the picture to show
/// for [`BgSource::Image`]; the picture in use is kept in `bg_media_last` so
/// switching back to Image brings it back.
pub fn set_bg_source(p: &mut Prefs, s: BgSource, image: Option<String>) {
    if let Some(m) = p.bg_media.take() {
        p.bg_media_last = Some(m);
    }
    p.cover_bg = s == BgSource::Glow;
    p.mesh = s == BgSource::Mesh;
    if s == BgSource::Image {
        if let Some(i) = &image {
            p.bg_media_last = Some(i.clone());
        }
        p.bg_media = image;
    }
}

/// When a row shows: only while what it changes is in use. Hidden rows are
/// greyed out instead while searching (Tauri greys them: `data-th-needs`,
/// `data-ly-needs`, `data-th-mesh-lock`, `data-th-auto-lock`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    None,
    Banners,
    Translate,
    Karaoke,
    NotAutoTheme,
    KeepShape,
    NpGlow,
    Discord,
    AutoLikes,
    SongCache,
    Enhancer,
    Autostart,
    /// The background source is the album glow / the mesh / a picture / any.
    Glow,
    Mesh,
    Image,
    AnyBg,
}

impl Need {
    pub fn on(self, p: &Prefs) -> bool {
        let src = bg_source(p);
        match self {
            Need::None => true,
            Need::Banners => p.banners,
            Need::Translate => p.lyrics_translate,
            Need::Karaoke => p.lyrics_karaoke,
            Need::NotAutoTheme => p.theme_mode != ThemeMode::Auto,
            Need::KeepShape => !p.cover_morph,
            Need::NpGlow => p.np_glow,
            Need::Discord => p.discord_rpc,
            Need::AutoLikes => p.auto_likes,
            Need::SongCache => p.song_cache,
            Need::Enhancer => p.sound.enhancer_on,
            Need::Autostart => p.start_with_windows,
            Need::Glow => src == BgSource::Glow,
            Need::Mesh => src == BgSource::Mesh,
            Need::Image => src == BgSource::Image,
            Need::AnyBg => src != BgSource::None,
        }
    }

    /// Why the row is greyed while searching.
    pub fn hint(self) -> &'static str {
        match self {
            Need::None => "",
            Need::Banners => "Turn on Show banners first",
            Need::Translate => "Turn on Translate lyrics first",
            Need::Karaoke => "Turn on Highlight words as they are sung first",
            Need::NotAutoTheme => "The playing cover sets this while Theme mode is Auto",
            Need::KeepShape => "Turn off Morph shaped covers to pick one shape",
            Need::NpGlow => "Turn on Glow behind the cover first",
            Need::Discord => "Turn on Discord Rich Presence first",
            Need::AutoLikes => "Turn on Keep liked songs downloaded first",
            Need::SongCache => "Turn on Keep songs you play first",
            Need::Enhancer => "Turn on High Quality first",
            Need::Autostart => "Turn on Start with Windows first",
            Need::Glow => "Pick Album glow as the background first",
            Need::Mesh => "Pick Mesh as the background first",
            Need::Image => "Pick Picture as the background first",
            Need::AnyBg => "Pick a background first",
        }
    }
}

/// One settings row.
#[derive(Clone, Copy, Debug)]
pub struct Def {
    pub tab: SettingsTab,
    /// The group card it sits in.
    pub group: &'static str,
    pub id: &'static str,
    pub title: &'static str,
    /// What the row visibly does, in plain words.
    pub desc: &'static str,
    /// Extra words search finds the row by (option labels, Tauri's names).
    pub keys: &'static str,
    pub need: Need,
    /// A row elsewhere this one talks about: drawn as a link that jumps there.
    pub see: Option<&'static str>,
}

const D: Def = Def { tab: Interface, group: "", id: "", title: "", desc: "", keys: "", need: Need::None, see: None };

/// The settings, tab by tab, group by group, row by row.
pub const DEFS: &[Def] = &[
    // ------------------------------------------------------------ Interface: how noxx looks and is laid out
    Def { group: "Size and text", id: "ui-scale", title: "UI scale", desc: "Makes everything bigger or smaller. Applies when you let go.", keys: "zoom size compact large", ..D },
    Def { group: "Size and text", id: "font-scale", title: "Text size", desc: "Makes only the text bigger or smaller. Applies when you let go.", keys: "font scale", ..D },
    Def { group: "Size and text", id: "radius", title: "Corner roundness", desc: "How round the corners of cards, buttons and covers are.", keys: "corner radius round sharp", ..D },
    Def { group: "Size and text", id: "ui-alpha", title: "Panel opacity", desc: "Lower makes the panels see-through.", keys: "interface opacity transparency", ..D },
    Def { group: "Size and text", id: "text-alpha", title: "Text opacity", desc: "Lower makes the text fainter.", keys: "transparency", ..D },
    Def { group: "Layout", id: "nx-layout", title: "Layout", desc: "Minimal: a short side bar with one Library page. Full: every page in the side bar.", keys: "minimal full sidebar pages", ..D },
    Def { group: "Layout", id: "rail", title: "Side bar", desc: "Just icons, icons with names, or your library list.", keys: "rail icons labels your library wide", ..D },
    Def { group: "Layout", id: "docked", title: "Docked layout", desc: "The side bar and player bar touch the window edges instead of floating.", keys: "shell edges flush", ..D },
    Def { group: "Layout", id: "show-local", title: "Show My files", desc: "Shows the page with music from your own folders.", keys: "local files library tab", ..D },
    Def { group: "Layout", id: "search-pos", title: "Search bar position", desc: "Where the search box sits in the top bar.", keys: "searchbar left middle right", ..D },
    Def { group: "Layout", id: "no-hand", title: "Arrow cursor everywhere", desc: "Keeps the normal arrow over buttons instead of the hand.", keys: "no-hand pointer mouse", ..D },
    Def { group: "Search", id: "search-engine", title: "Search engine", desc: "Where the search box looks for songs.", keys: "soundcloud youtube music source platform", ..D },
    Def { group: "Search", id: "search-hist", title: "Recent searches", desc: "Shows your last searches under the empty search box.", keys: "history", ..D },
    Def { group: "Search", id: "search-artists", title: "Artists in results", desc: "Shows matching SoundCloud artists above the songs.", keys: "show artists soundcloud", ..D },
    Def { group: "Search", id: "albums", title: "Albums in results", desc: "Shows matching albums in search results.", keys: "", ..D },
    Def { group: "Player bar", id: "m3-cover", title: "Shaped cover", desc: "The cover in the player bar takes a rounded shape, with a progress ring around it.", keys: "player bar ring shape m3", ..D },
    Def { group: "Player bar", id: "cover-morph", title: "Morph shaped covers", desc: "Shaped covers here and in Now playing change shape every few seconds. Off keeps one shape.", keys: "shape morph animation cover", ..D },
    Def { group: "Player bar", id: "cover-shape", title: "Shape to keep", desc: "The one shape the covers stay in.", keys: "shape cover morph", need: Need::KeepShape, ..D },
    Def { group: "Player bar", id: "bar-wave", title: "Wave visualizer", desc: "Small bars next to the cover that move with the music.", keys: "player bar bars", ..D },
    Def { group: "Player bar", id: "wavy", title: "Wavy progress bar", desc: "The played part of the progress bar is a moving wave.", keys: "seek bar", ..D },
    Def { group: "Player bar", id: "knob", title: "Progress bar knob", desc: "Shows a dot at the current position.", keys: "seek bar handle", ..D },
    Def { group: "Player bar", id: "pbg", title: "Progress bar track", desc: "Shows the unplayed part of the progress bar as a faint line.", keys: "seek bar rail background", ..D },
    Def { group: "Now playing panel", id: "np-cover", title: "Cover style", desc: "Large fills the panel with the title on the cover; Shaped morphs between shapes.", keys: "now playing cover large shaped right panel", ..D },
    Def { group: "Now playing panel", id: "np-tint", title: "Tint pages with the cover colour", desc: "A soft colour wash at the top of playlist, mix and artist pages.", keys: "color album", ..D },
    Def { group: "Now playing panel", id: "np-next", title: "Up next", desc: "The upcoming songs under the cover. Click its heading to fold it.", keys: "queue right panel", ..D },
    Def { group: "Now playing panel", id: "np-artist", title: "About the artist", desc: "Artist picture, followers, bio and Follow.", keys: "", ..D },
    Def { group: "Now playing panel", id: "np-credits", title: "Credits", desc: "Artist, source, genre and year.", keys: "", ..D },
    Def { group: "Full-screen karaoke", id: "tvk-viz", title: "Visualizer without lyrics", desc: "Shows moving bars when a song has no lyrics.", keys: "tv fullscreen karaoke", ..D },
    Def { group: "Full-screen karaoke", id: "tvk-viz-ly", title: "Visualizer under lyrics", desc: "Shows the bars at the bottom even when a song has lyrics.", keys: "tv fullscreen karaoke", ..D },
    Def { group: "Full-screen karaoke", id: "viz-op", title: "Visualizer opacity", desc: "How see-through the bars are.", keys: "transparency tv", ..D },
    Def { group: "Full-screen karaoke", id: "viz-smooth", title: "Visualizer smoothness", desc: "Higher makes the bars calmer and slower, here and in the player bar.", keys: "", ..D },
    Def { group: "Full-screen karaoke", id: "viz-sens", title: "Visualizer sensitivity", desc: "Higher makes the bars taller, here and in the player bar.", keys: "", ..D },
    Def { group: "Mini player", id: "mini-open", title: "Mini player", desc: "A small always-on-top window with the playing song.", keys: "open close", ..D },
    Def { group: "Mini player", id: "mini-pos", title: "Where it opens", desc: "You can drag it anywhere afterwards.", keys: "position top left centre center right", ..D },
    Def { group: "Mini player", id: "mini-cover", title: "Cover", desc: "A still square, a spinning record, a wavy shape, or shapes that move with the music. Right-click the mini player to change it there.", keys: "rounded square record spinning wavy shape cookie visualizer", ..D },
    Def { group: "Mini player", id: "mini-viz", title: "Visualizer", desc: "How the mini player shows the music moving.", keys: "bars wave dots off", ..D },
    Def { group: "Mini player", id: "mini-min", title: "Open when noxx is minimized", desc: "Opens while the main window is minimized or in the tray, and closes when it comes back.", keys: "minimised tray", ..D },
    Def { group: "Motion", id: "frame-rate", title: "Animation frame rate", desc: "How smoothly covers, visualizers and lyrics move. Match display follows your monitor. Works the same with Performance mode on or off.", keys: "fps 30 60 120 hz smooth animations", ..D },
    Def { group: "Motion", id: "motion-speed", title: "Animation speed", desc: "How fast pages, menus and the Wrapped story move. Higher is faster.", keys: "animations fast slow 2x quick", ..D },
    Def { group: "Motion", id: "shapes-move", title: "Moving shapes", desc: "Shape badges slowly turn and change shape.", keys: "cookie flower badge spin morph animations", ..D },
    Def { group: "Motion", id: "reduce", title: "Reduce motion", desc: "Replaces moving animations with simple fades.", keys: "animations accessibility", ..D },
    Def { group: "Performance", id: "perf", title: "Performance mode", desc: "Turns off the album glow, background and glass blur, the visualizers, the moving cover shapes and small hover transitions. It does not change the frame rate.", keys: "slow fast gpu lag battery", ..D },
    // ------------------------------------------------------------ Theme: colours, and everything behind the panels
    Def { tab: Theme, group: "Colours", id: "th-mode", title: "Theme mode", desc: "Auto takes the colours from the playing cover.", keys: "light dark auto album", ..D },
    Def { tab: Theme, group: "Colours", id: "th-style", title: "Palette style", desc: "How the accent colour spreads over the app.", keys: "colours colors scheme tonal expressive", ..D },
    Def { tab: Theme, group: "Colours", id: "th-accent", title: "Accent colour", desc: "The colour of selected items, switches and sliders.", keys: "color swatch", ..D },
    Def { tab: Theme, group: "Colours", id: "th-hue", title: "Hue", desc: "Turns the accent colour around the colour wheel.", keys: "accent colour color", ..D },
    Def { tab: Theme, group: "Colours", id: "th-int", title: "Colour intensity", desc: "0 is the black-and-white noxx look.", keys: "saturation vivid intensity", need: Need::NotAutoTheme, ..D },
    Def { tab: Theme, group: "Colours", id: "th-bright", title: "Brightness", desc: "Makes the theme darker or lighter.", keys: "dark light", need: Need::NotAutoTheme, ..D },
    Def { tab: Theme, group: "Colours", id: "th-hl", title: "Highlight buttons", desc: "Fills the main button of each page with the accent colour.", keys: "accent", ..D },
    Def { tab: Theme, group: "Background", id: "bg-source", title: "Background", desc: "What shows behind the panels: nothing, the playing cover's colours, a moving gradient or your own picture.", keys: "album glow cover mesh gradient image wallpaper picture none", ..D },
    Def { tab: Theme, group: "Background", id: "nx-glow", title: "Glow brightness", desc: "How brightly the cover's colours glow.", keys: "album glow", need: Need::Glow, ..D },
    Def { tab: Theme, group: "Background", id: "cover-bg-k", title: "Cover strength", desc: "How much of the blurred cover shows through the glow.", keys: "album glow cover background brightness", need: Need::Glow, ..D },
    Def { tab: Theme, group: "Background", id: "mesh-follow", title: "Mesh follows colour intensity", desc: "A low Colour intensity makes the gradient greyer.", keys: "mesh gradient", need: Need::Mesh, ..D },
    Def { tab: Theme, group: "Background", id: "mesh-cover", title: "Mesh colour from the cover", desc: "Off uses the accent colour.", keys: "mesh gradient album", need: Need::Mesh, ..D },
    Def { tab: Theme, group: "Background", id: "mesh-config", title: "Mesh gradient", desc: "Brightness, the two colour points (drag them), speed and blur of the moving gradient.", keys: "mesh gradient brightness speed points configure", need: Need::Mesh, ..D },
    Def { tab: Theme, group: "Background", id: "bg-media", title: "Picture", desc: "The image behind the app.", keys: "wallpaper image file background media", need: Need::Image, ..D },
    Def { tab: Theme, group: "Background", id: "bg-op", title: "Picture opacity", desc: "Lower lets more of the dark ground show.", keys: "background image transparency", need: Need::Image, ..D },
    Def { tab: Theme, group: "Background", id: "bg-blur", title: "Blur", desc: "Softens the background.", keys: "background glow image", need: Need::AnyBg, ..D },
    Def { tab: Theme, group: "Background", id: "nx-dim", title: "Darken", desc: "Dims the background so text stays easy to read.", keys: "dim dark readable", need: Need::AnyBg, ..D },
    Def { tab: Theme, group: "Glass", id: "nx-glass", title: "Card opacity", desc: "Lower lets more of the background show through the cards.", keys: "glass transparency see-through", ..D },
    Def { tab: Theme, group: "Glass", id: "nx-blur", title: "Glass blur", desc: "Frosts what shows through the cards and the player bar.", keys: "glass frosted", ..D },
    Def { tab: Theme, group: "Glass", id: "ui-alpha-auto", title: "See-through panels with a picture", desc: "Sets Panel opacity to 50% when you add a background picture. You can change it afterwards.", keys: "transparency lower interface opacity", ..D },
    Def { tab: Theme, group: "Glass", id: "clip-fx", title: "Keep effects inside panels", desc: "Off lets blur and gradients spread past a panel's edge.", keys: "clip", ..D },
    Def { tab: Theme, group: "Now playing glow", id: "np-glow", title: "Glow behind the cover", desc: "A soft light behind the now playing cover and lyrics that moves with the music.", keys: "album cover glow now playing", ..D },
    Def { tab: Theme, group: "Now playing glow", id: "np-glow-k", title: "Glow strength", desc: "How big and bright that light is.", keys: "album cover glow intensity now playing", need: Need::NpGlow, ..D },
    // ------------------------------------------------------------ Banners: the cover art behind now playing and playlists
    Def { tab: Banners, group: "Banners", id: "ban-on", title: "Show banners", desc: "Cover art behind the top of Now playing and playlist pages.", keys: "enable artwork", ..D },
    Def { tab: Banners, group: "Banners", id: "ban-track", title: "In the right panel", desc: "Also shows the playing cover behind the right panel.", keys: "track banners", need: Need::Banners, ..D },
    Def { tab: Banners, group: "Banners", id: "ban-media", title: "Banner picture", desc: "Your own image instead of the cover.", keys: "image picture file media", need: Need::Banners, ..D },
    Def { tab: Banners, group: "Banners", id: "ban-fit", title: "Fit", desc: "Fit shows the whole picture, Zoom fills the banner, Stretch fills it exactly.", keys: "banner fit zoom stretch", need: Need::Banners, ..D },
    Def { tab: Banners, group: "Banners", id: "ban-blur", title: "Blur", desc: "Softens the banner.", keys: "banner", need: Need::Banners, ..D },
    Def { tab: Banners, group: "Banners", id: "ban-op", title: "Opacity", desc: "Lower makes the banner fainter.", keys: "banner transparency", need: Need::Banners, ..D },
    Def { tab: Banners, group: "Banners", id: "ban-fade", title: "Fade", desc: "How far down the banner fades out.", keys: "banner", need: Need::Banners, ..D },
    // ------------------------------------------------------------ Tracks: what plays, and lyrics
    Def { tab: Tracks, group: "Playback", id: "autoplay", title: "Autoplay", desc: "When your queue ends, keep playing similar songs instead of stopping.", keys: "radio continue", ..D },
    Def { tab: Tracks, group: "Playback", id: "resume", title: "Resume where you left off", desc: "On launch, bring back your queue and song, paused at the same spot.", keys: "session restore", ..D },
    Def { tab: Tracks, group: "Playback", id: "xfade", title: "Crossfade", desc: "Fades one song into the next.", keys: "gapless fade", ..D },
    Def { tab: Tracks, group: "Playback", id: "smooth-presets", title: "Smooth preset changes", desc: "Sound presets blend over a moment instead of jumping.", keys: "sound effects blend transitions", ..D },
    Def { tab: Tracks, group: "Playback", id: "persist-sound", title: "Keep sound settings", desc: "Remembers High Quality, effects and the preset after a restart.", keys: "sound effects save restart", ..D },
    Def { tab: Tracks, group: "Recommendations", id: "sources", title: "Music sources", desc: "Where radio, My Wave, your mixes and trending find new songs.", keys: "soundcloud youtube", ..D },
    Def { tab: Tracks, group: "Recommendations", id: "blocked", title: "Songs you don't want to hear", desc: "Left out of radio, My Wave, mixes and autoplay, and skipped in any queue.", keys: "blocked block allow", ..D },
    Def { tab: Tracks, group: "Home and Discover", id: "wave", title: "My Wave", desc: "Personal recommendations on the Discover page.", keys: "recommendations", ..D },
    Def { tab: Tracks, group: "Home and Discover", id: "home-amb", title: "Glow behind My Wave", desc: "A coloured light behind the My Wave card.", keys: "ambient light discover", ..D },
    Def { tab: Tracks, group: "Home and Discover", id: "jump", title: "Jump back in", desc: "Recently played songs on the Home page.", keys: "history", ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-online", title: "Find lyrics online", desc: "Looks up synced and plain lyrics on LRCLIB.", keys: "lrclib lookup", ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-scroll", title: "Follow the song", desc: "Lyrics scroll along with the line being sung.", keys: "auto-scroll autoscroll synced", ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-ease", title: "Line animation", desc: "How the active line moves.", keys: "easing curve lyrics animation", ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-speed", title: "Animation speed", desc: "How fast lines move to their place.", keys: "lyrics animation speed", ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-karaoke", title: "Highlight words as they are sung", desc: "A sweep runs across the active line.", keys: "karaoke word highlighting sweep", ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-style", title: "Highlight style", desc: "A soft gradient, or word by word.", keys: "word mode style gradient words karaoke", need: Need::Karaoke, ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-tight", title: "Gradient softness", desc: "How soft the edge of the sweep is.", keys: "karaoke gradient tightness soft sharp", need: Need::Karaoke, ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-tr", title: "Translate lyrics", desc: "Shows a translation under each line.", keys: "translation language", ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-lang", title: "Translate to", desc: "The language of the translation.", keys: "translation language", need: Need::Translate, ..D },
    Def { tab: Tracks, group: "Lyrics", id: "ly-auto", title: "Translate automatically", desc: "Translates every song's lyrics without asking.", keys: "auto-translate translation", need: Need::Translate, ..D },
    Def { tab: Tracks, group: "Devices", id: "unplug", title: "Pause when headphones disconnect", desc: "Pauses when an audio output goes away, like unplugged headphones or lost Bluetooth.", keys: "bluetooth", ..D },
    Def {
        tab: Tracks,
        group: "Devices",
        id: "awake",
        // Android: the window keeps the screen on (the playback service keeps the music going).
        title: if cfg!(target_os = "android") { "Keep the screen on while playing" } else { "Keep the PC awake while playing" },
        desc: if cfg!(target_os = "android") {
            "Stops the screen from turning off while music plays in noxx."
        } else {
            "Stops the screen and PC from sleeping while music plays (also keeps HDMI and some USB audio on)."
        },
        keys: "sleep screen awake",
        ..D
    },
    // ------------------------------------------------------------ Integrations (Tauri order)
    Def { tab: Integrations, group: "SoundCloud", id: "sc", title: "SoundCloud", desc: "", keys: "account connect sign in likes sync", ..D },
    Def { tab: Integrations, group: "Discord", id: "discord", title: "Discord Rich Presence", desc: "", keys: "status activity", ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-shows", title: "Listening to…", desc: "What follows your name in the member list and DMs.", keys: "discord song artist customize", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-line1", title: "Top line", desc: "Use {title}, {artist} and {source}. Leave empty to hide it.", keys: "discord customize", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-line2", title: "Second line", desc: "Use {title}, {artist} and {source}.", keys: "discord customize", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-image", title: "Big image", desc: "The picture on your profile card.", keys: "discord cover logo", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-large-text", title: "Image hover text", desc: "Shown when someone hovers the big image.", keys: "discord", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-logo", title: "noxx logo on the cover", desc: "A small badge in the corner of the cover.", keys: "discord", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-time", title: "Time", desc: "A progress bar, the time played, or nothing.", keys: "discord progress elapsed", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-listen", title: "Listen button", desc: "\"Listen on SoundCloud / YouTube\" opens the song.", keys: "discord", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-custom-label", title: "Extra button text", desc: "An optional second button, e.g. \"Get noxx\".", keys: "discord", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-custom-url", title: "Extra button link", desc: "Must start with https://", keys: "discord url", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-paused", title: "Show while paused", desc: "Keeps the song on your profile when paused, with a Paused badge.", keys: "discord", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "Discord", id: "dc-reset", title: "Reset status", desc: "Back to song name, artist, cover and progress bar.", keys: "discord", need: Need::Discord, ..D },
    Def { tab: Integrations, group: "YouTube", id: "yt-tools", title: "YouTube & YouTube Music", desc: "", keys: "yt-dlp ytdlp download", ..D },
    Def { tab: Integrations, group: "YouTube", id: "album-ver", title: "Album version of music videos", desc: "A music video plays its album track's audio when YouTube Music has the same song, so there are no intros or skits.", keys: "", ..D },
    Def { tab: Integrations, group: "Spotify account", id: "spotify", title: "Spotify", desc: "", keys: "account sign in liked songs", ..D },
    Def { tab: Integrations, group: "Import playlists", id: "imp-spotify", title: "Spotify", desc: "Playlists, albums and tracks by link, or sign in above for your Liked songs.", keys: "import", ..D },
    Def { tab: Integrations, group: "Import playlists", id: "imp-youtube", title: "YouTube", desc: "Import playlists from YouTube.", keys: "import", ..D },
    Def { tab: Integrations, group: "Import playlists", id: "imp-ytmusic", title: "YouTube Music", desc: "Import playlists from YouTube Music.", keys: "import", ..D },
    Def { tab: Integrations, group: "Import playlists", id: "imp-soundcloud", title: "SoundCloud", desc: "Import any public SoundCloud playlist by link.", keys: "import", ..D },
    Def { tab: Integrations, group: "Import playlists", id: "imp-apple", title: "Apple Music", desc: "Playlists and albums by link.", keys: "import", ..D },
    // ------------------------------------------------------------ Storage: what noxx keeps on disk
    Def { tab: Storage, group: "Library", id: "library", title: "Your library", desc: "", keys: "liked playlists count", ..D },
    Def { tab: Storage, group: "Liked songs offline", id: "auto-likes", title: "Keep liked songs downloaded", desc: "New likes download in the background so they play offline and start instantly.", keys: "offline download", ..D },
    Def { tab: Storage, group: "Liked songs offline", id: "auto-likes-max", title: "How many", desc: "Newest likes first.", keys: "offline liked songs", need: Need::AutoLikes, ..D },
    Def { tab: Storage, group: "Song cache", id: "song-cache", title: "Keep songs you play", desc: "Played songs start instantly next time and play offline. The oldest go when the cache is full.", keys: "cache", ..D },
    Def { tab: Storage, group: "Song cache", id: "cache-size", title: "Cache size", desc: "How much disk the song cache may use.", keys: "gb mb limit", need: Need::SongCache, ..D },
    Def { tab: Storage, group: "Song cache", id: "cached", title: "Cached songs", desc: "", keys: "clear cache", ..D },
    Def { tab: Storage, group: "Folders", id: "music", title: "Music folders", desc: "", keys: "my files local folders rescan", ..D },
    Def { tab: Storage, group: "Folders", id: "dl-folder", title: "Download folder", desc: "", keys: "downloads", ..D },
    Def { tab: Storage, group: "Folders", id: "offline", title: "Offline library", desc: "", keys: "downloads downloaded", ..D },
    Def { tab: Storage, group: "Folders", id: "logs", title: "Logs", desc: if cfg!(target_os = "android") { "noxx's log, to send with a bug report. Logins are left out." } else { "noxx's log and crash reports. Send these with a bug report." }, keys: "crash log logs debug bug report share", ..D },
    Def { tab: Storage, group: "Tools", id: "tools", title: "yt-dlp", desc: "", keys: "required tools ytdlp youtube download", ..D },
    // ------------------------------------------------------------ Advanced: the app on your PC
    Def { tab: Advanced, group: "System", id: "tray", title: "Minimize to tray on close", desc: "Closing the window keeps noxx playing in the tray.", keys: "minimise", ..D },
    Def { tab: Advanced, group: "System", id: "autostart", title: "Start with Windows", desc: "noxx starts when you sign in.", keys: "startup boot login autostart launch", ..D },
    Def { tab: Advanced, group: "System", id: "autostart-tray", title: "Start in the tray", desc: "That start opens no window: noxx waits in the tray.", keys: "startup hidden minimized minimised background silent", need: Need::Autostart, ..D },
    Def { tab: Advanced, group: "System", id: "media-keys", title: "Capture media keys", desc: "Play/pause and next keys control noxx. Turn off if another app should get them.", keys: "keyboard play pause windows", ..D },
    Def { tab: Advanced, group: "System", id: "multi", title: "Allow multiple instances", desc: "For testing: lets you start a second window. Applies after restart.", keys: "window", ..D },
    // ------------------------------------------------------------ About
    Def { tab: About, group: "About", id: "app", title: "noxx", desc: "", keys: "version", ..D },
    Def { tab: About, group: "About", id: "keys", title: "Keyboard shortcuts", desc: "See and change the keys for every action.", keys: "hotkeys keys bindings", ..D },
    Def { tab: About, group: "About", id: "diag", title: "Diagnostics", desc: "Copies version and sound details to paste into a bug report.", keys: "bug report copy", ..D },
    Def { tab: About, group: "Updates", id: "updates", title: "Updates", desc: "The switch checks for a newer noxx when it starts.", keys: "check version", ..D },
    // ------------------------------------------------------------ Custom themes
    Def { tab: CustomThemes, group: "Custom themes", id: "themes-info", title: "Colour themes", desc: "noxx draws its own interface, so CSS themes and the CSS editor are gone. Colour-token themes will be importable here.", keys: "css import", ..D },
    // ------------------------------------------------------------ Sound (Tauri's floating Audio panel, fx.js tab order)
    Def { tab: Sound, group: "Enhancer", id: "hq", title: "High Quality", desc: "Glue compression, gentle shelves and warmth.", keys: "enhancer audio", ..D },
    Def { tab: Sound, group: "Enhancer", id: "hq-engine", title: "Engine", desc: "Three flavours of the enhancer.", keys: "enhancer enhancement", need: Need::Enhancer, ..D },
    Def { tab: Sound, group: "Enhancer", id: "hq-vocal", title: "Vocal clarity", desc: "Brings voices forward.", keys: "enhancer voice", need: Need::Enhancer, ..D },
    Def { tab: Sound, group: "Enhancer", id: "hq-air", title: "High-end air", desc: "Adds sparkle to the top end.", keys: "enhancer treble", need: Need::Enhancer, ..D },
    Def { tab: Sound, group: "Enhancer", id: "hq-bass", title: "Bass depth", desc: "Adds weight to the low end.", keys: "enhancer low", need: Need::Enhancer, ..D },
    Def { tab: Sound, group: "Enhancer", id: "normalize", title: "Normalize volume", desc: "Evens out loud and quiet songs.", keys: "loudness", ..D },
    Def { tab: Sound, group: "Speed and pitch", id: "speed", title: "Speed", desc: "Faster or slower, same pitch.", keys: "tempo", ..D },
    Def { tab: Sound, group: "Speed and pitch", id: "speed-pitch", title: "Speed (pitch)", desc: "Like a tape: faster is higher.", keys: "tempo nightcore slowed", ..D },
    Def { tab: Sound, group: "Speed and pitch", id: "pitch", title: "Pitch", desc: "Higher or lower, same speed.", keys: "semitones key", ..D },
    Def { tab: Sound, group: "Speed and pitch", id: "gain", title: "Volume gain", desc: "Makes the music louder or quieter on top of the volume. 100% leaves it as it is.", keys: "loudness boost amplify louder quieter", ..D },
    Def { tab: Sound, group: "Audio effects", id: "fx-reverb", title: "Reverb", desc: "Room echo around the sound.", keys: "fx", ..D },
    Def { tab: Sound, group: "Audio effects", id: "fx-dist", title: "Distortion", desc: "Crunchy, overdriven sound.", keys: "fx", ..D },
    Def { tab: Sound, group: "Audio effects", id: "fx-echo", title: "Echo", desc: "Repeats that fade out.", keys: "fx delay", ..D },
    Def { tab: Sound, group: "Equalizer", id: "tone-low", title: "Low (200 Hz)", desc: "Bass.", keys: "eq bass tone", ..D },
    Def { tab: Sound, group: "Equalizer", id: "tone-mid", title: "Mid (1 kHz)", desc: "Voices and most instruments.", keys: "eq tone", ..D },
    Def { tab: Sound, group: "Equalizer", id: "tone-high", title: "High (4 kHz)", desc: "Treble and detail.", keys: "eq treble tone", ..D },
    Def { tab: Sound, group: "Equalizer", id: "eq", title: "10-band equalizer", desc: "Drag a band. Double-click resets it.", keys: "eq bands", ..D },
    Def { tab: Sound, group: "Sleep", id: "sleep", title: "Sleep timer", desc: "", keys: "stop pause timer", ..D },
    Def { tab: Sound, group: "Presets", id: "presets", title: "Presets", desc: "", keys: "sound", ..D },
    Def { tab: Sound, group: "Presets", id: "custom-presets", title: "Your presets", desc: "Sounds you saved. Use, rename or delete them.", keys: "custom saved save rename delete my own", ..D },
    Def { tab: Sound, group: "Presets", id: "sound-reset", title: "Reset audio settings", desc: "Turns every sound change off.", keys: "default", ..D },
    Def { tab: Sound, group: "Output", id: "out-device", title: "Output device", desc: "Where noxx plays.", keys: "speakers headphones audio device", ..D },
    Def { tab: Sound, group: "Output", id: "open-panel", title: "Sound panel", desc: "The same controls in a card above the player bar.", keys: "audio popup floating card player bar", ..D },
];

/// The row with this id.
pub fn def(id: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.id == id)
}

/// Rows about things a phone does not have (windows, the tray, the mouse,
/// media keys, Discord, yt-dlp, opening folders, the desktop updater).
const DESKTOP_ONLY: &[&str] = &[
    "no-hand", "mini-open", "mini-pos", "mini-cover", "mini-viz", "mini-min",
    "discord", "dc-shows", "dc-line1", "dc-line2", "dc-image", "dc-large-text", "dc-logo", "dc-time", "dc-listen",
    "dc-custom-label", "dc-custom-url", "dc-paused", "dc-reset", "yt-tools", "tools",
    "tray", "autostart", "autostart-tray", "media-keys", "multi", "keys", "updates",
    // Android routes the sound itself (headphones and Bluetooth take over on their own);
    // cpal's list there also holds the earpiece and telephony outputs, and pinning one
    // would stop the output following what is plugged in.
    "out-device",
    // Android always pauses when the output goes away (NoxxMedia's BECOMING_NOISY
    // receiver), whatever this switch says.
    "unplug",
];

/// Rows the compact (phone) layout has nothing for: it has no side bar, top-bar search
/// box, right panel, player bar (only the mini player) or frosted cards. A tablet in the
/// desktop layout would want them back; Android is always compact for now, so they are
/// left out by platform.
const NO_EFFECT_ON_PHONE: &[&str] = &[
    // The side bar and the top bar.
    "nx-layout", "rail", "search-pos",
    // The desktop player bar's wave: the mini player has none ("m3-cover" shapes the mini
    // player and Now playing covers, so it stays).
    "bar-wave",
    // The right panel: phone Now playing shows neither Up next nor the artist and
    // credits cards, and has no right-panel banner.
    "np-next", "np-artist", "np-credits", "ban-track",
    // Glass blur frosts the floating cards (glow.rs `card_rects` is empty when compact).
    "nx-blur",
];

/// Folder pickers: Android's document picker returns files only (a tree URI is not a
/// path), so music folders and the download folder can't be chosen there yet.
const NEEDS_FOLDER_PICKER: &[&str] = &["music", "dl-folder"];

/// Rows whose setting nothing reads yet, on any platform (kept in the prefs for
/// Tauri compatibility). Left out on the phone, where they were reported as doing
/// nothing; wire them up before taking them out of this list.
const NOT_WIRED: &[&str] = &["ui-alpha", "text-alpha", "docked", "np-tint", "th-hl", "ui-alpha-auto", "clip-fx", "ban-fit", "auto-likes", "auto-likes-max"];

/// Every list of rows the phone leaves out.
const HIDDEN_ON_ANDROID: [&[&str]; 4] = [DESKTOP_ONLY, NO_EFFECT_ON_PHONE, NEEDS_FOLDER_PICKER, NOT_WIRED];

/// Whether the row exists on this platform (Android leaves out the rows above).
pub fn available(d: &Def) -> bool {
    !cfg!(target_os = "android") || !HIDDEN_ON_ANDROID.iter().any(|l| l.contains(&d.id))
}

/// The rows of one tab, in order (only the ones this platform has).
pub fn tab_defs(tab: SettingsTab) -> impl Iterator<Item = &'static Def> {
    DEFS.iter().filter(move |d| d.tab == tab && available(d))
}

/// Whether every word of `q` appears somewhere in the row (the switcher's
/// `matches`: multi-word AND, case-insensitive). An empty query matches all.
pub fn matches(q: &str, tab_name: &str, d: &Def) -> bool {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = format!("{tab_name}\n{}\n{}\n{}\n{}", d.group, d.title, d.desc, d.keys).to_lowercase();
    q.split_whitespace().all(|w| hay.contains(w))
}

/// Byte ranges of `text` to mark for the query's words (merged, in order).
pub fn highlight_ranges(text: &str, q: &str) -> Vec<std::ops::Range<usize>> {
    let lower = text.to_lowercase();
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    // Lower-casing can change byte lengths (rare letters): then mark nothing.
    if lower.len() == text.len() {
        for w in q.split_whitespace().map(str::to_lowercase) {
            let mut from = 0;
            while let Some(i) = lower[from..].find(&w) {
                let s = from + i;
                if !text.is_char_boundary(s) || !text.is_char_boundary(s + w.len()) {
                    break;
                }
                ranges.push(s..s + w.len());
                from = s + w.len();
            }
        }
    }
    ranges.sort_by_key(|r| r.start);
    let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
    for r in ranges {
        match merged.last_mut() {
            Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

/// Translation languages (lyrics.js:54-185 LANGS: code, name).
pub const LANGS: &[(&str, &str)] = &[
    ("af", "Afrikaans"),
    ("sq", "Albanian"),
    ("am", "Amharic"),
    ("ar", "Arabic"),
    ("hy", "Armenian"),
    ("as", "Assamese"),
    ("ay", "Aymara"),
    ("az", "Azerbaijani"),
    ("bm", "Bambara"),
    ("eu", "Basque"),
    ("be", "Belarusian"),
    ("bn", "Bengali"),
    ("bho", "Bhojpuri"),
    ("bs", "Bosnian"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("ceb", "Cebuano"),
    ("ny", "Chichewa"),
    ("zh-CN", "Chinese (Simplified)"),
    ("zh-TW", "Chinese (Traditional)"),
    ("co", "Corsican"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("dv", "Dhivehi"),
    ("doi", "Dogri"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("eo", "Esperanto"),
    ("et", "Estonian"),
    ("ee", "Ewe"),
    ("tl", "Filipino"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("fy", "Frisian"),
    ("gl", "Galician"),
    ("ka", "Georgian"),
    ("de", "German"),
    ("el", "Greek"),
    ("gn", "Guarani"),
    ("gu", "Gujarati"),
    ("ht", "Haitian Creole"),
    ("ha", "Hausa"),
    ("haw", "Hawaiian"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hmn", "Hmong"),
    ("hu", "Hungarian"),
    ("is", "Icelandic"),
    ("ig", "Igbo"),
    ("ilo", "Ilocano"),
    ("id", "Indonesian"),
    ("ga", "Irish"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("jw", "Javanese"),
    ("kn", "Kannada"),
    ("kk", "Kazakh"),
    ("km", "Khmer"),
    ("rw", "Kinyarwanda"),
    ("gom", "Konkani"),
    ("ko", "Korean"),
    ("kri", "Krio"),
    ("ku", "Kurdish (Kurmanji)"),
    ("ckb", "Kurdish (Sorani)"),
    ("ky", "Kyrgyz"),
    ("lo", "Lao"),
    ("la", "Latin"),
    ("lv", "Latvian"),
    ("ln", "Lingala"),
    ("lt", "Lithuanian"),
    ("lg", "Luganda"),
    ("lb", "Luxembourgish"),
    ("mk", "Macedonian"),
    ("mai", "Maithili"),
    ("mg", "Malagasy"),
    ("ms", "Malay"),
    ("ml", "Malayalam"),
    ("mt", "Maltese"),
    ("mi", "Maori"),
    ("mr", "Marathi"),
    ("mni-Mtei", "Meiteilon (Manipuri)"),
    ("lus", "Mizo"),
    ("mn", "Mongolian"),
    ("my", "Myanmar (Burmese)"),
    ("ne", "Nepali"),
    ("no", "Norwegian"),
    ("or", "Odia (Oriya)"),
    ("om", "Oromo"),
    ("ps", "Pashto"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pa", "Punjabi"),
    ("qu", "Quechua"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sm", "Samoan"),
    ("sa", "Sanskrit"),
    ("gd", "Scots Gaelic"),
    ("sr", "Serbian"),
    ("st", "Sesotho"),
    ("sn", "Shona"),
    ("sd", "Sindhi"),
    ("si", "Sinhala"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("so", "Somali"),
    ("es", "Spanish"),
    ("su", "Sundanese"),
    ("sw", "Swahili"),
    ("sv", "Swedish"),
    ("tg", "Tajik"),
    ("ta", "Tamil"),
    ("tt", "Tatar"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("ti", "Tigrinya"),
    ("ts", "Tsonga"),
    ("tr", "Turkish"),
    ("tk", "Turkmen"),
    ("ak", "Twi (Akan)"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("ug", "Uyghur"),
    ("uz", "Uzbek"),
    ("vi", "Vietnamese"),
    ("cy", "Welsh"),
    ("xh", "Xhosa"),
    ("yi", "Yiddish"),
    ("yo", "Yoruba"),
    ("zu", "Zulu"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::TABS;

    fn name(t: SettingsTab) -> &'static str {
        TABS.iter().find(|x| x.0 == t).unwrap().1
    }

    fn search(q: &str) -> Vec<&'static str> {
        TABS.iter()
            .flat_map(|(t, n, _)| tab_defs(*t).filter(move |d| matches(q, n, d)))
            .map(|d| d.id)
            .collect()
    }

    fn groups(t: SettingsTab) -> Vec<&'static str> {
        let mut v: Vec<&str> = Vec::new();
        for d in tab_defs(t) {
            if v.last() != Some(&d.group) {
                v.push(d.group);
            }
        }
        v
    }

    #[test]
    fn ids_are_unique_and_tabs_and_groups_are_contiguous() {
        let mut seen = std::collections::HashSet::new();
        for d in DEFS {
            assert!(seen.insert(d.id), "duplicate id {}", d.id);
        }
        let mut done_tabs: Vec<SettingsTab> = Vec::new();
        let mut done_groups: Vec<(SettingsTab, &str)> = Vec::new();
        let mut last: Option<(SettingsTab, &str)> = None;
        for d in DEFS {
            if last.map(|l| l.0) != Some(d.tab) {
                assert!(!done_tabs.contains(&d.tab), "tab {:?} split", d.tab);
                done_tabs.push(d.tab);
            }
            if last != Some((d.tab, d.group)) {
                assert!(!done_groups.contains(&(d.tab, d.group)), "group {} split", d.group);
                done_groups.push((d.tab, d.group));
            }
            last = Some((d.tab, d.group));
        }
        for (t, _, _) in TABS {
            assert!(tab_defs(t).next().is_some(), "{t:?} has no rows");
        }
    }

    #[test]
    fn every_group_has_a_title_and_text_rows_say_something() {
        for d in DEFS {
            assert!(!d.group.is_empty(), "{} has no group", d.id);
            assert!(!d.title.is_empty(), "{} has no title", d.id);
            // No row points the reader to another tab by name.
            assert!(!d.desc.contains(" › "), "{} refers elsewhere: {}", d.id, d.desc);
            if let Some(s) = d.see {
                assert!(def(s).is_some(), "{} links to missing {s}", d.id);
            }
        }
    }

    #[test]
    fn desktop_only_rows_exist() {
        for id in HIDDEN_ON_ANDROID.iter().flat_map(|l| l.iter()) {
            assert!(DEFS.iter().any(|d| d.id == *id), "{id} is not a row");
        }
    }

    #[test]
    fn phone_keeps_every_tab_but_advanced_and_the_core_rows() {
        let hidden = |id: &str| HIDDEN_ON_ANDROID.iter().any(|l| l.contains(&id));
        // Advanced is all desktop; every other tab keeps something on a phone.
        for (t, n, _) in TABS {
            let left = DEFS.iter().filter(|d| d.tab == t && !hidden(d.id)).count();
            assert_eq!(left == 0, t == Advanced, "{n}: {left} rows left on Android");
        }
        // What the phone visibly uses stays.
        for id in ["ui-scale", "font-scale", "radius", "th-accent", "bg-source", "bg-media", "ban-media", "reduce", "frame-rate", "cover-shape", "np-cover", "xfade", "eq", "sources", "logs"] {
            assert!(!hidden(id), "{id} is hidden on Android");
        }
    }

    #[test]
    fn a_phone_has_no_desktop_windows_or_startup_rows() {
        for d in DEFS.iter().filter(|d| d.group == "Mini player" || d.need == Need::Autostart || d.desc.contains("tray") || d.title.contains("Windows")) {
            assert!(DESKTOP_ONLY.contains(&d.id), "{} shows on Android", d.id);
        }
    }

    #[test]
    fn tab_order() {
        let tabs: Vec<&str> = TABS.iter().map(|t| t.1).collect();
        assert_eq!(
            tabs,
            ["Interface", "Theme", "Banners", "Tracks", "Integrations", "Storage", "Advanced", "About", "Custom themes", "Sound"]
        );
    }

    #[test]
    fn groups_by_task() {
        assert_eq!(
            groups(Interface),
            ["Size and text", "Layout", "Search", "Player bar", "Now playing panel", "Full-screen karaoke", "Mini player", "Motion", "Performance"]
        );
        assert_eq!(groups(Theme), ["Colours", "Background", "Glass", "Now playing glow"]);
        assert_eq!(groups(Banners), ["Banners"]);
        assert_eq!(groups(Tracks), ["Playback", "Recommendations", "Home and Discover", "Lyrics", "Devices"]);
        assert_eq!(groups(Integrations), ["SoundCloud", "Discord", "YouTube", "Spotify account", "Import playlists"]);
        assert_eq!(groups(Storage), ["Library", "Liked songs offline", "Song cache", "Folders", "Tools"]);
        assert_eq!(groups(Advanced), ["System"]);
    }

    #[test]
    fn frame_rate_sits_with_motion_not_performance() {
        assert_eq!(def("frame-rate").unwrap().group, "Motion");
        assert_eq!(def("reduce").unwrap().group, "Motion");
        assert_eq!(def("perf").unwrap().group, "Performance");
        assert_eq!(def("frame-rate").unwrap().need, Need::None);
        assert!(search("fps").contains(&"frame-rate"));
    }

    #[test]
    fn every_background_and_glow_control_is_in_one_place() {
        for id in ["bg-source", "nx-glow", "cover-bg-k", "mesh-follow", "mesh-cover", "bg-media", "bg-op", "bg-blur", "nx-dim", "nx-glass", "nx-blur", "np-glow", "np-glow-k"] {
            assert_eq!(def(id).unwrap().tab, Theme, "{id}");
        }
        // The source picker comes first, its sliders under it.
        let th: Vec<&str> = tab_defs(Theme).map(|d| d.id).collect();
        let pos = |id: &str| th.iter().position(|x| *x == id).unwrap();
        assert!(pos("bg-source") < pos("nx-glow") && pos("nx-glow") < pos("bg-blur"));
        // Banners hold only the banner.
        assert!(tab_defs(Banners).all(|d| d.id.starts_with("ban-")));
    }

    #[test]
    fn source_rows_show_only_for_their_source() {
        let mut p = Prefs::default();
        set_bg_source(&mut p, BgSource::Glow, None);
        assert_eq!(bg_source(&p), BgSource::Glow);
        assert!(Need::Glow.on(&p) && !Need::Mesh.on(&p) && !Need::Image.on(&p) && Need::AnyBg.on(&p));
        set_bg_source(&mut p, BgSource::Image, Some("a.png".into()));
        assert_eq!(bg_source(&p), BgSource::Image);
        assert!(!p.cover_bg && !p.mesh);
        // Leaving Image keeps the picture for next time.
        set_bg_source(&mut p, BgSource::Mesh, None);
        assert_eq!(bg_source(&p), BgSource::Mesh);
        assert_eq!(p.bg_media, None);
        assert_eq!(p.bg_media_last.as_deref(), Some("a.png"));
        set_bg_source(&mut p, BgSource::None, None);
        assert_eq!(bg_source(&p), BgSource::None);
        assert!(!Need::AnyBg.on(&p));
    }

    #[test]
    fn album_finds_every_album_control() {
        let hits = search("album");
        for id in ["nx-glow", "bg-source", "cover-bg-k", "np-glow", "albums", "album-ver", "th-mode"] {
            assert!(hits.contains(&id), "\"album\" misses {id}: {hits:?}");
        }
        // Results come in tab order, rows in page order.
        let pos = |id: &str| hits.iter().position(|x| *x == id).unwrap();
        assert!(pos("albums") < pos("th-mode"));
        assert!(pos("th-mode") < pos("bg-source") && pos("bg-source") < pos("nx-glow"));
        assert!(pos("nx-glow") < pos("np-glow"));
        assert!(pos("np-glow") < pos("album-ver"));
    }

    #[test]
    fn search_is_multi_word_and_case_insensitive() {
        assert_eq!(search("COVER strength").first(), Some(&"cover-bg-k"));
        assert!(search("glow strength").contains(&"np-glow-k"));
        assert!(search("nothing like this anywhere").is_empty());
        assert_eq!(search("").len(), DEFS.len());
        // Tab names, group titles and Tauri's old names count.
        assert!(search("mini player").contains(&"mini-viz"));
        assert!(search("karaoke word highlighting").contains(&"ly-karaoke"));
        assert!(matches("tracks lyrics", name(Tracks), def("ly-speed").unwrap()));
    }

    #[test]
    fn highlights_merge_and_keep_case() {
        assert_eq!(highlight_ranges("Album glow", "album"), vec![0..5]);
        assert_eq!(highlight_ranges("Cover background", "cover back"), vec![0..5, 6..10]);
        assert_eq!(highlight_ranges("aaa", "a aa"), vec![0..3]);
        assert!(highlight_ranges("Speed", "").is_empty());
        assert_eq!(highlight_ranges("x Glow glow", "GLOW"), vec![2..6, 7..11]);
    }

    #[test]
    fn needs_follow_the_parent_switch() {
        let mut p = Prefs::default();
        assert!(!def("cover-shape").unwrap().need.on(&p));
        p.cover_morph = false;
        assert!(def("cover-shape").unwrap().need.on(&p));
        p.banners = false;
        assert!(!def("ban-fade").unwrap().need.on(&p));
        p.banners = true;
        assert!(def("ban-fade").unwrap().need.on(&p));
        p.theme_mode = ThemeMode::Auto;
        assert!(!def("th-int").unwrap().need.on(&p));
        p.discord_rpc = false;
        assert!(!def("dc-line1").unwrap().need.on(&p));
        for d in DEFS {
            assert_eq!(d.need == Need::None, d.need.hint().is_empty(), "{}", d.id);
        }
    }

    #[test]
    fn languages() {
        assert!(LANGS.len() > 120);
        assert!(LANGS.iter().any(|l| l.0 == "en"));
        assert!(LANGS.iter().any(|l| l.0 == "zh-CN"));
    }
}
