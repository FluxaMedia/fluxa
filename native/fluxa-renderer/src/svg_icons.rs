//! One icon source for every native host.
//!
//! The UI crate only asks for a named texture. Desktop and Android upload the
//! same SVG bytes into their own WGPU/egui renderer, so responsive layout does
//! not create a second, visually different icon set.

use resvg::usvg::{Options, Tree};
use tiny_skia::{Pixmap, Transform};

pub const ICON_SIZE: u32 = 128;

pub const ICONS: &[(&str, &str)] = &[
    ("About", include_str!("../assets/icons/About.svg")),
    ("AboutFill", include_str!("../assets/icons/AboutFill.svg")),
    ("Account", include_str!("../assets/icons/Account.svg")),
    ("AccountFill", include_str!("../assets/icons/AccountFill.svg")),
    ("Add-ons", include_str!("../assets/icons/Add-ons.svg")),
    ("Appearance", include_str!("../assets/icons/Appearance.svg")),
    ("AppearanceFill", include_str!("../assets/icons/AppearanceFill.svg")),
    ("ArrowLeft", include_str!("../assets/icons/ArrowLeft.svg")),
    ("ArrowRight", include_str!("../assets/icons/ArrowRight.svg")),
    ("ArrowUpRight", include_str!("../assets/icons/ArrowUpRight.svg")),
    ("AudioLines", include_str!("../assets/icons/AudioLines.svg")),
    ("AudioSubtitles", include_str!("../assets/icons/AudioSubtitles.svg")),
    ("AudioSubtitlesFill", include_str!("../assets/icons/AudioSubtitlesFill.svg")),
    ("Ban", include_str!("../assets/icons/Ban.svg")),
    ("BanFill", include_str!("../assets/icons/BanFill.svg")),
    ("Bookmark", include_str!("../assets/icons/Bookmark.svg")),
    ("BookmarkFill", include_str!("../assets/icons/BookmarkFill.svg")),
    ("Calendar", include_str!("../assets/icons/Calendar.svg")),
    ("CalendarFill", include_str!("../assets/icons/CalendarFill.svg")),
    ("Captions", include_str!("../assets/icons/Captions.svg")),
    ("CaptionsFill", include_str!("../assets/icons/CaptionsFill.svg")),
    ("Cast", include_str!("../assets/icons/Cast.svg")),
    ("CastFill", include_str!("../assets/icons/CastFill.svg")),
    ("Check", include_str!("../assets/icons/Check.svg")),
    ("ChevronDown", include_str!("../assets/icons/ChevronDown.svg")),
    ("ChevronLeft", include_str!("../assets/icons/ChevronLeft.svg")),
    ("ChevronRight", include_str!("../assets/icons/ChevronRight.svg")),
    ("ChevronUp", include_str!("../assets/icons/ChevronUp.svg")),
    ("CircleCheck", include_str!("../assets/icons/CircleCheck.svg")),
    ("CircleCheckFill", include_str!("../assets/icons/CircleCheckFill.svg")),
    ("Close", include_str!("../assets/icons/Close.svg")),
    ("Content", include_str!("../assets/icons/Content.svg")),
    ("ContentFill", include_str!("../assets/icons/ContentFill.svg")),
    ("Controller", include_str!("../assets/icons/Controller.svg")),
    ("ControllerFill", include_str!("../assets/icons/ControllerFill.svg")),
    ("Copy", include_str!("../assets/icons/Copy.svg")),
    ("CopyFill", include_str!("../assets/icons/CopyFill.svg")),
    ("CornersIn", include_str!("../assets/icons/CornersIn.svg")),
    ("CornersOut", include_str!("../assets/icons/CornersOut.svg")),
    ("Crown", include_str!("../assets/icons/Crown.svg")),
    ("Delete", include_str!("../assets/icons/Delete.svg")),
    ("Device", include_str!("../assets/icons/Device.svg")),
    ("DeviceFill", include_str!("../assets/icons/DeviceFill.svg")),
    ("Discover", include_str!("../assets/icons/Discover.svg")),
    ("DotsThree", include_str!("../assets/icons/DotsThree.svg")),
    ("Downloads", include_str!("../assets/icons/Downloads.svg")),
    ("Edit", include_str!("../assets/icons/Edit.svg")),
    ("Eye", include_str!("../assets/icons/Eye.svg")),
    ("EyeOff", include_str!("../assets/icons/EyeOff.svg")),
    ("Film", include_str!("../assets/icons/Film.svg")),
    ("FilmFill", include_str!("../assets/icons/FilmFill.svg")),
    ("Flag", include_str!("../assets/icons/Flag.svg")),
    ("FlagFill", include_str!("../assets/icons/FlagFill.svg")),
    ("FolderOpen", include_str!("../assets/icons/FolderOpen.svg")),
    ("Forward10", include_str!("../assets/icons/Forward10.svg")),
    ("Gauge", include_str!("../assets/icons/Gauge.svg")),
    ("GaugeFill", include_str!("../assets/icons/GaugeFill.svg")),
    ("General", include_str!("../assets/icons/General.svg")),
    ("Heart", include_str!("../assets/icons/Heart.svg")),
    ("HeartFill", include_str!("../assets/icons/HeartFill.svg")),
    ("HeartFilled", include_str!("../assets/icons/HeartFill.svg")),
    ("Home", include_str!("../assets/icons/Home.svg")),
    ("ImagePlus", include_str!("../assets/icons/ImagePlus.svg")),
    ("Info", include_str!("../assets/icons/Info.svg")),
    ("InfoFill", include_str!("../assets/icons/InfoFill.svg")),
    ("LayoutGrid", include_str!("../assets/icons/LayoutGrid.svg")),
    ("LayoutGridFill", include_str!("../assets/icons/LayoutGridFill.svg")),
    ("Library", include_str!("../assets/icons/Library.svg")),
    ("List", include_str!("../assets/icons/List.svg")),
    ("Live", include_str!("../assets/icons/Live.svg")),
    ("LoaderCircle", include_str!("../assets/icons/LoaderCircle.svg")),
    ("Lock", include_str!("../assets/icons/Lock.svg")),
    ("LockFill", include_str!("../assets/icons/LockFill.svg")),
    ("MessageSquare", include_str!("../assets/icons/MessageSquare.svg")),
    ("MessageSquareFill", include_str!("../assets/icons/MessageSquareFill.svg")),
    ("Metadatakit", include_str!("../assets/icons/Metadatakit.svg")),
    ("MetadatakitFill", include_str!("../assets/icons/MetadatakitFill.svg")),
    ("Minus", include_str!("../assets/icons/Minus.svg")),
    ("Movie", include_str!("../assets/icons/Movie.svg")),
    ("NavHome", include_str!("../assets/icons/NavHome.svg")),
    ("NavHomeFill", include_str!("../assets/icons/NavHomeFill.svg")),
    ("NavLibrary", include_str!("../assets/icons/NavLibrary.svg")),
    ("NavLibraryFill", include_str!("../assets/icons/NavLibraryFill.svg")),
    ("NavMovies", include_str!("../assets/icons/NavMovies.svg")),
    ("NavMoviesFill", include_str!("../assets/icons/NavMoviesFill.svg")),
    ("NavSearch", include_str!("../assets/icons/NavSearch.svg")),
    ("NavSearchFill", include_str!("../assets/icons/NavSearchFill.svg")),
    ("NavSeries", include_str!("../assets/icons/NavSeries.svg")),
    ("NavSeriesFill", include_str!("../assets/icons/NavSeriesFill.svg")),
    ("PaperPlaneRight", include_str!("../assets/icons/PaperPlaneRight.svg")),
    ("PauseFilled", include_str!("../assets/icons/PauseFilled.svg")),
    ("PictureInPicture", include_str!("../assets/icons/PictureInPicture.svg")),
    ("PictureInPictureFill", include_str!("../assets/icons/PictureInPictureFill.svg")),
    ("PlayFilled", include_str!("../assets/icons/PlayFilled.svg")),
    ("Playback", include_str!("../assets/icons/Playback.svg")),
    ("PlaybackFill", include_str!("../assets/icons/PlaybackFill.svg")),
    ("Plugins", include_str!("../assets/icons/Plugins.svg")),
    ("PluginsFill", include_str!("../assets/icons/PluginsFill.svg")),
    ("Plus", include_str!("../assets/icons/Plus.svg")),
    ("Posters", include_str!("../assets/icons/Posters.svg")),
    ("PostersFill", include_str!("../assets/icons/PostersFill.svg")),
    ("Profile", include_str!("../assets/icons/Profile.svg")),
    ("ProfileFill", include_str!("../assets/icons/ProfileFill.svg")),
    ("Queue", include_str!("../assets/icons/Queue.svg")),
    ("QueueFill", include_str!("../assets/icons/QueueFill.svg")),
    ("Refresh", include_str!("../assets/icons/Refresh.svg")),
    ("Rewind10", include_str!("../assets/icons/Rewind10.svg")),
    ("Search", include_str!("../assets/icons/Search.svg")),
    ("Servers", include_str!("../assets/icons/Servers.svg")),
    ("ServersFill", include_str!("../assets/icons/ServersFill.svg")),
    ("Settings", include_str!("../assets/icons/Settings.svg")),
    ("SettingsFill", include_str!("../assets/icons/SettingsFill.svg")),
    ("Shortcuts", include_str!("../assets/icons/Shortcuts.svg")),
    ("ShortcutsFill", include_str!("../assets/icons/ShortcutsFill.svg")),
    ("Shuffle", include_str!("../assets/icons/Shuffle.svg")),
    ("SkipBack", include_str!("../assets/icons/SkipBack.svg")),
    ("SkipBackFill", include_str!("../assets/icons/SkipBackFill.svg")),
    ("SkipForward", include_str!("../assets/icons/SkipForward.svg")),
    ("SkipForwardFill", include_str!("../assets/icons/SkipForwardFill.svg")),
    ("Sliders", include_str!("../assets/icons/Sliders.svg")),
    ("Sparkles", include_str!("../assets/icons/Sparkles.svg")),
    ("Star", include_str!("../assets/icons/Star.svg")),
    ("StarFill", include_str!("../assets/icons/StarFill.svg")),
    ("Streamkit", include_str!("../assets/icons/Streamkit.svg")),
    ("Sun", include_str!("../assets/icons/Sun.svg")),
    ("Swap", include_str!("../assets/icons/Swap.svg")),
    ("Trash", include_str!("../assets/icons/Trash.svg")),
    ("Unlock", include_str!("../assets/icons/Unlock.svg")),
    ("Users", include_str!("../assets/icons/Users.svg")),
    ("UsersFill", include_str!("../assets/icons/UsersFill.svg")),
    ("Volume", include_str!("../assets/icons/Volume.svg")),
    ("VolumeFill", include_str!("../assets/icons/VolumeFill.svg")),
    ("VolumeMuted", include_str!("../assets/icons/VolumeMuted.svg")),
    ("VolumeMutedFill", include_str!("../assets/icons/VolumeMutedFill.svg")),
    ("WatchParty", include_str!("../assets/icons/WatchParty.svg")),
    ("WatchPartyFill", include_str!("../assets/icons/WatchPartyFill.svg")),
    ("Zap", include_str!("../assets/icons/Zap.svg")),
    ("ZapFill", include_str!("../assets/icons/ZapFill.svg")),
    ("ZapFilled", include_str!("../assets/icons/ZapFill.svg")),
];

