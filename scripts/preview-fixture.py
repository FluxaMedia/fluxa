#!/usr/bin/env python3
import json
import pathlib
import subprocess

root = pathlib.Path(__file__).resolve().parent.parent
out = root / ".preview" / "rich"
art = out / "art"
art.mkdir(parents=True, exist_ok=True)
font = str(next(root.glob("native/**/Archivo*Bold*.ttf"), "DejaVu-Sans-Bold"))

palettes = [
    ("#0f2a4a", "#e0723a"), ("#2b1055", "#d53a9d"), ("#06362f", "#4fc08d"),
    ("#4a1212", "#f2b134"), ("#101828", "#4f8cff"), ("#3a1c40", "#ff8a65"),
    ("#12343b", "#e1b382"), ("#1f1c2c", "#928dab"), ("#233329", "#c9d65b"),
    ("#2d132c", "#ee4540"),
]


def paint(name, width, height, seed, title=None):
    path = art / f"{name}.png"
    dark, light = palettes[seed % len(palettes)]
    cx = width * (30 + seed * 17 % 50) // 100
    cy = height * (20 + seed * 11 % 30) // 100
    radius = min(width, height) * (18 + seed * 7 % 20) // 100
    command = [
        "magick", "-size", f"{width}x{height}", f"gradient:{light}-{dark}",
        "-fill", f"{light}cc", "-draw", f"circle {cx},{cy} {cx + radius},{cy}",
        "-fill", f"{dark}d0", "-draw",
        f"polygon 0,{height} 0,{height * 70 // 100} {width * 35 // 100},{height * 48 // 100} "
        f"{width * 62 // 100},{height * 74 // 100} {width * 80 // 100},{height * 58 // 100} "
        f"{width},{height * 72 // 100} {width},{height}",
    ]
    if title:
        command += [
            "(", "-background", "none", "-fill", "white", "-font", font,
            "-size", f"{width * 84 // 100}x{height // 5}", "-gravity", "center",
            f"caption:{title.upper()}", ")",
            "-gravity", "south", "-geometry", f"+0+{height // 14}", "-composite",
        ]
    subprocess.run(command + [str(path)], check=True)
    return f"file://{path}"


def logo(name, title):
    path = art / f"{name}.png"
    subprocess.run([
        "magick", "-background", "none", "-fill", "white", "-font", font,
        "-size", "800x260", "-gravity", "west", f"caption:{title.upper()}",
        "-trim", "+repage", str(path),
    ], check=True)
    return f"file://{path}"


synopsis = (
    "A lighthouse keeper receives a signal from a station that was closed thirty years ago, "
    "and the only person who can decode it is the daughter who stopped speaking to him."
)
movie_titles = [
    "The Salt Meridian", "Paper Harbor", "Nine Winters", "Glass Orchard", "Low Tide Radio",
    "The Last Cartographer of the Northern Reach", "Ember Road", "Quiet Engines", "Vantage",
]
series_titles = [
    "Harbor Lights", "Station Eleven North", "The Archivists", "Blue Hour", "Fault Lines",
    "Overland", "Night Ferry", "Copper Sky",
]


def item(kind, index, title):
    key = f"{kind}-{index}"
    seed = index + (3 if kind == "series" else 0)
    return {
        "id": key,
        "type": kind,
        "name": title,
        "year": 2018 + seed % 9,
        "releaseInfo": str(2018 + seed % 9),
        "imdbRating": f"{6.4 + seed % 8 * 0.3:.1f}",
        "genres": [["Drama", "Mystery"], ["Adventure", "Family"], ["Thriller", "Crime"]][seed % 3],
        "description": synopsis,
        "poster": paint(f"{key}-poster", 400, 600, seed, title),
        "background": paint(f"{key}-backdrop", 1600, 900, seed),
    }


movies = [item("movie", i, title) for i, title in enumerate(movie_titles)]
series = [item("series", i, title) for i, title in enumerate(series_titles)]

featured = dict(movies[0], id="fixture-featured", runtime="1h 52min", logo=logo("featured-logo", "The Salt\nMeridian"))

watching = [
    dict(
        entry,
        lastEpisodeName=episode,
        resumeProgressPercent=progress,
        poster=paint(f"watching-{i}", 640, 360, i + 4),
    )
    for i, (entry, episode, progress) in enumerate([
        (series[0], "S1 E3 · Low Pressure", 34),
        (movies[1], "22 min left", 71),
        (series[2], "S2 E7 · The Keeper's Ledger", 18),
        (series[3], "S1 E1 · Pilot", 52),
        (movies[4], "48 min left", 61),
        (series[5], "S3 E10 · Everything We Left Behind", 12),
    ])
]

seed = json.loads((root / "native/fixtures/native-ui-fixture.json").read_text())
seed["home"] = {
    "isLoading": False,
    "billboard": featured,
    "continueWatching": watching,
    "categories": [
        {"name": "Popular Movies", "items": movies},
        {"name": "Popular Series", "items": series},
        {"name": "Recently Added", "items": movies[4:] + series[:4]},
    ],
}
seed["library"] = {
    "isLoading": False,
    "watchlist": movies[:5] + series[:4],
    "continueWatching": watching,
    "completed": movies[5:],
    "dropped": series[6:],
    "liked": series[:3],
}
seed["discover"]["results"] = movies + series
seed["detail"] = {
    "id": "fixture-featured",
    "contentType": "movie",
    "isLoading": False,
    "isInWatchlist": False,
    "meta": dict(
        featured,
        cast=["Mara Ellison", "Jonah Reyes", "Priya Nand", "Tomas Vale", "Ines Okafor"],
        director=["R. Halloran"],
        country="Iceland",
        language="English",
    ),
    "similarItems": movies[1:8],
}

(out / "fixture.json").write_text(json.dumps(seed, indent=1))
print(out / "fixture.json")
