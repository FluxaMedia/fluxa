import json
import sys

rows = int(sys.argv[2]) if len(sys.argv) > 2 else 18
cards = int(sys.argv[3]) if len(sys.argv) > 3 else 50

fixture = json.load(open("native/fixtures/native-ui-fixture.json"))


def item(prefix, index):
    kind = "series" if index % 3 else "movie"
    return {
        "id": f"{prefix}-{index}",
        "type": kind,
        "name": f"{prefix.title()} Title Number {index} With A Longer Name",
        "year": str(1990 + index % 36),
    }


fixture["home"]["categories"] = [
    {"name": f"Catalog Row {row}", "items": [item(f"r{row}", n) for n in range(cards)]}
    for row in range(rows)
]
for key in ("watchlist", "completed", "dropped", "liked"):
    fixture["library"][key] = [item(key, n) for n in range(cards)]
fixture["discover"]["results"] = [item("found", n) for n in range(cards * 4)]
fixture["detail"]["similarItems"] = [item("similar", n) for n in range(cards)]
json.dump(fixture, open(sys.argv[1], "w"))