pub const LOGO_SIZE: u32 = 96;
pub const WORDMARK_SIZE: u32 = 768;

pub const LOGOS: &[(&str, &str)] = &[
    ("anilist", include_str!("../assets/logos/anilist.svg")),
    ("discord", include_str!("../assets/logos/discord.svg")),
    ("github", include_str!("../assets/logos/github.svg")),
    ("imdb", include_str!("../assets/logos/imdb.svg")),
    ("letterboxd", include_str!("../assets/logos/letterboxd.svg")),
    ("mal", include_str!("../assets/logos/mal.svg")),
    (
        "mascot-error",
        include_str!("../assets/logos/mascot-error.svg"),
    ),
    ("report", include_str!("../assets/logos/report.svg")),
    ("mdblist", include_str!("../assets/logos/mdblist.svg")),
    ("metacritic", include_str!("../assets/logos/metacritic.svg")),
    (
        "rt-popcorn-full",
        include_str!("../assets/logos/rt-popcorn-full.svg"),
    ),
    (
        "rt-popcorn-spilled",
        include_str!("../assets/logos/rt-popcorn-spilled.svg"),
    ),
    (
        "rt-tomato-empty",
        include_str!("../assets/logos/rt-tomato-empty.svg"),
    ),
    (
        "rt-tomato-fresh",
        include_str!("../assets/logos/rt-tomato-fresh.svg"),
    ),
    (
        "rt-tomato-rotten",
        include_str!("../assets/logos/rt-tomato-rotten.svg"),
    ),
    ("simkl", include_str!("../assets/logos/simkl.svg")),
    ("stremio", include_str!("../assets/logos/stremio.svg")),
    ("tmdb", include_str!("../assets/logos/tmdb.svg")),
    ("trakt", include_str!("../assets/logos/trakt.svg")),
    ("wordmark", include_str!("../assets/logos/wordmark.svg")),
];

