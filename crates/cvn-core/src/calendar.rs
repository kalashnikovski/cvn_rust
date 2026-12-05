//! The date of a day, for the few places a wallet writes one for a person.

/// The months as Go's `January` writes them.
pub const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The year, month (1 to 12) and day of a count of days since 1 January
/// 1970.
pub fn date_of_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_shifted + 2) / 5 + 1;
    let month = if month_shifted < 10 {
        month_shifted + 3
    } else {
        month_shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A moment as Go's `2 January 2006` writes it. `seconds` is seconds since
/// 1970 with the distance from UTC already added.
pub fn day_month_year(seconds: i64) -> String {
    let (year, month, day) = date_of_days(seconds.div_euclid(86_400));
    let name = MONTH_NAMES[usize::try_from(month - 1).unwrap_or(0).min(11)];
    format!("{day} {name} {year}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_counted_from_the_first_of_january_1970() {
        assert_eq!(date_of_days(0), (1970, 1, 1));
        assert_eq!(date_of_days(-1), (1969, 12, 31));
        assert_eq!(date_of_days(59), (1970, 3, 1));
        // 29 February 2024, a leap day.
        assert_eq!(date_of_days(19_782), (2024, 2, 29));
        assert_eq!(date_of_days(19_783), (2024, 3, 1));
    }

    #[test]
    fn a_date_is_written_day_month_year() {
        assert_eq!(day_month_year(0), "1 January 1970");
        assert_eq!(day_month_year(1_780_000_000), "28 May 2026");
        assert_eq!(day_month_year(-1), "31 December 1969");
    }
}
