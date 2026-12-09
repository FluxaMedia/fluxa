use super::*;

pub fn track_item(t: &Track) -> HashMap<String, Val> {
    let text = |v: &Option<String>| v.clone().map_or(Val::Missing, Val::Str);
    let tags = if t.tags.is_empty() {
        Val::Missing
    } else {
        Val::List(t.tags.iter().cloned().map(Val::Str).collect())
    };
    [
        ("lang", text(&t.lang)),
        ("title", text(&t.title)),
        ("codec", text(&t.codec)),
        ("channels", text(&t.channels)),
        ("tags", tags.clone()),
        ("tag", tags),
        ("default", Val::Bool(t.default)),
        ("forced", Val::Bool(t.forced)),
        ("hearingimpaired", Val::Bool(t.hearing_impaired)),
        ("commentary", Val::Bool(t.commentary)),
        ("dub", Val::Bool(t.dub)),
        ("original", Val::Bool(t.original)),
        ("visualimpaired", Val::Bool(t.visual_impaired)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

pub(super) fn track_list(tracks: &[Track]) -> Val {
    if tracks.is_empty() {
        Val::Missing
    } else {
        Val::Items(tracks.iter().map(track_item).collect())
    }
}

pub(super) fn lang_lookup(s: &str, f: impl Fn(&vocab::Language) -> String) -> Val {
    Val::Str(
        vocab::language_by_name(s)
            .map(f)
            .unwrap_or_else(|| s.to_string()),
    )
}

#[derive(Clone, Debug, Default)]
pub struct UserLists {
    pub languages: Vec<String>,
    pub resolutions: Vec<String>,
    pub qualities: Vec<String>,
    pub visual_tags: Vec<String>,
    pub audio_tags: Vec<String>,
    pub audio_channels: Vec<String>,
}

pub struct FormatInput<'a> {
    pub stream: &'a ParsedStream,
    pub request: &'a RequestContext,
    pub addon_name: &'a str,
    pub user: &'a UserLists,
}

pub(super) fn strs(v: &[String]) -> Val {
    if v.is_empty() {
        Val::Missing
    } else {
        Val::List(v.iter().cloned().map(Val::Str).collect())
    }
}

pub(super) fn opt_str(v: &Option<String>) -> Val {
    v.clone().map_or(Val::Missing, Val::Str)
}

pub(super) fn sorted_by_pref(values: &[String], pref: &[String]) -> Vec<String> {
    let mut preferred: Vec<String> = pref
        .iter()
        .filter(|p| values.contains(p))
        .cloned()
        .collect();
    preferred.extend(values.iter().filter(|v| !pref.contains(v)).cloned());
    preferred
}

pub(super) fn season_format(prefix: char, list: &[u32]) -> Val {
    match (list.first(), list.last()) {
        (Some(a), Some(b)) if a == b => Val::Str(format!("{prefix}{a:02}")),
        (Some(a), Some(b)) => Val::Str(format!("{prefix}{a:02}-{b:02}")),
        _ => Val::Missing,
    }
}

pub(super) fn nums(v: &[u32]) -> Val {
    if v.is_empty() {
        Val::Missing
    } else {
        Val::List(v.iter().map(|n| Val::Num(f64::from(*n))).collect())
    }
}

pub fn lookup(input: &FormatInput, path: &str) -> Val {
    let s = input.stream;
    let (group, prop) = path.split_once('.').unwrap_or((path, ""));
    match group {
        "config" => match prop {
            "addonname" => Val::Str(input.addon_name.to_string()),
            _ => Val::Missing,
        },
        "service" => match (prop, &s.service) {
            ("id", Some(svc)) => Val::Str(svc.id.clone()),
            ("shortname", Some(svc)) => vocab::service_by_id(&svc.id)
                .map_or(Val::Missing, |d| Val::Str(d.short_name.clone())),
            ("name", Some(svc)) => {
                vocab::service_by_id(&svc.id).map_or(Val::Missing, |d| Val::Str(d.name.clone()))
            }
            ("cached", Some(svc)) => Val::Bool(svc.cached),
            _ => Val::Missing,
        },
        "addon" => match prop {
            "presetid" => Val::Str(s.addon.preset_id.clone()),
            "name" => Val::Str(s.addon.name.clone()),
            _ => Val::Missing,
        },
        "metadata" => match prop {
            "type" => Val::Str(format!("{:?}", input.request.media_type).to_lowercase()),
            "isanime" => Val::Bool(input.request.is_anime),
            "title" => input
                .request
                .titles
                .first()
                .map_or(Val::Missing, |t| Val::Str(t.title.clone())),
            "year" => input
                .request
                .year
                .map_or(Val::Missing, |y| Val::Num(f64::from(y))),
            "season" => input
                .request
                .season
                .map_or(Val::Missing, |n| Val::Num(f64::from(n))),
            "episode" => input
                .request
                .episode
                .map_or(Val::Missing, |n| Val::Num(f64::from(n))),
            "genres" => strs(&input.request.genres),
            _ => Val::Missing,
        },
        "user" => match prop {
            "languages" => strs(&input.user.languages),
            "resolutions" => strs(&input.user.resolutions),
            "qualities" => strs(&input.user.qualities),
            "visualtags" => strs(&input.user.visual_tags),
            "audiotags" => strs(&input.user.audio_tags),
            "audiochannels" => strs(&input.user.audio_channels),
            _ => Val::Missing,
        },
        "stream" => stream_prop(input, prop),
        _ => Val::Missing,
    }
}

pub(super) fn stream_prop(input: &FormatInput, prop: &str) -> Val {
    let s = input.stream;
    let p = &s.parsed;
    let langs = sorted_by_pref(&p.languages, &input.user.languages);
    let user_langs: Vec<String> = langs
        .iter()
        .filter(|l| input.user.languages.contains(l))
        .cloned()
        .collect();
    let flags = |l: &[String]| -> Vec<String> {
        l.iter()
            .filter_map(|n| vocab::language_by_name(n).map(|x| x.flag.to_string()))
            .collect()
    };
    let codes = |l: &[String]| -> Vec<String> {
        l.iter()
            .filter_map(|n| vocab::language_by_name(n).map(|x| x.iso2.to_uppercase()))
            .collect()
    };
    let small = |l: &[String]| -> Vec<String> {
        l.iter()
            .filter_map(|n| vocab::language_by_name(n).map(|x| x.iso1.to_string()))
            .collect()
    };
    match prop {
        "type" => Val::Str(s.stream_type.as_str().to_string()),
        "proxied" => Val::Bool(!s.request_headers.is_empty()),
        "library" => Val::Bool(s.library),
        "idmatched" => Val::Bool(s.id_matched),
        "indexer" => opt_str(&s.indexer),
        "message" => opt_str(&s.message),
        "infohash" => s
            .torrent
            .as_ref()
            .map_or(Val::Missing, |t| Val::Str(t.info_hash.clone())),
        "filename" => opt_str(&s.filename),
        "foldername" => opt_str(&s.folder_name),
        "size" => s.size.map_or(Val::Missing, |n| Val::Num(n as f64)),
        "foldersize" => s.folder_size.map_or(Val::Missing, |n| Val::Num(n as f64)),
        "bitrate" => s.bitrate.map_or(Val::Missing, |n| Val::Num(n as f64)),
        "duration" => s.duration.map_or(Val::Missing, |n| Val::Num(n as f64)),
        "container" => opt_str(&p.container),
        "extension" => opt_str(&p.extension),
        "mediainfoquality" => s
            .media_info_quality
            .map_or(Val::Missing, |q| Val::Str(q.as_str().into())),
        "quality" => opt_str(&p.quality),
        "resolution" => opt_str(&p.resolution),
        "encode" => opt_str(&p.encode),
        "network" => opt_str(&p.network),
        "visualtags" => strs(&sorted_by_pref(&p.visual_tags, &input.user.visual_tags)),
        "audiotags" => strs(&sorted_by_pref(&p.audio_tags, &input.user.audio_tags)),
        "audiochannels" => strs(&sorted_by_pref(
            &p.audio_channels,
            &input.user.audio_channels,
        )),
        "languages" => strs(&langs),
        "languageemojis" => strs(&flags(&langs)),
        "languagecodes" => strs(&codes(&langs)),
        "smalllanguagecodes" => strs(&small(&langs)),
        "ulanguages" => strs(&user_langs),
        "ulanguageemojis" => strs(&flags(&user_langs)),
        "ulanguagecodes" => strs(&codes(&user_langs)),
        "usmalllanguagecodes" => strs(&small(&user_langs)),
        "dubbed" => Val::Bool(p.dubbed),
        "subbed" => Val::Bool(p.subbed),
        "subtitles" => strs(&p.subtitles),
        "title" => opt_str(&p.title),
        "year" => opt_str(&p.year),
        "country" => opt_str(&p.country),
        "date" => opt_str(&p.date),
        "releasegroup" => opt_str(&p.release_group),
        "site" => opt_str(&p.site),
        "editions" => strs(&p.editions),
        "repack" => Val::Bool(p.repack),
        "proper" => Val::Bool(p.proper),
        "regraded" => Val::Bool(p.regraded),
        "uncensored" => Val::Bool(p.uncensored),
        "unrated" => Val::Bool(p.unrated),
        "upscaled" => Val::Bool(p.upscaled),
        "seasonpack" => Val::Bool(p.season_pack),
        "seasons" => nums(&p.seasons),
        "formattedseasons" => season_format('S', &p.seasons),
        "folderseasons" => nums(&p.folder_seasons),
        "formattedfolderseasons" => season_format('S', &p.folder_seasons),
        "episodes" => nums(&p.episodes),
        "formattedepisodes" => season_format('E', &p.episodes),
        "folderepisodes" => nums(&p.folder_episodes),
        "formattedfolderepisodes" => season_format('E', &p.folder_episodes),
        "seasonepisode" => {
            let parts: Vec<Val> = [
                season_format('S', &p.seasons),
                season_format('E', &p.episodes),
            ]
            .into_iter()
            .filter(|v| !v.is_missing())
            .collect();
            if parts.is_empty() {
                Val::Missing
            } else {
                Val::List(parts)
            }
        }
        "episodetitle" => opt_str(&p.episode_title),
        "audiotracks" => track_list(&s.audio_tracks),
        "subtitletracks" => track_list(&s.subtitle_tracks),
        "seeders" => s.seeders().map_or(Val::Missing, |n| Val::Num(f64::from(n))),
        "private" => s
            .torrent
            .as_ref()
            .map_or(Val::Missing, |t| Val::Bool(t.private)),
        "freeleech" => s
            .torrent
            .as_ref()
            .map_or(Val::Missing, |t| Val::Bool(t.freeleech)),
        "age" => s.age.map_or(Val::Missing, |h| {
            if h < 24.0 {
                Val::Str(format!("{}h", h.floor() as u64))
            } else {
                Val::Str(format!("{}d", (h / 24.0).floor() as u64))
            }
        }),
        "agehours" => s.age.map_or(Val::Missing, Val::Num),
        "seadex" => s
            .seadex
            .as_ref()
            .map_or(Val::Missing, |x| Val::Bool(x.is_seadex)),
        "seadexbest" => s
            .seadex
            .as_ref()
            .map_or(Val::Missing, |x| Val::Bool(x.is_best)),
        "regexscore" => Val::Num(s.regex_score),
        "sescore" => Val::Num(s.stream_expression_score),
        "regexmatched" => s
            .regex_matched
            .as_ref()
            .and_then(|m| m.name.clone())
            .map_or(Val::Missing, Val::Str),
        "semmatched" | "sematched" => s
            .stream_expression_matched
            .as_ref()
            .and_then(|m| m.name.clone())
            .map_or(Val::Missing, Val::Str),
        _ => Val::Missing,
    }
}
