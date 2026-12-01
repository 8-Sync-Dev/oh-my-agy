use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn unix_secs_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn unix_nanos_now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Howard Hinnant's civil_from_days algorithm (days since 1970-01-01).
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = (y as i64) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Parses an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SS[.fff](Z|+HH:MM|-HH:MM)`) into UTC Unix seconds.
/// Returns `None` for invalid strings or epoch-zero sentinel timestamps (`year < 2000`, e.g. `1970-01-01T00:00:00Z`).
pub fn parse_rfc3339_utc_secs(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 20 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || (bytes[10] != b'T' && bytes[10] != b't' && bytes[10] != b' ') {
        return None;
    }
    if bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let year: i32 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let min: i64 = s[14..16].parse().ok()?;
    let sec: i64 = s[17..19].parse().ok()?;
    if year < 2000 || !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }

    let mut rest = &s[19..];
    if rest.starts_with('.') {
        let idx = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        rest = &rest[idx..];
    }

    let tz_offset_secs: i64 = if rest.eq_ignore_ascii_case("Z") {
        0
    } else if (rest.starts_with('+') || rest.starts_with('-')) && rest.len() >= 6 && rest.as_bytes()[3] == b':' {
        let sign = if rest.starts_with('-') { -1 } else { 1 };
        let th: i64 = rest[1..3].parse().ok()?;
        let tm: i64 = rest[4..6].parse().ok()?;
        sign * (th * 3_600 + tm * 60)
    } else {
        return None;
    };

    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + min * 60 + sec - tz_offset_secs)
}

pub fn countdown_secs_from_rfc3339(s: &str, now_secs: i64) -> Option<u64> {
    let target = parse_rfc3339_utc_secs(s)?;
    if target > now_secs {
        Some((target - now_secs) as u64)
    } else {
        None
    }
}

/// Parses local UTC offset in seconds from `OH_MY_AGY_TZ_OFFSET_MINS` env override
/// or `/etc/localtime` (TZif v1/v2/v3). Falls back to 0 (UTC) on error.
pub fn local_utc_offset_secs() -> i64 {
    if let Ok(val) = std::env::var("OH_MY_AGY_TZ_OFFSET_MINS") {
        if let Ok(mins) = val.trim().parse::<i64>() {
            return mins * 60;
        }
    }
    let now = unix_secs_now();
    if let Ok(bytes) = fs::read("/etc/localtime") {
        if let Some(off) = parse_tzif_offset(&bytes, now) {
            return off;
        }
    }
    0
}

fn read_be_u32(b: &[u8], off: usize) -> Option<u32> {
    let slice = b.get(off..off + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_be_i32(b: &[u8], off: usize) -> Option<i32> {
    let slice = b.get(off..off + 4)?;
    Some(i32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_be_i64(b: &[u8], off: usize) -> Option<i64> {
    let slice = b.get(off..off + 8)?;
    Some(i64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn parse_tzif_block(data: &[u8], start: usize, is_64: bool, now: i64) -> Option<i64> {
    if data.get(start..start + 4)? != b"TZif" {
        return None;
    }
    let timecnt = read_be_u32(data, start + 32)? as usize;
    let typecnt = read_be_u32(data, start + 36)? as usize;
    if typecnt == 0 {
        return None;
    }

    let time_size = if is_64 { 8 } else { 4 };
    let times_off = start + 44;
    let types_idx_off = times_off + timecnt * time_size;
    let ttinfo_off = types_idx_off + timecnt;

    let mut chosen_type: usize = 0;
    for i in 0..timecnt {
        let t = if is_64 {
            read_be_i64(data, times_off + i * 8)?
        } else {
            read_be_i32(data, times_off + i * 4)? as i64
        };
        if t <= now {
            chosen_type = *data.get(types_idx_off + i)? as usize;
        } else {
            break;
        }
    }
    if chosen_type >= typecnt {
        chosen_type = 0;
    }
    let utoff = read_be_i32(data, ttinfo_off + chosen_type * 6)?;
    Some(utoff as i64)
}

fn parse_tzif_offset(data: &[u8], now: i64) -> Option<i64> {
    if data.len() < 44 || &data[0..4] != b"TZif" {
        return None;
    }
    let version = data[4];
    if version == b'2' || version == b'3' {
        let isutcnt = read_be_u32(data, 20)? as usize;
        let isstdcnt = read_be_u32(data, 24)? as usize;
        let leapcnt = read_be_u32(data, 28)? as usize;
        let timecnt = read_be_u32(data, 32)? as usize;
        let typecnt = read_be_u32(data, 36)? as usize;
        let charcnt = read_be_u32(data, 40)? as usize;
        let v1_body = timecnt * 4
            + timecnt
            + typecnt * 6
            + charcnt
            + leapcnt * 8
            + isstdcnt
            + isutcnt;
        let v2_start = 44 + v1_body;
        if let Some(off) = parse_tzif_block(data, v2_start, true, now) {
            return Some(off);
        }
    }
    parse_tzif_block(data, 0, false, now)
}

pub fn local_days_now() -> i64 {
    let local_secs = unix_secs_now() + local_utc_offset_secs();
    local_secs.div_euclid(86_400)
}

pub fn ymd_from_days(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

pub fn today_local_ymd() -> String {
    ymd_from_days(local_days_now())
}

pub fn current_local_ym() -> String {
    let (y, m, _) = civil_from_days(local_days_now());
    format!("{:04}-{:02}", y, m)
}

pub fn last_n_days_ymds(n: usize) -> Vec<String> {
    let today = local_days_now();
    let mut out = Vec::with_capacity(n);
    for i in (0..n).rev() {
        out.push(ymd_from_days(today - i as i64));
    }
    out
}

pub fn format_countdown(secs: u64) -> String {
    if secs >= 86_400 {
        let days = secs / 86_400;
        let hours = (secs % 86_400) / 3_600;
        if hours > 0 {
            format!("{}d {}h", days, hours)
        } else {
            format!("{}d", days)
        }
    } else if secs >= 3_600 {
        let hours = secs / 3_600;
        let mins = (secs % 3_600) / 60;
        if mins > 0 {
            format!("{}h {}m", hours, mins)
        } else {
            format!("{}h", hours)
        }
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        format!("{}s", secs)
    }
}

#[derive(Debug, Clone)]
pub struct StampStatus {
    pub path: PathBuf,
    pub exists: bool,
    pub timestamp_secs: Option<i64>,
    pub age_secs: Option<u64>,
    pub cooldown_secs: u64,
    pub cooldown_active: bool,
}

pub fn read_stamp_secs(path: &Path) -> Option<i64> {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(ts) = raw.trim().parse::<i64>() {
            if ts > 0 {
                return Some(ts);
            }
        }
    }
    fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
}

pub fn write_stamp_secs(path: &Path, now_secs: i64) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), unix_nanos_now()));
    fs::write(&tmp, format!("{}\n", now_secs))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

pub fn is_stamp_elapsed(path: &Path, now_secs: i64, cooldown_secs: u64) -> bool {
    let Some(ts) = read_stamp_secs(path) else {
        return true;
    };
    if ts > now_secs + 86_400 {
        return true;
    }
    now_secs.saturating_sub(ts) >= cooldown_secs as i64
}

pub fn inspect_stamp(path: &Path, now_secs: i64, cooldown_secs: u64) -> StampStatus {
    let exists = path.is_file();
    let timestamp_secs = if exists { read_stamp_secs(path) } else { None };
    let age_secs = timestamp_secs.map(|ts| now_secs.saturating_sub(ts).max(0) as u64);
    let cooldown_active = match age_secs {
        Some(age) if timestamp_secs.map(|ts| ts <= now_secs + 86_400).unwrap_or(false) => {
            age < cooldown_secs
        }
        _ => false,
    };
    StampStatus {
        path: path.to_path_buf(),
        exists,
        timestamp_secs,
        age_secs,
        cooldown_secs,
        cooldown_active,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_date_roundtrip() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2026, 11, 30), 20_787);
        assert_eq!(civil_from_days(20_787), (2026, 11, 30));
        assert_eq!(days_from_civil(2024, 2, 29), 19_782);
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    fn countdown_formatting() {
        assert_eq!(format_countdown(560_580), "6d 11h");
        assert_eq!(format_countdown(13_320), "3h 42m");
        assert_eq!(format_countdown(1_080), "18m");
        assert_eq!(format_countdown(45), "45s");
    }

    #[test]
    fn rfc3339_parsing_and_epoch_zero_filter() {
        assert_eq!(parse_rfc3339_utc_secs("1970-01-01T00:00:00Z"), None);
        let t = parse_rfc3339_utc_secs("2026-11-30T09:34:30Z").unwrap();
        let expected = days_from_civil(2026, 11, 30) * 86_400 + 9 * 3600 + 34 * 60 + 30;
        assert_eq!(t, expected);
        assert_eq!(
            countdown_secs_from_rfc3339("2026-11-30T09:34:30Z", expected - 10_080),
            Some(10_080)
        );
    }

    #[test]
    fn stamp_cooldown_reads_writes_and_expires() {
        let dir = std::env::temp_dir().join(format!("oh-my-agy-stamp-{}", unix_nanos_now()));
        let stamp = dir.join("scan.stamp");
        let now = 1_796_000_000i64;
        assert!(is_stamp_elapsed(&stamp, now, 600));

        write_stamp_secs(&stamp, now).unwrap();
        assert!(!is_stamp_elapsed(&stamp, now + 10, 600));
        assert!(!is_stamp_elapsed(&stamp, now + 599, 600));
        assert!(is_stamp_elapsed(&stamp, now + 600, 600));

        let status = inspect_stamp(&stamp, now + 120, 600);
        assert!(status.exists);
        assert_eq!(status.age_secs, Some(120));
        assert!(status.cooldown_active);

        let _ = fs::remove_dir_all(&dir);
    }
}
