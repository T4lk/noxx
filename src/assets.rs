//! Embedded assets: Inter for text, Lucide for icons (noxx-switcher's assets.rs).
//!
//! Only the Lucide icons listed here are compiled in; the component
//! library's own default icons come from `gpui_kit::assets::Assets`.
//! An icon missing from this list renders as nothing, so add every
//! `IconName` a view uses.

use gpui_kit::assets::{Assets, IconName, icon_assets};
use gpui_kit::*;
use std::borrow::Cow;

icon_assets!(
    pub AppIcons,
    [
        ArrowLeft,
        ArrowUpLeft,
        ArrowRight,
        AudioLines,
        AudioWaveform,
        BadgeCheck,
        Calendar,
        CalendarDays,
        Crown,
        Ban,
        Brush,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        CircleCheck,
        CircleMinus,
        CirclePlay,
        CircleX,
        Clock,
        Cloud,
        Compass,
        Copy,
        Disc3,
        Download,
        Ellipsis,
        Expand,
        ExternalLink,
        Gauge,
        FileMusic,
        Flame,
        Folder,
        FolderOpen,
        GripVertical,
        HardDrive,
        Headphones,
        Heart,
        House,
        Image,
        Import,
        Infinity,
        Info,
        Keyboard,
        Languages,
        LayoutDashboard,
        Layers,
        Library,
        Link,
        ListEnd,
        ListMusic,
        ListPlus,
        LoaderCircle,
        LogIn,
        LogOut,
        MicVocal,
        Minus,
        Moon,
        Music,
        Music2,
        Palette,
        Pause,
        Pencil,
        PictureInPicture2,
        Play,
        Plug,
        Plus,
        Puzzle,
        Radio,
        RefreshCw,
        Repeat,
        Repeat1,
        RotateCcw,
        Search,
        Settings,
        Shrink,
        Shuffle,
        SkipBack,
        SkipForward,
        SlidersHorizontal,
        SlidersVertical,
        Sparkles,
        Square,
        Sun,
        Sunrise,
        Target,
        Telescope,
        Timer,
        Trash,
        TriangleAlert,
        Upload,
        User,
        Volume,
        Volume1,
        Volume2,
        VolumeX,
        WandSparkles,
        X,
        Zap,
        Activity,
        AppWindow,
        Blend,
        CircleDot,
        Contrast,
        Droplet,
        Eye,
        Frame,
        Globe,
        Hand,
        Monitor,
        MousePointer,
        PanelBottom,
        PanelLeft,
        Power,
        Ruler,
        Shapes,
        SquareRoundCorner,
        SunMoon,
        SwatchBook,
        Tv,
        Type,
        Wind,
        Wrench,
        ZoomIn
    ]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == MARK {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../brand/noxx-mark.svg"
            ))));
        }
        if path == HEART_FILL {
            return Ok(Some(Cow::Borrowed(HEART_FILL_SVG.as_bytes())));
        }
        if let Some(bytes) = AppIcons.load(path)? {
            return Ok(Some(bytes));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(AppIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Inter 4.1 static weights (SIL OFL 1.1, see assets/fonts/OFL-Inter.txt).
/// Static files, because DirectWrite does not pick weights out of the
/// variable font when it is loaded from memory.
pub const INTER: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/Inter-ExtraBold.ttf"),
];
pub const INTER_FAMILY: &str = "Inter";

/// Noto Sans Regular (SIL OFL 1.1, see assets/fonts/OFL-NotoSans.txt), Android only.
/// GPUI resolves a missing family through a fixed fallback stack (Helvetica, Segoe UI,
/// Noto Sans, DejaVu Sans, Arial, ...) and panics when none of it is installed. Recent
/// Android (Pixel, Android 16) ships none of those, and gpui-component probes a missing
/// family on start-up, so noxx brings the stack's "Noto Sans" itself.
#[cfg(target_os = "android")]
pub const NOTO_SANS: &[u8] = include_bytes!("../assets/fonts/NotoSans-Regular.ttf");

/// The noxx mark (one path, `currentColor`).
pub const MARK: &str = "brand/mark.svg";

/// The mark at `size` px, tinted with `color`.
pub fn mark(size: f32, color: Hsla) -> Svg {
    svg()
        .path(MARK)
        .flex_none()
        .size(crate::theme::px(size))
        .text_color(color)
}

/// Lucide's heart, filled: the liked heart (the icon set only has the outline). Stroked as
/// well, so it covers exactly the outline's shape.
pub const HEART_FILL: &str = "noxx/heart-fill.svg";
const HEART_FILL_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5"/></svg>"#;

/// The heart for a song: filled when liked, the outline otherwise.
pub fn heart(liked: bool, size: f32, color: Hsla) -> Svg {
    if liked {
        svg().path(HEART_FILL).flex_none().size(crate::theme::px(size)).text_color(color)
    } else {
        icon(IconName::Heart, size, color)
    }
}

/// A Lucide icon at `size` px, tinted with `color`.
pub fn icon(name: IconName, size: f32, color: Hsla) -> Svg {
    svg()
        .path(name.path())
        .flex_none()
        .size(crate::theme::px(size))
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::AppAssets;
    use gpui_kit::AssetSource;

    /// An icon missing from `icon_assets!` renders as nothing and logs on every frame.
    #[test]
    fn every_icon_a_view_names_is_embedded() {
        fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    for rest in text.split("IconName::").skip(1) {
                        let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                        if !name.is_empty() {
                            out.push(name);
                        }
                    }
                }
            }
        }
        let mut names = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut names);
        names.sort();
        names.dedup();
        assert!(names.len() > 50, "found only {names:?}");
        for name in names {
            // "PictureInPicture2" -> "icons/picture-in-picture-2.svg".
            let mut file = String::new();
            let mut last = ' ';
            for c in name.chars() {
                if (c.is_ascii_uppercase() && last != ' ') || (c.is_ascii_digit() && !last.is_ascii_digit()) {
                    file.push('-');
                }
                file.push(c.to_ascii_lowercase());
                last = c;
            }
            let path = format!("icons/{file}.svg");
            assert!(matches!(AppAssets.load(&path), Ok(Some(_))), "IconName::{name} ({path}) is not embedded");
        }
    }
}
