use serde_json::Value;

const WINDOW_DAYS: i64 = 180;

pub fn in_cinemas(release_dates: &Value, today: i64) -> bool {
    let releases = release_dates
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|country| country.get("release_dates")?.as_array())
        .flatten()
        .filter_map(|release| {
            let kind = release.get("type")?.as_i64()?;
            let day = day_number(release.get("release_date")?.as_str()?)?;
            (day <= today).then_some((kind, day))
        });
    let mut opened = i64::MAX;
    for (kind, day) in releases {
        match kind {
            2 | 3 => opened = opened.min(day),
            4..=6 => return false,
            _ => {}
        }
    }
    opened != i64::MAX && today - opened <= WINDOW_DAYS
}

fn day_number(date: &str) -> Option<i64> {
    let mut parts = date.get(..10)?.splitn(3, '-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn releases(list: &[(i64, &str)]) -> Value {
        let list: Vec<Value> = list
            .iter()
            .map(|(kind, date)| json!({"type": kind, "release_date": date}))
            .collect();
        json!({"results": [{"iso_3166_1": "US", "release_dates": list}]})
    }

    #[test]
    fn home_release_or_an_old_run_ends_the_cinema_label() {
        let today = day_number("2026-12-26").unwrap();
        let opened = (3, "2026-12-01T00:00:00.000Z");
        assert!(in_cinemas(&releases(&[opened]), today));
        assert!(in_cinemas(&releases(&[opened, (4, "2027-02-01")]), today));
        assert!(!in_cinemas(&releases(&[opened, (4, "2026-12-20")]), today));
        assert!(!in_cinemas(&releases(&[(3, "2026-01-01")]), today));
        assert!(!in_cinemas(&releases(&[(1, "2026-12-01")]), today));
    }
}
