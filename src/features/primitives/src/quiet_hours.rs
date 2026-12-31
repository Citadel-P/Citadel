use chrono::{DateTime, Datelike, NaiveTime, Timelike, Utc};
use chrono_tz::Tz;
use serde_json::Value;

fn resolve_zone(name: &str) -> Option<Tz> {
    name.parse().ok().or_else(|| {
        crate::windows_time_zones::WINDOWS_ZONES
            .iter()
            .find(|(windows, _)| windows.eq_ignore_ascii_case(name))
            .and_then(|(_, iana)| iana.parse().ok())
    })
}

struct QuietHour {
    zone: Tz,
    start: NaiveTime,
    end: NaiveTime,
    day: Option<u32>,
}

#[derive(Clone, Copy)]
enum WindowKind {
    Alert,
    Maintenance,
}

impl WindowKind {
    fn before_end<T: Ord>(self, time: T, end: T) -> bool {
        match self {
            Self::Alert => time <= end,
            Self::Maintenance => time < end,
        }
    }
}

impl QuietHour {
    fn parse(value: &Value) -> Option<Self> {
        let string = |lower, upper| {
            value
                .get(lower)
                .or_else(|| value.get(upper))
                .and_then(Value::as_str)
        };
        let time = |lower, upper| {
            let value = string(lower, upper)?;
            NaiveTime::parse_from_str(value, "%H:%M:%S%.f")
                .or_else(|_| NaiveTime::parse_from_str(value, "%H:%M"))
                .ok()
        };
        let kind =
            string("$type", "scheduleType").or_else(|| string("ScheduleType", "ScheduleType"))?;
        let day = match kind {
            "Daily" => None,
            "Weekly" => {
                let value = value.get("dayOfWeek").or_else(|| value.get("DayOfWeek"))?;
                const DAYS: [&str; 7] = [
                    "Sunday",
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                ];
                Some(
                    value
                        .as_str()
                        .and_then(|name| {
                            DAYS.iter()
                                .position(|day| day.eq_ignore_ascii_case(name))
                                .map(|i| i as u32)
                        })
                        .or_else(|| value.as_u64().filter(|v| *v < 7).map(|v| v as u32))?,
                )
            }
            _ => return None,
        };
        Some(Self {
            zone: resolve_zone(string("timezone", "Timezone")?)?,
            start: time("startTime", "StartTime")?,
            end: time("endTime", "EndTime")?,
            day,
        })
    }

    fn contains(&self, now: DateTime<Utc>, kind: WindowKind) -> bool {
        let local = now.with_timezone(&self.zone);
        let time = local.time();
        let overnight = self.start > self.end;
        let before_end = kind.before_end(time, self.end);
        let in_range = if overnight {
            time >= self.start || before_end
        } else {
            time >= self.start && before_end
        };
        let day = if overnight && before_end {
            local.weekday().pred()
        } else {
            local.weekday()
        };
        in_range
            && self
                .day
                .is_none_or(|expected| expected == day.num_days_from_sunday())
    }