pub fn source(name: &str) -> Option<&'static str> {
    ICONS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, svg)| *svg)
}

pub fn rasterize_svg(source: &[u8], max_side: u32) -> Result<image::RgbaImage, String> {
    let tree = Tree::from_data(source, &Options::default()).map_err(|error| error.to_string())?;
    let size = tree.size();
    let width = size.width().max(1.0);
    let height = size.height().max(1.0);
    let scale = max_side as f32 / width.max(height);
    let output_width = (width * scale).round().max(1.0) as u32;
    let output_height = (height * scale).round().max(1.0) as u32;
    let mut pixmap = Pixmap::new(output_width, output_height)
        .ok_or_else(|| "could not allocate SVG pixmap".to_owned())?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    image::RgbaImage::from_raw(output_width, output_height, pixmap.data().to_vec())
        .ok_or_else(|| "SVG pixmap had an invalid RGBA buffer".to_owned())
}

#[cfg(test)]
mod tests {
    use super::{ICONS, LOGOS, rasterize_svg};

    #[test]
    fn all_shared_svg_icons_rasterize() {
        for (name, source) in ICONS.iter().chain(LOGOS) {
            let image = rasterize_svg(source.as_bytes(), 32)
                .unwrap_or_else(|error| panic!("{name} SVG should rasterize: {error}"));
            assert!(
                image.width() > 0 && image.height() > 0,
                "{name} SVG is empty"
            );
            assert!(
                image.pixels().any(|pixel| pixel[3] > 0),
                "{name} SVG is transparent"
            );
        }
    }
}