    fn overlaps(&self, other: &Self, kind: WindowKind) -> bool {
        if self.zone != other.zone {
            return false;
        }
        const DAY: i64 = 86_400_000_000_000;
        let range = |hour: &Self, day: u32| {
            let ticks = |time: NaiveTime| {
                i64::from(time.num_seconds_from_midnight()) * 1_000_000_000
                    + i64::from(time.nanosecond())
            };
            let offset = i64::from(day) * DAY;
            (
                offset + ticks(hour.start),
                offset + ticks(hour.end) + if hour.start > hour.end { DAY } else { 0 },
            )
        };
        for left_day in 0..7 {
            if self.day.is_some_and(|day| day != left_day) {
                continue;
            }
            let (start, end) = range(self, left_day);
            for right_day in 0..7 {
                if other.day.is_some_and(|day| day != right_day) {
                    continue;
                }
                let (other_start, other_end) = range(other, right_day);
                for week in -1..=1 {
                    let offset = week * 7 * DAY;
                    if kind.before_end(start, other_end + offset)
                        && kind.before_end(other_start + offset, end)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

pub fn is_in_quiet_hours(values: &[Value], now: DateTime<Utc>) -> bool {
    values
        .iter()
        .filter_map(QuietHour::parse)
        .any(|hour| hour.contains(now, WindowKind::Alert))
}

pub fn validate(values: &[Value]) -> Result<(), String> {
    validate_windows(values, WindowKind::Alert)
}

pub fn validate_maintenance(values: &[Value]) -> Result<(), String> {
    validate_windows(values, WindowKind::Maintenance)
}

fn validate_windows(values: &[Value], kind: WindowKind) -> Result<(), String> {
    let mut hours = Vec::with_capacity(values.len());
    for value in values {
        let hour = QuietHour::parse(value)
            .ok_or("Quiet hours require a valid schedule, timezone, time range and weekly day.")?;
        if matches!(kind, WindowKind::Maintenance)
            && (hour.start == hour.end
                || [hour.start, hour.end]
                    .iter()
                    .any(|t| t.second() != 0 || t.nanosecond() != 0))
        {
            return Err("Use distinct start and end times in whole minutes.".into());
        }
        if hours.iter().any(|other| hour.overlaps(other, kind)) {
            return Err("Quiet hours overlap.".into());
        }
        hours.push(hour);
    }
    Ok(())
}

/// Maintenance windows have minute precision and resume at the end minute.
/// Walk UTC minutes so a missing or repeated local hour has exactly the same
/// semantics during a running session and after recovery. Only run when a
/// schedule is saved or reaches its next boundary, never on a request path for reads.
pub fn maintenance_window(values: &[Value], now: DateTime<Utc>) -> (bool, Option<DateTime<Utc>>) {
    let hours: Vec<_> = values.iter().filter_map(QuietHour::parse).collect();
    if hours.is_empty() {
        return (false, None);
    }
    let active = |at| {
        hours
            .iter()
            .any(|h| h.contains(at, WindowKind::Maintenance))
    };
    let current = active(now);
    let anchor = now.with_second(0).unwrap().with_nanosecond(0).unwrap();
    // A skipped weekly window can put the next change more than a week away.
    let next = (1..=15 * 1440)
        .map(|m| anchor + chrono::Duration::minutes(m))
        .find(|at| active(*at) != current)
        .unwrap_or(anchor + chrono::Duration::days(15));
    (current, Some(next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn adjoining_windows_keep_maintenance_active_but_overlap_for_alerts() {
        let windows = [
            weekly("Saturday", "23:00", "01:00"),
            weekly("Sunday", "01:00", "02:00"),
        ];
        validate_maintenance(&windows).unwrap();
        assert!(validate(&windows).is_err());
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        // Midnight UTC is the shared boundary at 01:00 in Paris.
        assert_eq!(
            maintenance_window(&windows, at("2026-03-07T23:30:00Z")),
            (true, Some(at("2026-03-08T01:00:00Z")))
        );
        assert!(
            validate_maintenance(&[windows[0].clone(), weekly("Sunday", "00:59", "02:00")])
                .is_err()
        );
    }

    #[test]
    fn maintenance_skips_missing_local_minutes_and_observes_both_folds() {
        let window = [
            json!({"$type":"Weekly","dayOfWeek":"Sunday","timezone":"Europe/Paris","startTime":"02:10","endTime":"02:30"}),
        ];
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            maintenance_window(&window, at("2026-03-22T01:30:00Z")),
            (false, Some(at("2026-04-05T00:10:00Z")))
        );
        assert_eq!(
            maintenance_window(&window, at("2026-10-25T00:30:00Z")),
            (false, Some(at("2026-10-25T01:10:00Z")))
        );
    }
    fn daily() -> Value {
        json!({"$type":"Daily","name":"Paris morning","startTime":"10:00:00","endTime":"11:00:00","timezone":"Europe/Paris"})
    }
    #[test]
    fn bundled_windows_mappings_resolve_without_os_timezone_data() {
        let mut names = std::collections::HashSet::new();
        for (windows, iana) in crate::windows_time_zones::WINDOWS_ZONES {
            assert!(
                names.insert(windows.to_ascii_lowercase()),
                "duplicate Windows ID: {windows}"
            );
            let target: Tz = iana
                .parse()
                .expect("CLDR target must exist in bundled chrono-tz");
            // UTC is also a valid native IANA input; retain native-ID precedence.
            let expected = windows.parse::<Tz>().unwrap_or(target);
            assert_eq!(resolve_zone(windows), Some(expected), "{windows}");
            assert_eq!(resolve_zone(&windows.to_ascii_lowercase()), Some(target));
        }
        assert_eq!(resolve_zone("UTC"), Some(chrono_tz::UTC));
        assert_eq!(
            resolve_zone("Eastern Standard Time"),
            Some(chrono_tz::America::New_York)
        );
        assert_eq!(
            resolve_zone("India Standard Time"),
            Some(chrono_tz::Asia::Calcutta)
        );
        assert!(resolve_zone("Not/A_Timezone").is_none());
    }
    fn weekly(day: &str, start: &str, end: &str) -> Value {
        json!({"$type":"Weekly","dayOfWeek":day,"startTime":start,"endTime":end,"timezone":"Europe/Paris"})
    }

    // AlertRuleQuietHourTests.IsInQuietHours_ShouldApplyIanaTimeZoneAndDaylightSavingOffset.
    #[test]
    fn applies_iana_timezone_and_summer_winter_offsets() {
        for time in ["2026-07-14T08:30:00Z", "2026-12-14T09:30:00Z"] {
            assert!(is_in_quiet_hours(&[daily()], time.parse().unwrap()));
        }
    }
    // IsInQuietHours_ShouldUsePreviousDayForWeeklyRangeCrossingMidnight.
    #[test]
    fn weekly_full_day_names_use_previous_day_after_midnight() {
        let hour = weekly("Sunday", "22:00:00", "02:00:00");
        assert!(is_in_quiet_hours(
            std::slice::from_ref(&hour),
            "2026-07-19T23:00:00Z".parse().unwrap()
        ));
        assert!(!is_in_quiet_hours(
            &[hour],
            "2026-07-18T23:00:00Z".parse().unwrap()
        ));
    }
    // Constructor_ShouldRejectUnknownTimeZone.
    #[test]
    fn rejects_unknown_zones_malformed_times_and_invalid_weekly_days() {
        for (key, value) in [
            ("timezone", json!("Not/A_Timezone")),
            ("startTime", json!("garbage")),
            ("$type", json!("Monthly")),
        ] {
            let mut hour = daily();
            hour[key] = value;
            assert!(validate(&[hour]).is_err());
        }
        assert!(validate(&[weekly("Someday", "22:00:00", "02:00:00")]).is_err());
    }
    // AlertRuleQuietHourTests.Overlaps_ShouldNormalizeEquivalentIanaAndWindowsTimeZoneIds.
    #[test]
    fn windows_and_iana_quiet_hours_share_overlap_and_dst_rules() {
        let mut windows = daily();
        windows["timezone"] = json!("Romance Standard Time");
        windows["startTime"] = json!("10:30:00");
        windows["endTime"] = json!("11:30:00");
        let before = windows.clone();
        validate(std::slice::from_ref(&windows)).unwrap();
        assert!(
            matches!(validate(&[daily(), windows.clone()]), Err(message) if message == "Quiet hours overlap.")
        );
        for (instant, expected) in [
            ("2026-07-14T08:45:00Z", true),
            ("2026-12-14T09:45:00Z", true),
            ("2026-12-14T08:45:00Z", false),
        ] {
            assert_eq!(
                is_in_quiet_hours(std::slice::from_ref(&windows), instant.parse().unwrap()),
                expected
            );
        }
        assert_eq!(
            windows, before,
            "normalization must not rewrite the stored/public value"
        );
        windows["startTime"] = json!("12:00:00");
        windows["endTime"] = json!("13:00:00");
        assert!(validate(&[daily(), windows]).is_ok());
    }
    // Overlaps_ShouldDetectWeeklyOverlapOnFollowingDay and
    // Overlaps_ShouldNotTreatEarlyHoursAsPartOfSameDayOvernightRange.
    #[test]
    fn overlap_detection_respects_week_wrap_and_overnight_day_ownership() {
        let sunday = weekly("Sunday", "22:00:00", "02:00:00");
        assert!(validate(&[sunday.clone(), weekly("Monday", "01:00:00", "03:00:00")]).is_err());
        assert!(validate(&[sunday, weekly("Sunday", "01:00:00", "03:00:00")]).is_ok());
        assert!(
            validate(&[
                weekly("Saturday", "22:00:00", "02:00:00"),
                weekly("Sunday", "01:00:00", "03:00:00")
            ])
            .is_err()
        );
    }
    // Serialization_ShouldExcludeComputedTimeZoneInfo: parsing does not mutate
    // the persisted/public document or add platform-specific timezone objects.
    #[test]
    fn validation_and_evaluation_leave_public_json_unchanged() {
        let value = daily();
        let before = value.clone();
        validate(std::slice::from_ref(&value)).unwrap();
        is_in_quiet_hours(std::slice::from_ref(&value), Utc::now());
        assert_eq!(value, before);
        assert!(!value.to_string().contains("timeZoneInfo"));
    }
}
